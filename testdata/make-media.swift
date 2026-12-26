// Creates test videos and images on macOS without extra tools:
//   swift testdata/make-media.swift <output.mp4|.png|.jpg> <r,g,b> <width>x<height> [seconds] [fps] [bitrate]
import AVFoundation
import AppKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
guard (4...7).contains(args.count) else { fail("Specify an output file, RGB colour and dimensions.") }
let url = URL(fileURLWithPath: args[1])
let rgb = args[2].split(separator: ",", omittingEmptySubsequences: false).map { part -> CGFloat in
    guard let value = UInt8(part) else { fail("RGB components must be in the range 0–255.") }
    return CGFloat(value) / 255
}
let size = args[3].split(separator: "x", omittingEmptySubsequences: false)
guard rgb.count == 3, size.count == 2, let width = Int(size[0]), let height = Int(size[1]),
      (1...16384).contains(width), (1...16384).contains(height) else { fail("Check RGB and width x height.") }

func draw(_ context: CGContext, progress: CGFloat) {
    context.setFillColor(red: rgb[0], green: rgb[1], blue: rgb[2], alpha: 1)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
    let bar = CGFloat(height) / 8
    context.fill(CGRect(x: 0, y: 0, width: CGFloat(width) * progress, height: bar))
    let side = CGFloat(height) / 4
    context.fill(CGRect(x: (CGFloat(width) - side) * progress, y: CGFloat(height) / 2, width: side, height: side))
}

let space = CGColorSpaceCreateDeviceRGB()
func render(_ data: UnsafeMutableRawPointer?, _ stride: Int, _ progress: CGFloat) throws {
    guard let data, let context = CGContext(data: data, width: width, height: height, bitsPerComponent: 8,
        bytesPerRow: stride, space: space,
        bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
    else { throw CocoaError(.fileWriteUnknown) }
    draw(context, progress: progress)
}

func writeFrames(_ writer: AVAssetWriter, _ input: AVAssetWriterInput, _ frames: Int, _ fps: Int32) async throws {
    #if compiler(>=6.2)
    if #available(macOS 26, *) {
        let attributes = CVPixelBufferCreationAttributes(pixelFormatType: .init(rawValue: kCVPixelFormatType_32BGRA),
                                                         size: .init(width: width, height: height))
        let receiver = writer.inputPixelBufferReceiver(for: input, pixelBufferAttributes: attributes)
        try writer.start()
        writer.startSession(atSourceTime: .zero)
        guard let pool = receiver.pixelBufferPool else { throw CocoaError(.fileWriteUnknown) }
        for frame in 0..<frames {
            var buffer = try pool.makeMutablePixelBuffer()
            try buffer.accessUnsafeMutableRawPlaneBytes { planes in
                try render(planes[0].bytes.baseAddress, planes[0].properties.bytesPerRow, CGFloat(frame) / CGFloat(frames))
            }
            try await receiver.append(CVReadOnlyPixelBuffer(buffer), with: CMTime(value: Int64(frame), timescale: fps))
        }
        receiver.finish()
    } else {
        try writeLegacyFrames(writer, input, frames, fps)
    }
    #else
    try writeLegacyFrames(writer, input, frames, fps)
    #endif
}

@available(macOS, deprecated: 26)
func writeLegacyFrames(_ writer: AVAssetWriter, _ input: AVAssetWriterInput, _ frames: Int, _ fps: Int32) throws {
    // Older SDKs use the synchronous writer. Stop waiting if the encoder fails.
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
        kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
    ])
    writer.add(input)
    guard writer.startWriting() else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
    writer.startSession(atSourceTime: .zero)
    guard let pool = adaptor.pixelBufferPool else { throw CocoaError(.fileWriteUnknown) }
    for frame in 0..<frames {
        let deadline = DispatchTime.now() + 30
        while !input.isReadyForMoreMediaData {
            guard writer.status == .writing, DispatchTime.now() < deadline else {
                throw writer.error ?? CocoaError(.fileWriteUnknown)
            }
            usleep(1000)
        }
        var pixelBuffer: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &pixelBuffer) == kCVReturnSuccess, let buffer = pixelBuffer,
              CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { throw CocoaError(.fileWriteUnknown) }
        do {
            defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
            try render(CVPixelBufferGetBaseAddress(buffer), CVPixelBufferGetBytesPerRow(buffer), CGFloat(frame) / CGFloat(frames))
        }
        guard adaptor.append(buffer, withPresentationTime: CMTime(value: Int64(frame), timescale: fps))
        else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
    }
    input.markAsFinished()
}

func video() async throws {
    guard let seconds = Double(args.count > 4 ? args[4] : "2"),
          let fps = Int32(args.count > 5 ? args[5] : "30"), fps > 0,
          let frames = Int(exactly: (seconds * Double(fps)).rounded(.down)), frames > 0
    else { fail("Choose a positive frame rate and a duration of at least one frame.") }
    var compression: [String: Any] = [:]
    if args.count > 6 {
        guard let rate = Int(args[6]), rate > 0 else { fail("Bitrate must be positive.") }
        compression[AVVideoAverageBitRateKey] = rate
    }

    // Keep the encoder's network-optimization side files in our own directory.
    // A sibling directory also keeps the final rename on the same filesystem.
    let staging = url.deletingLastPathComponent().appendingPathComponent(".signox-video-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: false,
                                            attributes: [.posixPermissions: 0o700])
    defer { try? FileManager.default.removeItem(at: staging) }
    let temporary = staging.appendingPathComponent("clip.mp4")
    let writer = try AVAssetWriter(outputURL: temporary, fileType: .mp4)
    writer.shouldOptimizeForNetworkUse = true
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
        AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height,
        AVVideoCompressionPropertiesKey: compression,
    ])
    guard writer.canAdd(input) else { throw CocoaError(.fileWriteUnknown) }
    try await writeFrames(writer, input, frames, fps)
    await writer.finishWriting()
    guard writer.status == .completed else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
    guard rename(temporary.path, url.path) == 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
}

do {
    switch url.pathExtension.lowercased() {
    case "mp4":
        try await video()
    case "png", "jpg", "jpeg":
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { fail("Cannot allocate the image.") }
        draw(context, progress: 0.5)
        let type: NSBitmapImageRep.FileType = url.pathExtension.lowercased() == "png" ? .png : .jpeg
        guard let image = context.makeImage(),
              let data = NSBitmapImageRep(cgImage: image).representation(using: type, properties: [:])
        else { fail("Cannot encode the image.") }
        try data.write(to: url, options: .atomic)
    default:
        fail("Choose an MP4, PNG or JPEG output file.")
    }
} catch {
    fail("Could not write \(url.lastPathComponent). \(error.localizedDescription)")
}

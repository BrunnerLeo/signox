// Creates test videos and images on macOS without extra tools:
//   swift testdata/make-media.swift <output.mp4|.png|.jpg> <r,g,b> <width>x<height> [seconds] [fps] [bitrate]
import AVFoundation
import AppKit

let args = CommandLine.arguments
let url = URL(fileURLWithPath: args[1])
let rgb = args[2].split(separator: ",").map { CGFloat(Double($0)! / 255) }
let size = args[3].split(separator: "x").map { Int($0)! }
let (width, height) = (size[0], size[1])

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
if url.pathExtension != "mp4" {
    let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    draw(context, progress: 0.5)
    let rep = NSBitmapImageRep(cgImage: context.makeImage()!)
    try rep.representation(using: url.pathExtension == "png" ? .png : .jpeg, properties: [:])!.write(to: url)
    exit(0)
}

let seconds = args.count > 4 ? Double(args[4])! : 2
let fps = args.count > 5 ? Int32(args[5])! : 30
var compression: [String: Any] = [:]
if args.count > 6 { compression[AVVideoAverageBitRateKey] = Int(args[6])! }
try? FileManager.default.removeItem(at: url)
let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
writer.shouldOptimizeForNetworkUse = true
let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
    AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height,
    AVVideoCompressionPropertiesKey: compression,
])
let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
    kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
    kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
])
writer.add(input)
writer.startWriting()
writer.startSession(atSourceTime: .zero)
let frames = Int(seconds * Double(fps))
for frame in 0..<frames {
    while !input.isReadyForMoreMediaData { usleep(1000) }
    var buffer: CVPixelBuffer?
    CVPixelBufferPoolCreatePixelBuffer(nil, adaptor.pixelBufferPool!, &buffer)
    CVPixelBufferLockBaseAddress(buffer!, [])
    let context = CGContext(data: CVPixelBufferGetBaseAddress(buffer!), width: width, height: height, bitsPerComponent: 8,
                            bytesPerRow: CVPixelBufferGetBytesPerRow(buffer!), space: space,
                            bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    draw(context, progress: CGFloat(frame) / CGFloat(frames))
    CVPixelBufferUnlockBaseAddress(buffer!, [])
    adaptor.append(buffer!, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: fps))
}
input.markAsFinished()
let done = DispatchSemaphore(value: 0)
writer.finishWriting { done.signal() }
done.wait()
if writer.status != .completed { fatalError("\(String(describing: writer.error))") }

#!/bin/sh
# Exercise the macOS fixture generator without changing the committed samples.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
swiftc -warnings-as-errors testdata/make-media.swift -o "$work/make-media"
cd "$work"
./make-media clip.mp4 0,40,170 160x90 2 24 120000
cp clip.mp4 original.mp4

# Failed writes must preserve earlier files and directories.
if ./make-media clip.mp4 0,40,170 320x180 0 2>error; then exit 1; fi
cmp clip.mp4 original.mp4
mkdir directory.mp4
touch directory.mp4/keep
if ./make-media directory.mp4 0,40,170 320x180 1 2>error; then exit 1; fi
test -f directory.mp4/keep

# Decode a replacement at a different resolution and check cleanup after both paths.
./make-media clip.mp4 230,170,30 320x180 1 24 120000
if find . \( -name '.*.mp4' -o -name '*.sb-*' -o -name '.signox-video-*' \) -print | grep -q .; then
    echo "The encoder left temporary files or directories behind." >&2
    exit 1
fi
./make-media poster.png 230,170,30 320x180
./make-media poster.jpg 230,170,30 320x180

swift - <<'SWIFT'
import AVFoundation
import AppKit

let movie = AVURLAsset(url: URL(fileURLWithPath: "clip.mp4"))
let duration = try await movie.load(.duration)
precondition(abs(duration.seconds - 1) < 0.01)
if #available(macOS 13, *) {
    let frame = try await AVAssetImageGenerator(asset: movie).image(at: .zero)
    precondition(frame.image.width == 320 && frame.image.height == 180)
}
for file in ["poster.png", "poster.jpg"] {
    let image = NSBitmapImageRep(data: try Data(contentsOf: URL(fileURLWithPath: file)))
    precondition(image?.pixelsWide == 320 && image?.pixelsHigh == 180)
}
SWIFT

echo "Replacement video and images decoded. Failed writes preserved existing outputs."

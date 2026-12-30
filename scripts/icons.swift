#!/usr/bin/env swift
// Run `swift scripts/icons.swift` on macOS to rebuild all icons from the full-bleed artwork.
// The macOS asset is inset for the Dock. iOS applies its own corner mask.
import CoreGraphics
import Foundation
import ImageIO

let files = FileManager.default
let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let artworkURL = root.appendingPathComponent("assets/remote-icon.png")
guard let source = CGImageSourceCreateWithURL(artworkURL as CFURL, nil),
      let artwork = CGImageSourceCreateImageAtIndex(source, 0, nil),
      artwork.width == artwork.height, artwork.width >= 1024,
      [.none, .noneSkipFirst, .noneSkipLast].contains(artwork.alphaInfo)
else {
    FileHandle.standardError.write(Data("Expected an opaque square PNG of at least 1024 px at \(artworkURL.path)\n".utf8))
    exit(1)
}

enum Layout { case rounded, fullBleed, adaptive }

// The Android launcher animates the foreground and background separately.
// Trace the outer screen, hair tuft and stand in the master artwork's 1254-unit
// coordinate space. Update this cut line if the illustration changes.
func androidForeground(in box: CGRect) -> CGPath {
    let outline = CGMutablePath()
    func line(_ x: CGFloat, _ y: CGFloat) { outline.addLine(to: CGPoint(x: x, y: y)) }
    func curve(_ a: CGFloat, _ b: CGFloat, _ c: CGFloat, _ d: CGFloat, _ x: CGFloat, _ y: CGFloat) {
        outline.addCurve(to: CGPoint(x: x, y: y), control1: CGPoint(x: a, y: b), control2: CGPoint(x: c, y: d))
    }
    outline.move(to: CGPoint(x: 168, y: 185))
    line(298, 185)
    curve(360, 145, 448, 136, 503, 152)
    curve(462, 123, 408, 117, 356, 139)
    curve(413, 102, 497, 101, 556, 156)
    curve(581, 162, 604, 172, 623, 185)
    line(1083, 185)
    curve(1148, 185, 1200, 237, 1200, 302)
    line(1200, 787)
    curve(1200, 852, 1148, 904, 1083, 904)
    line(708, 904)
    line(728, 972)
    line(815, 972)
    curve(851, 972, 851, 1026, 815, 1026)
    line(423, 1026)
    curve(387, 1026, 387, 972, 423, 972)
    line(514, 972)
    line(532, 904)
    line(168, 904)
    curve(104, 904, 52, 852, 52, 787)
    line(52, 302)
    curve(52, 237, 104, 185, 168, 185)
    outline.closeSubpath()
    var mapping = CGAffineTransform(translationX: box.minX, y: box.maxY)
        .scaledBy(x: box.width / 1254, y: -box.height / 1254)
    return outline.copy(using: &mapping)!
}

func png(_ pixels: Int, layout: Layout = .rounded, inset: CGFloat = 0) -> Data {
    let opaque = layout == .fullBleed
    let alpha: CGImageAlphaInfo = opaque ? .noneSkipLast : .premultipliedLast
    let context = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8,
                            bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                            bitmapInfo: alpha.rawValue)!
    let pad = (CGFloat(pixels) * inset).rounded()
    let canvas = CGRect(x: 0, y: 0, width: pixels, height: pixels)
    var box = canvas.insetBy(dx: pad, dy: pad)
    if layout == .rounded {
        let radius = box.width * 0.225
        context.addPath(CGPath(roundedRect: box, cornerWidth: radius, cornerHeight: radius, transform: nil))
        context.clip()
    } else if layout == .adaptive {
        // Centre the monitor (including its stand) in the 66 dp safe zone.
        let dp = canvas.width / 108
        box = canvas.insetBy(dx: 23 * dp, dy: 23 * dp).offsetBy(dx: 0, dy: -3 * dp)
        context.addPath(androidForeground(in: box))
        context.clip()
    }
    context.interpolationQuality = .high
    context.draw(artwork, in: box)

    let bytes = NSMutableData()
    let destination = CGImageDestinationCreateWithData(bytes, "public.png" as CFString, 1, nil)!
    CGImageDestinationAddImage(destination, context.makeImage()!, nil)
    precondition(CGImageDestinationFinalize(destination))
    return bytes as Data
}

func write(_ bytes: Data, to path: String) throws {
    let url = root.appendingPathComponent(path)
    try files.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try bytes.write(to: url, options: .atomic)
}

try write(png(144), to: "ui/icon.png")
try write(png(1024, layout: .fullBleed), to: "apps/ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon.png")
try write(png(432, layout: .adaptive), to: "apps/android/app/src/main/res/drawable-nodpi/ic_launcher_foreground.png")
for (density, pixels) in [("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)] {
    try write(png(pixels), to: "apps/android/app/src/main/res/mipmap-\(density)/ic_launcher.png")
}

// A Windows ICONDIR contains one ICONDIRENTRY per PNG, with absolute offsets.
extension Data {
    mutating func put<T: FixedWidthInteger>(_ value: T) {
        Swift.withUnsafeBytes(of: value.littleEndian) { append(contentsOf: $0) }
    }
}
let sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
var directory = Data([0, 0, 1, 0])
directory.put(UInt16(sizes.count))
var images = Data()
for pixels in sizes {
    let size = UInt8(truncatingIfNeeded: pixels) // 0 represents 256.
    let image = png(pixels)
    directory.append(contentsOf: [size, size, 0, 0, 1, 0, 32, 0])
    directory.put(UInt32(image.count))
    directory.put(UInt32(6 + 16 * sizes.count + images.count))
    images.append(image)
}
try write(directory + images, to: "apps/windows/Remote.ico")

func macIcon() throws {
    let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let iconset = folder.appendingPathComponent("Remote.iconset")
    let result = folder.appendingPathComponent("Remote.icns")
    try files.createDirectory(at: iconset, withIntermediateDirectories: true)
    defer { try? files.removeItem(at: folder) }
    for size in [16, 32, 128, 256, 512] {
        for scale in [1, 2] {
            let suffix = scale == 1 ? "" : "@2x"
            let name = "icon_\(size)x\(size)\(suffix).png"
            try png(size * scale, inset: 0.09).write(to: iconset.appendingPathComponent(name))
        }
    }
    let command = Process()
    command.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
    command.arguments = ["-c", "icns", "-o", result.path, iconset.path]
    try command.run()
    command.waitUntilExit()
    guard command.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
    try write(Data(contentsOf: result), to: "ui/icon.icns")
}
try macIcon()

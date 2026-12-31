// CI host-side check. A live UIKit process can still be showing a white
// launch screen while the WKWebView and simulator compositor start up.
import CoreGraphics
import Foundation
import ImageIO

guard CommandLine.arguments.count == 2,
      let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
      let space = CGColorSpace(name: CGColorSpace.sRGB),
      let context = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8,
                              bytesPerRow: image.width * 4, space: space,
                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue |
                                CGBitmapInfo.byteOrder32Big.rawValue),
      let bytes = context.data?.assumingMemoryBound(to: UInt8.self)
else { exit(2) }
let w = image.width, h = image.height
context.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
// The solid blue Connect button spans most of a portrait iPhone. Exclude
// the status bar, home indicator, wallpaper and text-only screens.
var rows = 0
for y in h / 3 ..< h * 95 / 100 {
    var blue = 0
    for x in 0 ..< w {
        let i = (y * w + x) * 4
        if bytes[i] < 70 && (60 ... 130).contains(bytes[i+1]) && bytes[i+2] > 185 {
            blue += 1
        }
    }
    if blue > w / 2 { rows += 1 }
}
guard rows > h / 65 else { exit(1) }
print("Reign sign-in button visible on simulator (\(w)×\(h))")

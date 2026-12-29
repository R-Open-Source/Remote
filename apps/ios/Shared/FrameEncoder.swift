import CoreImage
import CoreVideo
import Foundation
import ImageIO

/// Used on a single capture queue. Never retain a ReplayKit buffer after the callback.
final class FrameEncoder {
    private let context = CIContext(options: [.cacheIntermediates: false])
    private let rgb = CGColorSpaceCreateDeviceRGB()
    private var lastSent: UInt64 = 0

    func send(_ pixelBuffer: CVPixelBuffer, orientation: Int32 = 1) {
        let now = DispatchTime.now().uptimeNanoseconds
        guard now - lastSent >= 125_000_000 else { return }
        lastSent = now
        autoreleasepool {
            let source = CIImage(cvPixelBuffer: pixelBuffer).oriented(forExifOrientation: orientation)
            let longest = max(source.extent.width, source.extent.height)
            guard longest.isFinite, longest > 0 else { return }
            let ratio = min(1, 1280 / longest)
            let image = source.transformed(by: CGAffineTransform(scaleX: ratio, y: ratio))
            let quality = CIImageRepresentationOption(rawValue: kCGImageDestinationLossyCompressionQuality as String)
            guard let jpeg = context.jpegRepresentation(of: image, colorSpace: rgb,
                                                          options: [quality: 0.65]),
                  !jpeg.isEmpty, jpeg.count <= 2_000_000 else { return }
            jpeg.withUnsafeBytes { bytes in
                remote_frame(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
            }
        }
    }
}

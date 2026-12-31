import Foundation
import ImageIO
import Vision

enum LinkImage {
    // Called inside the picker provider's callback while its temporary URL is valid.
    // Bound the raster size and let the Rust SDK validate the unaltered payload.
    static func read(_ url: URL) -> String? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 2048
        ]
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
        else { return nil }
        let request = VNDetectBarcodesRequest()
        request.symbologies = [.qr]
        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        do { try handler.perform([request]) } catch { return nil }
        guard let codes = request.results, codes.count == 1 else { return nil }
        return codes[0].payloadStringValue
    }
}

import CoreVideo
import Foundation
import ImageIO

private var frames: [Data] = []

@_cdecl("remote_frame")
func checkFrame(_ bytes: UnsafePointer<UInt8>, _ length: Int) {
    frames.append(Data(bytes: bytes, count: length))
}

@main
enum Check {
    static func main() {
        do { try testChannel() }
        catch {
            print("App Group IPC failed", error)
            exit(1)
        }
        testJPEG()
        print("App Group IPC and synthetic screen encoding passed")
    }

    static func testChannel() throws {
        let path = "/tmp/remote-" + UUID().uuidString
        var listener: BroadcastPipe? = try .open(path, listen: true)
        let pending = try listener!.accept()
        precondition(pending == nil)
        var client: BroadcastPipe? = try .open(path, listen: false)
        let host = try listener!.accept()!
        listener = nil
        precondition(!FileManager.default.fileExists(atPath: path))
        do {
            _ = try BroadcastPipe.open(path, listen: false)
            preconditionFailure("A second client connected")
        } catch BroadcastPipe.Failure.unavailable {}
        let message = Data(repeating: 0x61, count: 27_000)
        let answer = Data("核对指纹".utf8)
        try host.write(message)
        try host.write(answer)
        var received: [Data] = []
        for _ in 0..<20 {
            if let data = try client!.read() { received.append(data) }
        }
        precondition(received == [message, answer])
        try client!.write(answer)
        let reply = try host.read()
        precondition(reply == answer)
        for invalid in [Data(), Data(repeating: 1, count: 32_769)] {
            do {
                try host.write(invalid)
                preconditionFailure("Invalid packet passed")
            } catch BroadcastPipe.Failure.badMessage {}
        }
        client = nil
        do {
            _ = try host.read()
            preconditionFailure("Disconnected endpoint remained authorized")
        } catch BroadcastPipe.Failure.disconnected {}
    }

    static func testJPEG() {
        var image: CVPixelBuffer?
        let result = CVPixelBufferCreate(nil, 640, 1600, kCVPixelFormatType_32BGRA, nil, &image)
        precondition(result == kCVReturnSuccess)
        let buffer = image!
        CVPixelBufferLockBaseAddress(buffer, [])
        memset(CVPixelBufferGetBaseAddress(buffer)!, 0xff, CVPixelBufferGetDataSize(buffer))
        CVPixelBufferUnlockBaseAddress(buffer, [])
        FrameEncoder().send(buffer, orientation: 6)
        precondition(frames.count == 1)
        let source = CGImageSourceCreateWithData(frames[0] as CFData, nil)!
        let decoded = CGImageSourceCreateImageAtIndex(source, 0, nil)!
        precondition(decoded.width == 1280 && decoded.height == 512)
    }
}

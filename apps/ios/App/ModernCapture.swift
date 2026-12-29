#if compiler(>=6.4) && canImport(ScreenCaptureKit)
import CoreMedia
import Foundation
@preconcurrency import ScreenCaptureKit

/// One instance per approved host session. The picker and stream belong to the main thread.
@available(iOS 27.0, macOS 27.0, *)
@MainActor
final class ModernCapture: NSObject, SCContentSharingPickerObserver, SCStreamDelegate {
    private let picker = SCContentSharingPicker.shared
    private let failed: (String) -> Void
    private var stream: SCStream?
    private var active = false
    private let output = ScreenOutput()

    init(failed: @escaping (String) -> Void) {
        self.failed = failed
        super.init()
    }

    func start() {
        guard !active else { return }
        guard picker.isAvailable else {
            failed("此设备当前无法共享屏幕。")
            return
        }
        active = true
        // A fresh default configuration hides the microphone and camera controls.
        picker.defaultConfiguration = SCContentSharingPickerConfiguration()
        picker.add(self)
        picker.isActive = true
        picker.present()
    }

    func stop() {
        guard active else { return }
        active = false
        picker.remove(self)
        picker.isActive = false
        if let current = stream {
            stream = nil
            output.disable()
            try? current.removeStreamOutput(output, type: .screen)
            current.stopCapture(completionHandler: nil)
        }
    }

    private func finish(_ message: String) {
        guard active else { return }
        stop()
        failed(message)
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker,
                                          didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.active, self.stream == nil, stream == nil else { return }
            let config = SCStreamConfiguration()
            config.capturesAudio = false
            let current = SCStream(filter: filter, configuration: config, delegate: self)
            self.stream = current
            do {
                try current.addStreamOutput(self.output, type: .screen, sampleHandlerQueue: self.output.queue)
            } catch {
                self.finish("无法读取屏幕画面。")
                return
            }
            current.startCapture { [weak self] error in
                DispatchQueue.main.async {
                    // A cancellation may arrive while the system is still starting the stream.
                    guard let self, self.stream === current else {
                        if error == nil { current.stopCapture(completionHandler: nil) }
                        return
                    }
                    if error != nil { self.finish("无法启动系统屏幕共享。") }
                }
            }
        }
    }

    nonisolated func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in self?.finish("已取消屏幕共享。") }
    }

    nonisolated func contentSharingPickerStartDidFailWithError(_ error: Error) {
        DispatchQueue.main.async { [weak self] in self?.finish("无法打开屏幕共享选择器。") }
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.stream === stream else { return }
            self.finish("系统已停止屏幕共享。")
        }
    }
}

@available(iOS 27.0, macOS 27.0, *)
private final class ScreenOutput: NSObject, SCStreamOutput {
    let queue = DispatchQueue(label: "remote.capture.video", qos: .userInitiated)
    private let encoder = FrameEncoder()
    private var enabled = true

    // Drain pending work before a different session can start receiving frames.
    func disable() { queue.sync { enabled = false } }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
                of type: SCStreamOutputType) {
        guard enabled, type == .screen, sampleBuffer.isValid, let pixels = sampleBuffer.imageBuffer else { return }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
            as? [[SCStreamFrameInfo: Any]]
        if let status = attachments?.first?[.status] as? Int,
           status != SCFrameStatus.complete.rawValue && status != SCFrameStatus.started.rawValue { return }
        let orientation = (attachments?.first?[.videoOrientation] as? NSNumber)?.int32Value ?? 1
        encoder.send(pixels, orientation: orientation)
    }
}
#endif

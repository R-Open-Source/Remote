import CoreMedia
import Foundation
import ReplayKit

/// The extension owns the Route connection while the containing app may be suspended.
/// The socket is kept open as a revocable capability, including during background capture.
final class SampleHandler: RPBroadcastSampleHandler {
    private let queue = DispatchQueue(label: "remote.broadcast")
    private var timer: DispatchSourceTimer?
    private var pipe: BroadcastPipe?
    private var login: String?
    private var stage = Stage.closed
    private var deadline = DispatchTime.now()
    private var fingerprint: String?
    private var approved = false
    private var authorized = false
    private var paused = false
    private var encoder: FrameEncoder?

    private enum Stage { case starting, booting, importing, pairing, live, closed }

    override func broadcastStarted(withSetupInfo setupInfo: [String: NSObject]?) {
        queue.sync {
            stage = .starting
            approved = false
            authorized = false
            paused = false
            fingerprint = nil
            do {
                pipe = try BroadcastPipe.open(BroadcastPipe.endpoint(), listen: false)
                deadline = .now() + 20
                let poll = DispatchSource.makeTimerSource(queue: queue)
                poll.schedule(deadline: .now(), repeating: .milliseconds(40))
                poll.setEventHandler { [weak self] in self?.tick() }
                timer = poll
                poll.resume()
            } catch {
                end("请先在 Remote 中接受观看请求。")
            }
        }
    }

    private func tick() {
        guard let pipe else { return }
        if stage != .live && DispatchTime.now() > deadline {
            return end("等待共享授权超时。")
        }
        do {
            if let data = try pipe.read() {
                if stage == .starting {
                    guard let login = String(data: data, encoding: .utf8), !login.utf8.contains(0)
                    else { return end("共享授权无效。") }
                    self.login = login
                    stage = .booting
                    Bridge.start()
                    Bridge.send(["type": "ready"])
                } else {
                    guard stage == .pairing, let fingerprint, !approved,
                          String(data: data, encoding: .utf8) == fingerprint
                    else { return end("请重新核对设备指纹。") }
                    approved = true
                    Bridge.send(["type": "approve", "control": false, "rift": false])
                }
            }
            if stage != .starting { Bridge.poll(receive) }
        } catch {
            end("屏幕共享已结束。")
        }
    }

    private func receive(_ event: Message) {
        guard let pipe, let type = event["type"] as? String else { return }
        switch type {
        case "state":
            if stage == .booting {
                guard event["phase"] as? String == "offline", let login else {
                    return end("请重新启动屏幕直播。")
                }
                stage = .importing
                self.login = nil
                remote_import_login(login)
                return
            }
            if stage == .importing {
                guard event["phase"] as? String == "idle" else {
                    return end("请重新登录后发起屏幕共享。")
                }
                stage = .pairing
                deadline = .now() + 330
                Bridge.send(["type": "acceptCall"])
                return
            }
            guard event["role"] as? String == "host",
                  event["control"] as? Bool == false, event["rift"] as? Bool == false
            else { return end(event["message"] as? String ?? "共享已结束。") }
            switch event["phase"] as? String {
            case "verify":
                fingerprint = event["fingerprint"] as? String
            case "live":
                guard approved else { return end("未确认共享。") }
                stage = .live
            case "waiting", "connecting":
                if stage == .live {
                    // Route is changing paths. Retain permission, pause frame submissions.
                    stage = .pairing
                    deadline = .now() + 30
                }
            default:
                return end("共享已结束。")
            }
            do { try pipe.write(JSONSerialization.data(withJSONObject: event)) }
            catch { end("Remote 已退出。") }
        case "capture":
            guard approved, event["control"] as? Bool == false else { return end("仅允许查看屏幕。") }
            authorized = true
        case "stopCapture":
            end("共享已结束。")
        default:
            break
        }
    }

    override func processSampleBuffer(_ sampleBuffer: CMSampleBuffer, with type: RPSampleBufferType) {
        guard type == .video else { return }
        queue.sync {
            guard stage == .live, authorized, !paused, let image = sampleBuffer.imageBuffer else { return }
            let orientation = CMGetAttachment(sampleBuffer, key: RPVideoSampleOrientationKey as CFString,
                                               attachmentModeOut: nil) as? NSNumber
            if encoder == nil { encoder = FrameEncoder() }
            encoder?.send(image, orientation: orientation?.int32Value ?? 1)
        }
    }

    override func broadcastPaused() { queue.sync { paused = true } }
    override func broadcastResumed() { queue.sync { paused = false } }
    override func broadcastFinished() { queue.sync { end(nil) } }

    private func end(_ message: String?) {
        guard stage != .closed else { return }
        let started = stage != .starting
        stage = .closed
        timer?.cancel()
        timer = nil
        login = nil
        encoder = nil
        pipe = nil
        if started { Bridge.stop() }
        guard let message else { return }
        DispatchQueue.main.async { [weak self] in
            self?.finishBroadcastWithError(NSError(domain: "Remote.Broadcast", code: 1,
                                                   userInfo: [NSLocalizedDescriptionKey: message]))
        }
    }
}

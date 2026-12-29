import Foundation

/// Link the real macOS Rust build and exercise the iOS FFI without starting any capture.
@main
enum BridgeSmoke {
    static func main() {
        remote_start("iOS")
        Bridge.send(["type": "ready"])
        requireOffline(error: false)
        remote_import_login("{}")
        requireOffline(error: true)
        Bridge.stop()
        print("iOS bridge startup and invalid authorization rejection passed (macOS core)")
    }

    private static func requireOffline(error: Bool) {
        for _ in 0..<100 {
            var matched = false
            Bridge.poll { event in
                matched = event["type"] as? String == "state" && event["phase"] as? String == "offline"
                    && event["platform"] as? String == "iOS"
                    && ((event["message"] as? String ?? "").isEmpty != error)
            }
            if matched && remote_export_login() == nil { return }
            Thread.sleep(forTimeInterval: 0.01)
        }
        print("Expected a logged-out client with no exported authorization")
        exit(1)
    }
}

import Foundation

typealias Message = [String: Any]

enum Bridge {
    static func send(_ payload: Message) {
        guard let bytes = try? JSONSerialization.data(withJSONObject: payload) else { return }
        remote_command(String(decoding: bytes, as: UTF8.self))
    }

    static func poll(_ body: (Message) -> Void) {
        for _ in 0..<12 {
            guard let raw = remote_poll() else { return }
            defer { remote_free(raw) }
            let bytes = Data(bytes: raw, count: strlen(raw))
            if let event = try? JSONSerialization.jsonObject(with: bytes) as? Message {
                body(event)
            }
        }
    }

    static func stop() { send(["type": "stop"]) }
}

import Foundation

typealias Message = [String: Any]

enum Bridge {
    static func start() {
        // App Group members share the directory checkpoint so a broadcast
        // cannot roll the containing application back to an older target.
        let manager = FileManager.default
        let group = Bundle.main.object(forInfoDictionaryKey: "RemoteAppGroup") as? String
        let root = group.flatMap { manager.containerURL(forSecurityApplicationGroupIdentifier: $0) }
            ?? manager.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        var folder = root.appendingPathComponent("Reign", isDirectory: true)
        do {
            try manager.createDirectory(at: folder, withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700, .protectionKey: FileProtectionType.complete])
            var flags = URLResourceValues()
            flags.isExcludedFromBackup = true
            try folder.setResourceValues(flags)
            remote_start_at("iOS", folder.path)
        } catch {
            // Fail closed: the core will reject login without a private store.
            remote_start("iOS")
        }
    }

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

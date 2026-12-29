import Darwin
import Foundation

/// One local stream between the presenting app and its ReplayKit upload extension.
/// Only the socket name is in the private app group. No credential, user input or
/// screen image is written there. A closed descriptor cancels this broadcast.
final class BroadcastPipe {
    enum Failure: Error { case unavailable, disconnected, badMessage }
    private var descriptor: Int32
    private var listeningAt: String?
    private var buffered = Data()
    private static let limit = 32 * 1024

    static func endpoint() throws -> String {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "RemoteAppGroup") as? String,
              let folder = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group)
        else { throw Failure.unavailable }
        return folder.appendingPathComponent("rp").path
    }

    private init(_ descriptor: Int32) throws {
        guard descriptor >= 0 else { throw Failure.unavailable }
        self.descriptor = descriptor
        var yes: Int32 = 1
        var size: Int32 = 64 * 1024
        guard setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &yes, socklen_t(MemoryLayout.size(ofValue: yes))) == 0
                && setsockopt(descriptor, SOL_SOCKET, SO_SNDBUF, &size, 4) == 0
                && setsockopt(descriptor, SOL_SOCKET, SO_RCVBUF, &size, 4) == 0
        else { throw Failure.unavailable }
    }

    deinit {
        Darwin.close(descriptor)
        if let path = listeningAt { unlink(path) }
    }

    static func open(_ path: String, listen: Bool) throws -> BroadcastPipe {
        var address = sockaddr_un()
        let name = Array(path.utf8) + [UInt8(0)]
        guard name.count <= MemoryLayout.size(ofValue: address.sun_path) else { throw Failure.unavailable }
        address.sun_family = sa_family_t(AF_UNIX)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: name) }
        let pipe = try BroadcastPipe(socket(AF_UNIX, SOCK_STREAM, 0))
        let length = socklen_t(address.sun_len)
        let fd = pipe.descriptor
        try withUnsafePointer(to: &address) { raw in
            try raw.withMemoryRebound(to: sockaddr.self, capacity: 1) { pointer in
                if listen {
                    unlink(path)
                    guard Darwin.bind(fd, pointer, length) == 0 else { throw Failure.unavailable }
                    pipe.listeningAt = path
                    guard Darwin.listen(fd, 1) == 0, fcntl(fd, F_SETFL, O_NONBLOCK) == 0
                    else { throw Failure.unavailable }
                } else if Darwin.connect(fd, pointer, length) != 0 {
                    throw Failure.unavailable
                }
            }
        }
        return pipe
    }

    func accept() throws -> BroadcastPipe? {
        let fd = Darwin.accept(descriptor, nil, nil)
        if fd < 0, errno == EAGAIN || errno == EINTR { return nil }
        return try BroadcastPipe(fd)
    }

    /// Messages are length-prefixed and small. Cut the session on overload.
    func write(_ data: Data) throws {
        guard !data.isEmpty, data.count <= Self.limit else { throw Failure.badMessage }
        var length = UInt32(data.count).bigEndian
        var packet = Data(bytes: &length, count: 4)
        packet.append(data)
        let sent = packet.withUnsafeBytes { Darwin.send(descriptor, $0.baseAddress, $0.count, MSG_DONTWAIT) }
        guard sent == packet.count else { throw Failure.disconnected }
    }

    func read() throws -> Data? {
        if let packet = try extract() { return packet }
        var chunk = [UInt8](repeating: 0, count: 4096)
        let count = Darwin.recv(descriptor, &chunk, chunk.count, MSG_DONTWAIT)
        if count < 0, errno == EAGAIN || errno == EINTR { return nil }
        guard count > 0 else { throw Failure.disconnected }
        buffered.append(contentsOf: chunk.prefix(count))
        return try extract()
    }

    private func extract() throws -> Data? {
        guard buffered.count >= 4 else { return nil }
        let length = buffered.prefix(4).reduce(0) { ($0 << 8) | Int($1) }
        guard 1...Self.limit ~= length else { throw Failure.badMessage }
        guard buffered.count >= 4 + length else { return nil }
        let packet = Data(buffered.dropFirst(4).prefix(length))
        buffered.removeFirst(length + 4)
        return packet
    }
}

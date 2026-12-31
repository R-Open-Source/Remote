"""Two local port-translating UDP filters plus a minimal STUN test observer.

Accept only datagrams originating at the selected local interface. An external
packet is deliverable only if its recipient has already sent to that mapping.
No public observer, change to system networking or real device is involved.
"""

import contextlib
import ipaddress
import re
import select
import socket
import struct
import subprocess
import sys
import threading

COOKIE = 0x2112A442


def local_ipv4():
    command = (
        ["ifconfig"]
        if sys.platform == "darwin"
        else ["ip", "-4", "address", "show", "up"]
    )
    output = subprocess.check_output(command, text=True)
    for ip in re.findall(r"\binet (\d+\.\d+\.\d+\.\d+)", output):
        addr = ipaddress.ip_address(ip)
        if not (
            addr.is_loopback
            or addr.is_link_local
            or addr.is_multicast
            or addr.is_unspecified
        ):
            return ip
    raise RuntimeError(
        "An active non-loopback IPv4 address is needed for the NAT fixture"
    )


def response(ip, port, transaction):
    value = struct.pack(
        "!BBHI", 0, 1, port ^ (COOKIE >> 16), int(ipaddress.ip_address(ip)) ^ COOKIE
    )
    return struct.pack("!HHI12sHH", 0x101, 12, COOKIE, transaction, 0x20, 8) + value


@contextlib.contextmanager
def two_nats(blocked=False, drop_first=0):
    ip = local_ipv4()
    stop = threading.Event()
    with contextlib.ExitStack() as stack:

        def udp():
            sock = stack.enter_context(socket.socket(socket.AF_INET, socket.SOCK_DGRAM))
            sock.bind((ip, 0))
            return sock

        observer = udp()
        public = [udp(), udp()]
        private = []
        opened = set()
        errors = []
        counts = {
            "rejected": 0,
            "forwarded": 0,
            "from_other_port": 0,
            "stun": 0,
            "lost": 0,
        }

        def serve():
            try:
                while not stop.is_set():
                    for sock in select.select([observer, *public], [], [], 0.05)[0]:
                        data, src = sock.recvfrom(65536)
                        if src[0] != ip:
                            continue
                        if sock is observer:
                            if len(data) != 20 or data[:8] != struct.pack(
                                "!HHI", 1, 0, COOKIE
                            ):
                                continue
                            if src not in private:
                                if len(private) == 2:
                                    continue
                                private.append(src)
                            index = private.index(src)
                            counts["stun"] += 1
                            # Return a translated port, never the request's local port.
                            endpoint = public[index].getsockname()
                            assert endpoint != src
                            observer.sendto(response(*endpoint, data[8:]), src)
                            continue
                        to = public.index(sock)
                        if len(private) != 2 or private[1 - to] != src:
                            counts["from_other_port"] += 1
                            continue
                        sender = 1 - to
                        opened.add(sender)
                        if blocked or to not in opened:
                            counts["rejected"] += 1
                            continue
                        if to == 0 and counts["lost"] < drop_first:
                            counts["lost"] += 1
                            continue
                        public[sender].sendto(data, private[to])
                        counts["forwarded"] += len(data)
            except (AssertionError, OSError, ValueError, struct.error) as error:
                errors.append(error)

        worker = threading.Thread(target=serve, daemon=True)
        worker.start()
        try:
            yield f"{ip}:{observer.getsockname()[1]}"
        finally:
            stop.set()
            worker.join(2)
            assert not worker.is_alive()
        if errors:
            raise errors[0]
        assert len(private) == 2 and opened == {0, 1}, counts
        assert counts["rejected"] and not counts["from_other_port"], counts
        assert counts["lost"] == drop_first, counts
        assert counts["forwarded"] == 0 if blocked else counts["forwarded"] > 65536, (
            counts
        )
        print(
            f"PASS  two port-restricted mappings, blocked={blocked}, {counts}",
            flush=True,
        )


@contextlib.contextmanager
def server_nats(route, blocked=False, drop_first=0):
    """Translate both clients without impersonating Route, TLS, or the observer.

    The same front port proxies Route's TCP trust discovery and public QUIC.
    Each client socket gets a distinct UDP source for the real Reign gateway.
    The only way to find the other side's translated port is via Remote Server.
    """
    ip = local_ipv4()
    assert route.startswith("route://127.0.0.1:")
    target = ("127.0.0.1", int(route.rsplit(":", 1)[1]))
    stop = threading.Event()
    errors = []
    sent = set()
    counts = {"data": 0, "blocked": 0, "lost": 0, "unexpected": 0}
    with contextlib.ExitStack() as stack:

        def socket_at(kind, address):
            sock = stack.enter_context(socket.socket(socket.AF_INET, kind))
            sock.bind(address)
            return sock

        listener = socket_at(socket.SOCK_STREAM, (ip, 0))
        listener.listen()
        gateway = socket_at(socket.SOCK_DGRAM, listener.getsockname())
        tcp = {}
        sources = {}
        owners = {}

        def pipe(sock):
            other = tcp[sock]
            try:
                buf = sock.recv(65536)
                if buf:
                    other.sendall(buf)
                    return
            except (ConnectionResetError, BrokenPipeError):
                pass
            del tcp[sock], tcp[other]
            sock.close()
            other.close()

        def route_packet():
            data, peer = gateway.recvfrom(65536)
            if peer[0] != ip:
                return
            if peer not in sources:
                # Only a real QUIC Initial may allocate a translated endpoint.
                assert len(data) >= 1200 and data[0] & 0xC0 == 0xC0
                assert len(sources) < 32
                outside = socket_at(socket.SOCK_DGRAM, (ip, 0))
                assert outside.getsockname() != peer
                sources[peer] = outside
                owners[outside] = peer
            sources[peer].sendto(data, target)

        def peer_packet(sock):
            data, sender = sock.recvfrom(65536)
            if sender == target:
                gateway.sendto(data, owners[sock])
                return
            if sender not in sources:
                counts["unexpected"] += 1
                return
            outbound = sources[sender]
            assert outbound != sock
            sent.add((outbound, sock))
            if blocked or (sock, outbound) not in sent:
                counts["blocked"] += 1
                return
            if counts["lost"] < drop_first:
                counts["lost"] += 1
                return
            outbound.sendto(data, owners[sock])
            counts["data"] += len(data)

        def run():
            try:
                while not stop.is_set():
                    items = [listener, gateway, *tcp, *owners]
                    for sock in select.select(items, [], [], 0.05)[0]:
                        if sock is listener:
                            client, peer = listener.accept()
                            if peer[0] != ip:
                                client.close()
                                continue
                            stack.enter_context(client)
                            server = stack.enter_context(
                                socket.create_connection(target, timeout=3)
                            )
                            client.settimeout(3)
                            tcp[server] = client
                            tcp[client] = server
                        elif sock is gateway:
                            route_packet()
                        elif sock in tcp:
                            pipe(sock)
                        elif sock in owners:
                            peer_packet(sock)
            except (AssertionError, OSError, ValueError) as error:
                errors.append(error)

        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        try:
            yield f"route://{ip}:{gateway.getsockname()[1]}"
        finally:
            stop.set()
            thread.join(4)
            assert not thread.is_alive()
            if errors:
                raise errors[0]
        assert len(sent) == 2 and all((b, a) in sent for a, b in sent), counts
        assert counts["unexpected"] == 0 and counts["blocked"] > 0, counts
        assert counts["lost"] == drop_first
        assert counts["data"] == 0 if blocked else counts["data"] > 65536
        print(
            f"PASS  Remote Server observed both translated sockets via Reign, no STUN, {blocked=}, {counts}",
            flush=True,
        )

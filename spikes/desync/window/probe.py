#!/usr/bin/env python3
"""M6.3 spike: does a small receive window, a small MSS or a split first record get a TLS
handshake past a filter that cuts on the server's first flight? Standard library only."""

import socket
import ssl
import sys
import time

TCP_WINDOW_CLAMP = getattr(socket, "TCP_WINDOW_CLAMP", None)
TIMEOUT = 10

MATRIX = [
    ("discord tls1.3 plain", "updates.discord.com", "1.3", {}),
    ("cloudflare tls1.2 plain", "www.cloudflare.com", "1.2", {}),
    ("discord tls1.2 plain", "updates.discord.com", "1.2", {}),
    ("discord tls1.2 clamp", "updates.discord.com", "1.2", {"rcvbuf": 1, "clamp": 1}),
    ("discord tls1.2 maxseg 536", "updates.discord.com", "1.2", {"maxseg": 536}),
    ("discord tls1.2 maxseg 200", "updates.discord.com", "1.2", {"maxseg": 200}),
    ("discord tls1.2 maxseg 88", "updates.discord.com", "1.2", {"maxseg": 88}),
    (
        "discord tls1.2 clamp+maxseg 88",
        "updates.discord.com",
        "1.2",
        {"rcvbuf": 1, "clamp": 1, "maxseg": 88},
    ),
    ("discord tls1.2 split hello", "updates.discord.com", "1.2", {"split": 40}),
    ("discord.com tls1.2 clamp", "discord.com", "1.2", {"rcvbuf": 1, "clamp": 1}),
]

DISCORD = "updates.discord.com"

TUNING = [
    ("tls1.3 plain", DISCORD, "1.3", {}),
    ("tls1.2 plain", DISCORD, "1.2", {}),
    ("rcvbuf 1 clamp 1 mss 88", DISCORD, "1.2", {"rcvbuf": 1, "clamp": 1, "maxseg": 88}),
    ("clamp 2048 mss 88", DISCORD, "1.2", {"clamp": 2048, "maxseg": 88}),
    ("clamp 4096 mss 88", DISCORD, "1.2", {"clamp": 4096, "maxseg": 88}),
    ("clamp 8192 mss 88", DISCORD, "1.2", {"clamp": 8192, "maxseg": 88}),
    ("clamp 2048 mss 200", DISCORD, "1.2", {"clamp": 2048, "maxseg": 200}),
    ("clamp 4096 mss 536", DISCORD, "1.2", {"clamp": 4096, "maxseg": 536}),
    ("rcvbuf 4096 mss 88", DISCORD, "1.2", {"rcvbuf": 4096, "maxseg": 88}),
    ("delay 3s plain", DISCORD, "1.2", {"delay": 3}),
    ("delay 6s plain", DISCORD, "1.2", {"delay": 6}),
    ("discord.com clamp 2048 mss 88", "discord.com", "1.2", {"clamp": 2048, "maxseg": 88}),
]

ROW = [
    ("tls1.2 plain", DISCORD, "1.2", {}),
    ("rcvbuf 1 clamp 1 mss 88", DISCORD, "1.2", {"rcvbuf": 1, "clamp": 1, "maxseg": 88}),
    ("clamp 1 mss 88", DISCORD, "1.2", {"clamp": 1, "maxseg": 88}),
    ("clamp 1", DISCORD, "1.2", {"clamp": 1}),
]

LISTS = {"matrix": MATRIX, "tune": TUNING, "row": ROW}


def context(version):
    ctx = ssl.create_default_context()
    if version == "1.2":
        ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    else:
        ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    return ctx


def open_socket(host, rcvbuf, clamp, maxseg):
    address = socket.getaddrinfo(host, 443, socket.AF_INET, socket.SOCK_STREAM)[0][4]
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.settimeout(TIMEOUT)
    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    if rcvbuf:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, rcvbuf)
    if clamp and TCP_WINDOW_CLAMP is not None:
        sock.setsockopt(socket.IPPROTO_TCP, TCP_WINDOW_CLAMP, clamp)
    if maxseg:
        sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_MAXSEG, maxseg)
    sock.connect(address)
    return sock, address[0]


def window_scale(sock):
    if not hasattr(socket, "TCP_INFO"):
        return "-"
    try:
        info = sock.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 8)
    except OSError:
        return "-"
    return f"{info[6] & 0x0F}/{info[6] >> 4}"


def probe(host, version, rcvbuf=0, clamp=0, maxseg=0, split=0, delay=0):
    stats = {"recvs": 0, "bytes": 0, "ip": "-"}
    started = time.monotonic()
    try:
        ctx = context(version)
    except ValueError as error:
        return "skip", f"this Python cannot pin TLS {version}: {error}", stats, started
    try:
        sock, stats["ip"] = open_socket(host, rcvbuf, clamp, maxseg)
    except OSError as error:
        return "noconn", str(error), stats, started
    stats["wscale"] = window_scale(sock)
    incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
    tls = ctx.wrap_bio(incoming, outgoing, server_hostname=host)
    first = [True]

    def flush():
        data = outgoing.read()
        if not data:
            return
        if delay and first[0]:
            time.sleep(delay)
        if split and first[0] and len(data) > split:
            sock.sendall(data[:split])
            time.sleep(0.05)
            sock.sendall(data[split:])
        else:
            sock.sendall(data)
        first[0] = False

    def receive():
        data = sock.recv(65536)
        if not data:
            raise EOFError("eof")
        stats["recvs"] += 1
        stats["bytes"] += len(data)
        incoming.write(data)

    try:
        while True:
            try:
                tls.do_handshake()
                flush()
                break
            except ssl.SSLWantReadError:
                flush()
                receive()
        stats["handshake_ms"] = round((time.monotonic() - started) * 1000)
        if clamp and TCP_WINDOW_CLAMP is not None:
            sock.setsockopt(socket.IPPROTO_TCP, TCP_WINDOW_CLAMP, 1 << 20)
        tls.write(f"GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n".encode())
        flush()
        reply = b""
        while b"\r\n" not in reply:
            try:
                reply += tls.read(4096)
            except ssl.SSLWantReadError:
                receive()
        status = reply.split(b"\r\n", 1)[0].decode(errors="replace")
        subject = dict(item[0] for item in tls.getpeercert()["subject"]).get("commonName", "?")
        return "ok", f"{tls.version()} CN={subject} {status}", stats, started
    except EOFError:
        return "eof", "closed by peer", stats, started
    except ConnectionResetError:
        return "reset", "connection reset", stats, started
    except socket.timeout:
        return "timeout", f"no answer in {TIMEOUT}s", stats, started
    except (ssl.SSLError, OSError) as error:
        return "error", str(error), stats, started
    finally:
        sock.close()


def report(label, outcome):
    result, detail, stats, started = outcome
    total = round((time.monotonic() - started) * 1000)
    handshake = stats.get("handshake_ms", "-")
    print(
        f"{label:<32} {result:<7} ip={stats['ip']:<15} ws={stats.get('wscale', '-')} "
        f"hs={handshake}ms total={total}ms recvs={stats['recvs']} bytes={stats['bytes']} {detail}",
        flush=True,
    )


def main():
    if len(sys.argv) < 2 or sys.argv[1] not in LISTS:
        print("usage: probe.py matrix|tune [rounds]", file=sys.stderr)
        return 2
    cases = LISTS[sys.argv[1]]
    rounds = int(sys.argv[2]) if len(sys.argv) > 2 else 2
    failures = 0
    for round_number in range(rounds):
        print(f"== round {round_number + 1}", flush=True)
        for label, host, version, options in cases:
            outcome = probe(host, version, **options)
            failures += outcome[0] != "ok"
            report(label, outcome)
            time.sleep(0.5)
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main())

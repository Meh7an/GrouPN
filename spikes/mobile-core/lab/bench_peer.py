#!/usr/bin/env python3
"""The hub side of the app's throughput run: after one byte, `u` reads and discards until the
client closes, `d` writes zeros until it does. Usage: bench_peer.py <address> <port>."""

import socket
import sys
import threading
import time

CHUNK = 64 * 1024


def serve(connection: socket.socket) -> None:
    with connection:
        mode = connection.recv(1)
        moved = 0
        started = time.monotonic()
        try:
            if mode == b"u":
                while chunk := connection.recv(CHUNK):
                    moved += len(chunk)
            elif mode == b"d":
                zeros = bytes(CHUNK)
                while True:
                    connection.sendall(zeros)
                    moved += CHUNK
        except OSError:
            pass
        seconds = time.monotonic() - started
        mbps = moved * 8 / seconds / 1_000_000 if seconds > 0 else 0
        print(f"{mode.decode(errors='replace')} {moved} bytes {seconds:.2f} s {mbps:.0f} Mbps",
              flush=True)


def main() -> None:
    address, port = sys.argv[1], int(sys.argv[2])
    listener = socket.create_server((address, port), reuse_port=True)
    print(f"bench peer on {address}:{port}", flush=True)
    while True:
        connection, _ = listener.accept()
        threading.Thread(target=serve, args=(connection,), daemon=True).start()


if __name__ == "__main__":
    main()

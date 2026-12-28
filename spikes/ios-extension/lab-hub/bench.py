#!/usr/bin/env python3
"""The hub side of the trial's throughput and load runs: after one byte, `u` reads and discards
until the client closes, `d` writes zeros until it does. Usage: bench.py PORT ADDRESS..."""

import socket
import sys
import threading
import time

CHUNK = 64 * 1024


def serve(connection: socket.socket) -> None:
    with connection:
        moved = 0
        started = time.monotonic()
        mode = b"?"
        try:
            mode = connection.recv(1)
            if mode == b"u":
                while chunk := connection.recv(CHUNK):
                    moved += len(chunk)
            elif mode == b"d":
                zeros = bytes(CHUNK)
                while True:
                    moved += connection.send(zeros)
        except OSError:
            pass
        seconds = time.monotonic() - started
        mbps = moved * 8 / seconds / 1_000_000 if seconds > 0 else 0
        print(f"{mode.decode(errors='replace')} {moved} bytes {seconds:.2f} s {mbps:.0f} Mbps",
              flush=True)


def listen(address: str, port: int) -> None:
    listener = socket.create_server((address, port), backlog=512)
    print(f"bench on {address}:{port}", flush=True)
    while True:
        connection, _ = listener.accept()
        threading.Thread(target=serve, args=(connection,), daemon=True).start()


def main() -> None:
    port, addresses = int(sys.argv[1]), sys.argv[2:]
    threads = [threading.Thread(target=listen, args=(address, port)) for address in addresses]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()


if __name__ == "__main__":
    main()

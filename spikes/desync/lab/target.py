"""M6.0's REALITY target in the hub namespace: a TLS 1.3 server that serves many connections at
once (openssl s_server serves one, and the hub's target dials queued behind it).

Usage: python3 target.py HOST PORT CERT KEY
"""

import socketserver
import ssl
import sys

IDLE_SECS = 30
RESPONSE = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(IDLE_SECS)
        try:
            with self.server.context.wrap_socket(self.request, server_side=True) as tls:
                if tls.recv(4096):
                    tls.sendall(RESPONSE)
        except (OSError, ssl.SSLError):
            pass


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True
    request_queue_size = 1024


def main():
    host, port, cert, key = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_3
    context.load_cert_chain(cert, key)
    with Server((host, port), Handler) as server:
        server.context = context
        print(f"target: {host}:{port}", flush=True)
        server.serve_forever()


if __name__ == "__main__":
    main()

# M0.8 transport spike: notes

Throwaway. Question: can an in-process Rust VLESS + REALITY + Vision client, with a Rust-owned
TUN, replace sing-box on nodes without losing speed? The server and the phones keep sing-box.

## Setup

- Machine: royalmac, Apple M3 Max (14 cores), 36 GB, macOS 27.0.
- Server side, all on loopback: sing-box 1.14.4 (the live server's version) with a VLESS
  inbound on 127.0.0.1:8443, flow `xtls-rprx-vision`, REALITY with handshake
  `www.microsoft.com:443`, throwaway keys. iperf3 3.22.1 listens on 127.0.0.1:7001.
- Clients:
  - sing-box 1.14.4, uTLS `chrome` (royalmac's installed binary);
  - cfal/shoes v0.3.8 (`7680938b`, 2026-11-16), built with Rust 1.100.0;
  - leaf v0.14.2 (`4cb24808`, 2026-02-25, the newest tag; master is newer), built with Rust
    1.100.0, default features (ring).
- Frame path: iperf3 -> the client's forward inbound on 127.0.0.1:7000 -> REALITY -> the
  server -> 127.0.0.1:7001. This is wgframe's single TCP stream. leaf has no listening
  forward inbound (its `cat` inbound reads stdin), so it runs only on the TUN path.
- TUN path: iperf3 to 198.19.255.1:7001 -> a utun that captures only 198.19.255.1/32 -> the
  client -> REALITY -> the server, which rewrites 198.19.255.1 to 127.0.0.1. Needs root.

## Files

- `bench.sh`: `render`, `smoke`, `interop`, `frame`, `tun` (root), `summary`, `hello`. Keys come
  from `~/Files/groupn-m0.8/keys/bench.env`; rendered configs, logs and results stay in
  `~/Files/groupn-m0.8/`, outside the repo.
- `configs/`: templates with `@...@` placeholders; no secrets. Not named `sing-box*.json`,
  which `.gitignore` drops.
- `clienthello-dump/`: std-only crate. `listen ADDR OUT` saves the first TLS record a client
  sends; `show FILE...` prints JA4_a, JA4_r (the unhashed JA4) and the raw lists.

## Findings

- Interop: shoes and leaf both pass VLESS + REALITY + Vision through sing-box 1.14.4's
  REALITY server (`bench.sh interop`). shoes offers X25519MLKEM768 first and sing-box 1.14.4
  accepts it.
- ClientHello, 3 connections each, against `clienthello-dump`:

  | Client | JA4_a | Ciphers | Extensions | GREASE | Key shares |
  |---|---|---|---|---|---|
  | sing-box 1.14.4 uTLS chrome | t13d1516h2 | 15 | 16, order random per connection | yes | GREASE, X25519 |
  | shoes 0.3.8 | t13d0310h2 | 3 | 10, order random per connection | no | X25519MLKEM768, X25519 |
  | leaf 0.14.2 | t13d1011h2 | 10 (with 00ff SCSV) | 11, order random per connection | no | X25519 |

  JA4_r is identical across a client's own connections. Neither Rust client resembles
  sing-box's Chrome shape. sing-box's own shape has no post-quantum key share; whether that
  still matches Chrome 158 (installed here) is not checked.

- Frame path, 6 rounds of 30 s, client order and direction alternating, one
  `benchmark_exclusive` lease per round (2026-11-29). Rounds 1-2 ran beside about 28% GPU
  load from outside the sessions; rounds 3-6 were quiet (CPU noise 1.5-3.1% on average).
  Cores are the client process's CPU seconds per second.

  | Direction | sing-box median (min-max) Mbps | shoes median (min-max) Mbps | shoes/sing-box | Client cores sing-box / shoes |
  |---|---|---|---|---|
  | up | 8094 (7432-8212) | 8048 (7424-8336) | 0.99 | 0.92 / 0.73 |
  | down | 9883 (8623-10109) | 9177 (8320-9280) | 0.93 | 1.15 / 1.27 |

  Quiet rounds only: up 8158 against 8236 (1.01), down 9905 against 9248 (0.93). The server's
  sing-box used the same CPU with either client (1.3 cores up, 0.9-1.0 down).
  On this path shoes is level upstream with about 20% less CPU, and about 7% slower downstream
  with more CPU.

- TUN path, 3 rounds of 20 s (rounds 2-4), client order rotating, MTU 9000 on every TUN,
  run by Mehran with sudo (2026-11-30). The `benchmark_exclusive` lease expired 180 s after its
  grant, so most of the run had no exclusive machine and no noise report; the numbers may be
  disturbed. Two earlier sing-box round-1 rows from stopped runs are left out.

  | Client | down median (min-max) Mbps | up median (min-max) Mbps | Client cores down / up |
  |---|---|---|---|
  | sing-box 1.14.4 (default stack) | 8555 (8308-8673) | 6696 (6531-6700) | 2.04 / 1.74 |
  | shoes 0.3.8 | 8980 (8898-9028) | 4038 (3616-4152) | 1.65 / 1.37 |
  | leaf 0.14.2 (lwip) | 22 (21-22) | 200 (0-723), stalls | 1.10 / 1.29 |

  shoes/sing-box: down 1.05, up 0.60. leaf's TUN is unusable on macOS at this tag: about
  22 Mbps down, and its uploads stall until iperf3's 120 s receive timeout.
- macOS TUN facts: shoes on macOS passes no device name (it got the next free utun, utun12),
  sets no address and leaves the device down; its name, address, netmask and up step are Linux
  only (`tun_server.rs`), so `bench.sh` finds the new utun and sets it up, as an agent would.
  leaf got the `utun98` it asked for, with its address.

## Verdict

Speed: go for shoes. The server's internet link is 1000 Mbps (Mehran, 2026-11-30), and every
path, LAN traffic included, crosses it. shoes' slowest median (TUN upload, 4038 Mbps) is about
4 times that, so its 0.60 there against sing-box does not limit a node. Against sing-box at the
0.90 bar it passes the frame path (up 0.99, down 0.93) and TUN download (1.05).

leaf is out: its TUN is unusable on macOS at v0.14.2.

Fingerprint: open, and under the gate's rule no node switches until it is solved. Neither Rust
client sends a Chrome-like ClientHello. Closing it needs a Chrome-shaped ClientHello on a TLS
stack that lets REALITY set the session id (shoes' rustls fork, or BoringSSL bindings), and a
current Chrome capture to compare against (sing-box's own uTLS chrome shape has no
post-quantum key share).

Also open for a real switch: shoes is not on crates.io at 0.3.8 (forked rustls, smoltcp, h3,
BLAKE3 and hickory-dns pinned by git), and on macOS the agent must configure the utun itself.

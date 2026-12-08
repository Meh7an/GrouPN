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

# M0.9: Chrome-shaped REALITY ClientHello in Rust

Question: can a Rust client send a ClientHello shaped like current Chrome's that also carries
REALITY's sealed session id, accepted by sing-box 1.14.4 and still above 1000 Mbps?

## Target: Chrome 158.0.8127.37 on royalmac (2026-11-30)

`clienthello-dump listen 127.0.0.1:9443`, Chrome opened `https://localhost:9443`, 3
connections, 1917-2013 bytes, one TLS record (record version 0301):

- JA4_r `t13d1517h2_002f,0035,009c,009d,1301,1302,1303,c013,c014,c02b,c02c,c02f,c030,cca8,cca9_0005,000a,000b,000d,0012,0017,001b,0023,002b,002d,0033,44cd,ca34,fe0d,ff01_0904,0905,0906,0403,0804,0401,0503,0805,0501,0806,0601`,
  the same on all 3.
- Ciphers: GREASE, then 1301,1302,1303,c02b,c02f,c02c,c030,cca9,cca8,c013,c014,009c,009d,
  002f,0035.
- 17 extensions, shuffled per connection between a leading empty GREASE extension and a
  trailing one holding one zero byte: SNI, EMS, renegotiation_info, groups, point formats,
  ALPN (h2, http/1.1), status_request, signature_algorithms, SCT, key_share, psk modes,
  supported_versions, compress_certificate (brotli), session_ticket, ALPS (`44cd`, h2), trust
  anchors (`ca34`, 28 ids, 186 bytes), GREASE ECH (`fe0d`, payload 144 or 240 bytes seen). No
  padding.
- Groups: GREASE, X25519MLKEM768, X25519, P-256, P-384. Key shares: GREASE (1 byte),
  X25519MLKEM768 (1216), X25519 (32). The hybrid's X25519 half and the standalone X25519 share
  use different keys.
- Signature algorithms start with a GREASE value, then ML-DSA (0904, 0905, 0906), then the
  classic list. GREASE values differ per slot and per connection.
- Against M0.8's sing-box uTLS chrome (`t13d1516h2`): Chrome 158 adds the trust anchors
  extension, the signature GREASE and ML-DSA, and the X25519MLKEM768 share.
- A first capture (`hello/apple-unknown-*.bin`, `t13d2013h2`: 3DES suites, fixed order, no
  ALPS or ECH) came from Apple's TLS stack, not Chrome, and is not the target.

## Candidates

1. BoringSSL through `boring` 5.6.1 (or `boring2` 4.15.15): fails its precondition. Neither
   binding, nor BoringSSL's `ssl.h`, lets a client set the legacy session id after the hello
   is built or reach the X25519 key share's private key; the ClientHello callbacks are
   server-side. Only a patched BoringSSL could do REALITY; not tried.
2. shoes' rustls fork (`cfal/rustls` `f1a23c18`), patched: the winner.
   - `rustls-chrome158.patch`: one optional `ClientHooks::client_hello` hook that replaces the
     encoded hello before the session id is sealed; rustls checks that the replacement keeps
     its random, a 32-byte session id and every key share it offered.
   - `reality-hello` (this folder): Chrome 158's lists as data, the ClientHello builder and
     the REALITY session-id seal (RustCrypto AES-GCM and HKDF), 14 unit tests, one against the
     Chrome capture in `fixtures/`.
   - `shoes-chrome158.patch`: shoes' REALITY client calls `reality-hello` for the hello and the
     seal, uses a separate X25519 key for the standalone share like Chrome, and checks every
     seal against its own aws-lc-rs implementation (`M0.9 seal cross-check ok` in the log).
   - Built in `~/Files/groupn-m0.9/` (clones of the fork and of shoes v0.3.8), into the M0.8
     shoes `target/` to save disk; 3 min 53 s.
3. Our own TLS 1.3 client: not needed.

## Findings

- ClientHello, 3 connections against `clienthello-dump`: JA4_r equal to Chrome 158's, the
  extension order different on each, GREASE values different on each.
- Interop with sing-box 1.14.4's REALITY server: 5 of 5 `bench.sh interop shoes` runs pass. The
  M0.8 shoes binary passed 3 of 5 in the same session: the misses are the harness (`nc -l`
  serves one connection, and the port probe can take it), not REALITY.
- Frame path, 3 rounds of 30 s, client order and direction alternating, one
  `benchmark_exclusive` lease for the whole run (2026-11-30, outside noise 3.6% CPU on average,
  12% peak):

  | Direction | sing-box median (min-max) Mbps | shoes Chrome 158 median (min-max) Mbps | shoes/sing-box | Client cores sing-box / shoes |
  |---|---|---|---|---|
  | up | 8083 (7992-8096) | 7956 (7945-8168) | 0.98 | 0.95 / 0.86 |
  | down | 9910 (9873-9915) | 9211 (9041-9237) | 0.93 | 1.12 / 1.25 |

  The same ratios as M0.8's unpatched shoes (0.99, 0.93): the Chrome-shaped hello costs nothing
  measurable on a long stream.

## Verdict

Pass. JA4_r equal to Chrome 158's, REALITY accepted by sing-box 1.14.4, and the frame path at
about 8 and 9 times the 1000 Mbps bar. The proposed amendments to the method, decisions 2-3,
the Tech Stack, M0.7 and M2.1-M2.5 wait on Mehran. Not covered: the TUN path, Windows and
Linux, a live server, an Xray server, and anything past the ClientHello.

# M0.10: Rust TUN on Windows

Question: can the agent own a TUN on Windows, where shoes has none, and carry a stream through
REALITY at 1000 Mbps or more both ways?

## Setup

- Machine: ROYAL-PC, 16 logical cores, 64 GB, Windows 11 Pro (10.0.26300), Rust 1.100.0.
- `tun-windows` (this folder): wintun 0.14.1 through tun-rs 2.8.18 and smoltcp 0.14.0, shaped
  like shoes' unix TUN. One OS thread owns smoltcp and the device and sleeps on wintun's read
  event plus an interrupt event; any-ip with a listening socket per SYN; a tokio task per flow
  carries it to a target chosen by destination port, through two 8 x 128 KiB channels.
  - Adapter `groupn-bench` (fixed GUID), 172.20.0.1/30 with no gateway, MTU 9000; only
    198.19.255.1/32 is routed in (`netsh ... store=active`). Enter removes the route and drops
    the adapter; Ctrl+C skips that.
  - `blast`: one TCP stream for 30 s with iperf3's 128 KiB writes, timed by the receiver from
    its first byte to the FIN, since ESnet builds no Windows iperf3. Upload reports come back
    in a 16-byte summary after the client's half-close; the server also prints them.
- Paths:
  - direct: blast -> TUN -> stack -> 127.0.0.1:7001 (blast server), the TUN's ceiling;
  - reality: blast -> TUN -> stack -> shoes `portforward` on 127.0.0.1:7100 -> REALITY + Vision
    -> sing-box 1.14.4 on 127.0.0.1:8443 (throwaway keys) -> 127.0.0.1:7001. shoes is the M0.9
    build (Chrome 158 hello, `M0.9 seal cross-check ok` in its log), built on Windows from the
    tag and both patches in 9 min 43 s; its `tun`, `smoltcp` and `etherparse` dependencies are
    unused there.
  - comparison: sing-box 1.14.4's own TUN (`groupn-sbtun`, 172.21.0.1/30, the same /32) with
    its REALITY outbound to the same server.
- Port 7000 here is the live wgframe sing-box service's input, so shoes listens on 7100. The
  template's TUN address (172.19.0.1/30) is that service's own TUN; the comparison ran on
  172.21.0.1/30 under its own name.
- Load: Mehran chose not to wait a day for a quiet machine. Every run held a normal lease
  (2 to 3 cores) while another session's job used about 7.4 cores and the machine sat near 80%
  CPU, so these are not `benchmark_exclusive` numbers.

## Findings

- Two stack bugs, found by the smoke runs and fixed, each with a test:
  - The end of a download reached the client only once both directions had ended, so a client
    that keeps its own side open (blast's download) hung. The download now owns its channel.
  - Windows gives a non-blocking socket a 64 KiB send buffer and readies it again only every
    few milliseconds. Uploads into shoes held at 416-471 Mbps while each half alone was fast;
    a Python client into shoes reproduced it (381 Mbps from a non-blocking socket, 2391 with a
    4 MiB send buffer, 2393 from blocking 9000-byte writes). The stack's sockets to targets now
    get a 4 MiB send buffer.
- Bench, 6 rounds of 30 s per direction and path, path order alternating, MTU 9000 (cores are
  CPU time over the run; shoes is the reality path's client):

  | Path | Direction | Median (min-max) Mbps | Spike cores | shoes cores |
  |---|---|---|---|---|
  | direct | up | 11425 (9113-12636) | 1.48 | |
  | direct | down | 3075 (2832-4128) | 0.68 | |
  | reality | up | 2242 (1843-2473) | 0.22 | 0.46 |
  | reality | down | 2533 (2485-2678) | 0.78 | 0.89 |

- MTU 1500, one round: direct 11957 up, 1231 down; reality 1992 up, 1181 down.
- Download is the stack's weaker direction (3.1 Gbps at MTU 9000, 1.2 Gbps at 1500) while the
  spike uses under one core, so its send path toward Windows waits on something; not chased
  here.
- sing-box's TUN, 6 rounds of 30 s per direction, against the reality path:

  | Direction | sing-box TUN median (min-max) Mbps | Rust TUN + shoes median (min-max) Mbps | Rust/sing-box | Client cores sing-box / Rust (spike + shoes) |
  |---|---|---|---|---|
  | up | 2330 (2063-2399) | 2242 (1843-2473) | 0.96 | 1.12 / 0.68 |
  | down | 2771 (2588-2890) | 2533 (2485-2678) | 0.91 | 1.70 / 1.67 |

  sing-box's TUN path drops blast's upload summary after the client's half-close (shoes and
  the spike pass it through), so its upload numbers are the server's own lines.
- Cleanup: none of the five Enter stops left anything. The three checked right after with
  `route print` showed no 198.19.255.1 route and no `GrouPN bench Tunnel` adapter, no later
  interface list showed a leftover, and the stats lines counted every flow opened as closed
  (2 of 2, 7 of 7, 5 of 5). sing-box's TUN also left nothing after Ctrl+C. wintun names the device `<description>
  Tunnel`, so `GrouPN bench Tunnel` is what a cleanup must match.

## Verdict

Pass. The reality path's medians are 2242 up and 2533 down Mbps, with no round under 1843, on a
busy machine; that is 0.96 and 0.91 of sing-box's own TUN with less CPU on upload. smoltcp, the
first candidate, was enough; ipstack and netstack-smoltcp were not tried. Not covered: a quiet
machine, many flows, UDP and IPv6, crash cleanup (an orphaned adapter after Ctrl+C), routing
beside Tailscale beyond the one /32, and a live server.

# M0.11: the node's CDN exit in the Rust transport

Question: can the Rust transport carry the node's `cdn` exit (VLESS over WebSocket + TLS
through Cloudflare) with a Chrome-shaped ClientHello, accepted by sing-box 1.14.4 and above
1000 Mbps both ways, so nodes run no sing-box?

## Setup

- gen.py's CDN shape (the earlier generator at `8d0ea85`): the server inbound is VLESS with no
  `flow`, TLS with a self-signed cert (`sing-box generate tls-keypair CDN_DOMAIN -m 120`) and
  no `alpn`, transport `ws` with only `path`; the client dials CDN_EDGE or CDN_DOMAIN on 443
  with uTLS chrome, `ws` path and `Host: CDN_DOMAIN`, no early data.
- `BENCH_PATH=cdn bench.sh ...` (work folder `~/Files/groupn-m0.11/`): iperf3 -> client on
  127.0.0.1:7000 -> sing-box 1.14.4 `cdn-in` on 127.0.0.1:8443 (`configs/server-cdn.json`,
  throwaway cert for `cdn.groupn.test`, throwaway UUID and path) -> iperf3. Clients:
  `singbox-cdn-client.json` (gen.py's outbound, trusting the cert file) and
  `shoes-cdn-client.json` (TLS pinned to the cert's SHA-256, then websocket, then VLESS).
- shoes v0.3.8 and the rustls fork from M0.9, with both patches here updated:
  - `rustls-chrome158.patch`: beside REALITY's hooks, `ClientConnection::new_with_hello` and a
    `HelloHook` trait (`start_key_exchange`, `client_hello`). rustls keeps its own certificate
    check, random session id and key schedule; the replaced hello is checked as for REALITY
    (random, key shares, a 32-byte session id slot), HelloRetryRequest is refused, and a
    config that allows TLS 1.2, real ECH or early data is refused.
  - `shoes-chrome158.patch`: `ChromeWebSocketHello` sharing M0.9's Chrome key exchange (a
    separate X25519 key for the standalone share); `GROUPN_CHROME_HELLO=1` turns it on for
    every TLS client hop and sets ECH GREASE and TLS 1.3 only; rustls' `brotli` feature on;
    two log lines for the probe; two handshake tests.
  - `reality-hello`: `Shape::Page` (M0.9) and `Shape::WebSocket`, with the `wss://` capture as
    `fixtures/chrome158-wss.bin` and 3 more tests (17 in all).
- Built in `~/Files/groupn-m0.11/` (copies of the M0.9 clones, own `target/`), 3 min 25 s.

## Target: Chrome 158 opening `wss://localhost:9443/` (2026-12-01)

3 of 3 connections: JA4 `t13d1516h1`, ALPN `http/1.1` only and no ALPS (`44cd`); everything
else as M0.9's `https://` capture (ciphers, groups, the two key shares, ML-DSA, trust anchors,
brotli certificate compression, GREASE ECH), order shuffled per connection. A WebSocket on a
fresh connection never offers h2, so an edge can only answer HTTP/1.1, and shoes' HTTP/1.1
Upgrade fits; RFC 8441 is not needed (Chrome uses it only on an existing h2 session).

## Findings

- ClientHello on the CDN leg, 3 connections: shoes' JA4_r equal to Chrome's `wss://` capture
  on all 3. sing-box 1.14.4's uTLS chrome on the same leg differs: it offers ALPN `http/1.1`
  (its `ws` transport sets it) but still sends ALPS for h2, and lacks ML-DSA and trust anchors.
- Interop: both clients carry a byte through sing-box 1.14.4's `cdn-in`.
- Frame path, 3 rounds of 30 s, client order and direction alternating, one
  `benchmark_exclusive` lease (2026-12-01, outside noise 3.7% CPU on average, 10% peak):

  | Direction | sing-box median (min-max) Mbps | shoes Chrome 158 median (min-max) Mbps | shoes/sing-box | Client cores sing-box / shoes |
  |---|---|---|---|---|
  | up | 6029 (5948-6084) | 3821 (3759-3847) | 0.63 | 0.89 / 0.69 |
  | down | 7602 (7573-7607) | 6858 (6796-6983) | 0.90 | 1.16 / 1.29 |

  shoes' upload over WebSocket is the weak side while it uses under one core, so it waits on
  something (frame sizes or flushes in its WebSocket writer); not chased here.
- Handshake tests (shoes, in memory): the hook against a rustls server that compresses its
  certificate with brotli completes, picks `http/1.1` and X25519MLKEM768; a TLS 1.2-capable
  config is refused.
- Cloudflare probe (Mehran's approval, 2026-12-01, one connection from royalmac): the Chrome
  hello to `www.cloudflare.com:443`, certificate checked against webpki roots, then one
  WebSocket Upgrade `GET /`. The edge chose ALPN `http/1.1` and X25519MLKEM768, the handshake
  completed, and the site answered `HTTP/1.1 200 OK` (no upgrade there). Whether the edge sent
  a compressed certificate or ECH retry configs is not visible; rustls accepted whatever it
  sent.
- shoes' own REALITY tests: 66 pass, 3 fail on expectations of shoes' original hello (2 key
  shares where Chrome sends 3 with GREASE; a plain-X25519 config, which Chrome's two-key hello
  cannot use; a different error kind on a real-certificate server). They follow from M0.9's
  hello; the M0.11 refactor keeps its key order and bytes. Not rerun on M0.9's sources, which
  no longer build against the updated `reality-hello`.

## Verdict

Pass. JA4_r equal to Chrome 158's `wss://` hello, sing-box 1.14.4 accepts the stream, and
3821 up / 6858 down Mbps on loopback, several times the 1000 Mbps bar; a Cloudflare edge
completes the handshake and answers HTTP/1.1. Not covered: a run through Cloudflare to our own
origin (CDN_DOMAIN is empty), Cloudflare's idle timeout and restarts on long WebSockets, the
upload gap to sing-box, and Windows and Linux.

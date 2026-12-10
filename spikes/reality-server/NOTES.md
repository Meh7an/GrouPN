# Spike M0.2 (v0.2): a Rust REALITY server

Whether GrouPN's own REALITY + VLESS + Vision server, on the vendored rustls fork, can replace
sing-box on the hub at equal or better speed. Throwaway code; the verdict and Mehran's decisions
are in `plan/PROGRESS.md`.

## Layout

| Path | What |
|---|---|
| `src/hello.rs` | the ClientHello fields read before rustls: random, session id, SNI, TLS 1.3, the first X25519 share |
| `src/auth.rs` | the session-id seal opened (X25519, HKDF-SHA256, AES-256-GCM), short id, optional time limit |
| `src/cert.rs` | one Ed25519 key per server, an Xray-shaped certificate per client with HMAC-SHA512 in its signature field, a signer that ignores the offered schemes |
| `src/record.rs` | the first handshake message read off a socket with its raw bytes kept; the target's first-flight record lengths |
| `src/target.rs` | the target leg: IPv4 only, resolved before the first client and refreshed every minute in the background, 3 s dial timeout |
| `src/server.rs` | accept: dial the target, read the hello, authenticate or relay; `PreparedServerHello`, the flight plan, `new_reality`; serve: VLESS, Vision, wgframe in-process or over loopback |
| `src/tls.rs` | an async stream over `ServerConnection` (adapted from `transport`'s client stream, no raw switch) |
| `src/vision.rs` | Vision, server side: unpadding, padding by Xray's rules, never the raw switch |
| `src/vless.rs` | the VLESS request |
| `tests/handshake.rs` | our `transport` client and plain probes against local targets (rustls TLS 1.3, scripted edge cases) |
| `examples/serve.rs` | the server for the bench, settings in `GROUPN_*` variables |
| `examples/udp_bench.rs` | WireGuard-sized datagrams through the frame path, at a fixed offered rate |
| `bench.sh` | keys, render, interop, smoke, frame (servers rotate, our client fixed), wg (in-process against loopback), summary |
| `configs/shoes-server.json` | shoes v0.3.8 as a REALITY + Vision server |

`wgframe::serve_stream` (in the `wgframe` crate) carries one already-open stream, for the
in-process mode.

## Running

1. Build: `cargo build --release -p reality-server --examples`, `-p transport --example forward`,
   `-p wgframe --bin wgframe`; shoes v0.3.8 in `~/Files/groupn-m0.2/shoes`.
2. `bench.sh keys` (throwaway keys, 0600, never printed), `bench.sh render`.
3. `bench.sh interop groupn|singbox`, `bench.sh frame 3 30`, `UDP_MBPS=500 bench.sh wg 3 30`
   (`WG_SERVER=singbox WG_MODES=loopback` for sing-box's hub), `bench.sh summary frame|wg`. Timed
   runs under one `benchmark_exclusive` lease, in chunks the lease covers.

The target is the real `www.microsoft.com:443`, as on the hub; iperf3 3.22.1 listens on
127.0.0.1:7001.

## Findings

- The fork's server half works as written: no change to `vendor/rustls` was needed.
- Chrome's hello offers no Ed25519, so rustls's normal scheme choice fails
  (`NoSignatureSchemesInCommon`); the signer must ignore the offer, as Xray's server does.
- `www.microsoft.com` sends its first flight as four records: EncryptedExtensions 41 bytes (our
  client's hello) or 53 (sing-box's), Certificate 8273, CertificateVerify 286, Finished 74
  (AES-256-GCM-SHA384). Our flight copies those lengths.
- rustls compresses a target's certificate when the hello offers brotli, so a combined flight
  can be under 200 bytes; the "combined" test is the first record above 128 bytes.
- An unpaced UDP flood above about 1 Gbps into wgframe's client collapses the uplink (the stream
  closes and redials) with sing-box's hub as with ours: a node-side behaviour, not traced here.

# GrouPN

GrouPN (a working name) is the client manager and control plane for a private LAN overlay:
WireGuard, carried by wgframe framing through sing-box VLESS + REALITY. It replaces the
`stealth-lan` generator and tools without changing anything on the wire.

## Layout

| Path | What |
|------|------|
| `shared/` | Types and constants every crate shares |
| `wgframe/` | WireGuard's UDP as one framed TCP stream: a library and a drop-in for the Go tool |
| `proto/` | The app <-> agent protobuf contract |
| `apps/` | The native Windows, macOS and Linux apps |
| `design/` | The UI design |

More crates (`core`, `agent`, `server`, `ctl`) join the workspace as they are built.

## Development

The Rust toolchain is pinned in `rust-toolchain.toml`; rustup picks it up automatically.
Formatting needs a dated nightly, because `rustfmt.toml` uses options that are still
nightly-only. The date lives in `FMT_TOOLCHAIN` in `.github/workflows/ci.yml`.

```sh
rustup toolchain install nightly-2026-11-25 --profile minimal --component rustfmt
cargo +nightly-2026-11-25 fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

CI runs the same checks on Windows, Linux and macOS.

## wgframe

The hub's binary is static (musl) and cross-links from any host with rust-lld:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release -p wgframe --target x86_64-unknown-linux-musl
```

The interop tests run against the Go wgframe and are ignored by default. Two of them idle past
the Go server's 5-minute timeout.

```sh
WGFRAME_GO_BIN=/path/to/go/wgframe cargo test -p wgframe --test relay -- --ignored
```

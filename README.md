# GrouPN

GrouPN (a working name) is the client manager and control plane for a private LAN overlay:
WireGuard, carried by wgframe framing through sing-box VLESS + REALITY. It replaces the
`stealth-lan` generator and tools without changing anything on the wire.

## Layout

| Path | What |
|------|------|
| `shared/` | Types and constants every crate shares |
| `contract/` | The app <-> agent contract in Rust (tonic) and its mapping to `shared` |
| `wgframe/` | WireGuard's UDP as one framed TCP stream: a library and a drop-in for the Go tool |
| `proto/` | The app <-> agent protobuf contract |
| `apps/` | The native Windows, macOS and Linux apps |
| `design/` | The UI design |
| `spikes/` | Throwaway risk spikes: `ipc` (M0.3) gives way to the agent's IPC in M3.1, `macos` (M0.4) to the macOS app |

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

## Agent contract

`proto/groupn/agent/v1/agent.proto` is generated at build time for Rust (`contract/`), C#
(`apps/windows/AgentContract`) and Swift (`apps/macos/AgentContract`), with no protoc installed
anywhere. After changing it, copy it into the Swift package (see `proto/README.md`); a test fails
until the copy matches. CI builds the C# library on Windows and the Swift package on macOS:

```sh
cd apps/windows && dotnet build AgentContract --configuration Release -warnaserror
swift build --package-path apps/macos/AgentContract
swift test --package-path apps/macos/AgentContract
```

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

## IPC spike

`spikes/ipc` serves gRPC on a Windows named pipe and a Linux or macOS Unix socket. Its Windows tests
cover the pipe DACL with restricted tokens, so they need no second account. A C# client
(.NET 10) holds a stream for a set time:

```sh
cargo run -p ipc-spike -- serve groupn-spike
dotnet run --project spikes/ipc/client-cs -- groupn-spike 600
```

The cross-user socket test needs root and util-linux `setpriv`, so it is ignored by default.
Build it for musl and run it in a Linux VM or WSL as root, with `IPC_SPIKE_BIN` pointing at
the Linux `ipc-spike` binary:

```sh
cargo test -p ipc-spike --no-run --target x86_64-unknown-linux-musl
sudo IPC_SPIKE_BIN=target/x86_64-unknown-linux-musl/debug/ipc-spike <uds test binary> --include-ignored
```

On macOS the same test needs only root: run the uds test binary from `cargo test -p ipc-spike
--no-run` with `sudo` and `--include-ignored`.

## macOS spike

`spikes/macos` is a Swift package (runs on macOS 15+, builds with Swift 6.4 tools): the `SpikeClient`
library (grpc-swift-2 over the Unix socket), the `spike-watch` command line and the
`SpikeMenuBar` app. Codegen runs through the grpc-swift-protobuf build plugin, which builds its
own protoc. The tests start the Rust server:

```sh
cargo build -p ipc-spike
IPC_SPIKE_BIN=$PWD/target/debug/ipc-spike swift test --package-path spikes/macos
```

`pkg/build-pkg.sh` builds `target/groupn-spike-pkg/GrouPNSpike.pkg`: the ad-hoc signed daemon,
its launchd plist and the menu-bar app. Its postinstall creates the `_groupnspike` group, adds
the console user and starts the daemon on `/var/run/groupn-spike/ipc.sock`.

```sh
sh spikes/macos/pkg/build-pkg.sh
sudo installer -pkg target/groupn-spike-pkg/GrouPNSpike.pkg -target /
sh spikes/macos/front-test.sh spikes/macos/.build/out/Products/Debug/spike-watch 10 open
sudo sh spikes/macos/pkg/uninstall.sh
```

## Tray spikes

`spikes/tray-windows` is a WinUI 3 app (Windows App SDK 2.7, .NET 10, H.NotifyIcon.WinUI) with
a tray icon, its menu, a popup at the icon and a main window. It builds packaged by default, or
unpackaged and self-contained with `-p:SpikeUnpackaged=true`. Packaged `dotnet run` needs
Developer Mode.

```sh
dotnet build spikes/tray-windows -p:Platform=x64 -p:SpikeUnpackaged=true
WINAPP_CLI_TELEMETRY_OPTOUT=1 dotnet run --project spikes/tray-windows -p:Platform=x64 \
    -p:WinAppRunDevTools=off
```

`spikes/tray-linux` (crate `tray-spike`) is a ksni tray plus a GTK 4 / libadwaita window. It
needs `libgtk-4-dev` and `libadwaita-1-dev` and does nothing on other OSes. To run it from the
app grid, copy the binary to `~/.local/bin` and `groupn.spike.Tray.desktop` to
`~/.local/share/applications` with an absolute `Exec` path.

```sh
cargo build -p tray-spike
```

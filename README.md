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
| `transport/` | The node's way out: VLESS over REALITY with Vision, and over the CDN, with Chrome 158's ClientHello |
| `proto/` | The app <-> agent protobuf contract |
| `agent/` | The privileged agent: its state machine, the contract's service, and the `groupn-agent` service binary |
| `ipc/` | The agent's local transport: a named pipe or Unix socket with caller checks |
| `cli/` | `groupn`, the agent's command line |
| `fake-agent/` | A fake agent on the contract with scripted states, for the apps until the real agent (M3.1) and for UI tests after |
| `apps/` | The native Windows, macOS and Linux apps |
| `packaging/` | The installers: a Windows MSI, a macOS pkg, Linux deb and rpm |
| `design/` | The UI design |
| `spikes/` | Throwaway risk spikes: `ipc` (M0.3) gives way to the agent's IPC in M3.1, `macos` (M0.4) to the macOS app, `sshsig` (M0.6) to the admin API in M3.3, `transport` (M0.8) measured Rust clients against sing-box |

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
until the copy matches. CI builds the C# solution on Windows (the Windows app, below) and the
Swift package on macOS:

```sh
swift build --package-path apps/macos/AgentContract
swift test --package-path apps/macos/AgentContract
```

## Agent service and CLI

`groupn-agent` runs the agent as SYSTEM or root and serves the contract on
`\\.\pipe\ProtectedPrefix\Administrators\GrouPN\agent` (Windows), `/run/groupn/agent.sock`
(Linux) or `/var/run/groupn/agent.sock` (macOS). Callers are SYSTEM, Administrators and
interactive users on Windows, and root and the `groupn` group (`_groupn` on macOS) elsewhere.
It saves the imported profile, the selection, the rules and whether it was left connected in
`agent.json` (`C:\ProgramData\GrouPN`, `/var/lib/groupn`, or
`/Library/Application Support/GrouPN/state`), and connects again at start if it was.

- Windows: `groupn-agent install` (elevated) registers the `GrouPNAgent` service, started at
  boot; `uninstall` stops and removes it. `wireguard.dll` and `wintun.dll` sit beside the
  exe; logs go to `C:\ProgramData\GrouPN\logs\agent.log`.
- Linux: `agent/dist/linux/groupn-agent.service` runs `/usr/bin/groupn-agent run`; logs go to
  the journal.
- macOS: `agent/dist/macos/groupn.agent.plist` runs
  `/Library/Application Support/GrouPN/groupn-agent`, with `wireguard-go` beside it; logs go to
  `/Library/Logs/GrouPN/agent.log`.

Uninstalling keeps `agent.json` and the logs, so a reinstall keeps the device's keys and address.
`groupn-agent purge` (elevated, with the service stopped) deletes them: the Windows folder above,
`/var/lib/groupn`, or the macOS `state` folder and `/Library/Logs/GrouPN`. Each installer's purge
path runs it before the program goes.

`groupn-agent run` runs it in the foreground anywhere (`--debug` for more detail). `groupn`
drives it, on the service's endpoint or another one (`--endpoint`, such as
`--endpoint groupn-fake-agent` for the fake agent on Windows):

```sh
groupn info
groupn status --watch
groupn import laptop.groupn --profile lan --connect
groupn connect full cdn
groupn rules add always example.com
groupn disconnect
```

## Installers

Each OS has one, with its build, install, upgrade, uninstall and purge steps beside it:

- Windows: a WiX MSI, x64 and ARM64 (`packaging/windows/README.md`).
- macOS: an arm64 `.pkg` with `uninstall.sh` (`packaging/macos/README.md`).
- Linux: `groupn` and `groupn-desktop` as `.deb` and `.rpm`, built with nFPM
  (`packaging/linux/README.md`).

None is signed by a publisher, so Windows SmartScreen and macOS Gatekeeper each ask once; the
READMEs give the steps.

## Fake agent

`fake-agent` serves the contract on the transport the real agent uses, a named pipe on Windows
(`\\.\pipe\groupn-fake-agent`) and a Unix socket elsewhere (`groupn-fake-agent.sock` in the temp
folder), and plays scripted states instead of running a tunnel. It touches no WireGuard, sing-box
or config, and its bundles hold no keys. It serves Connect, Disconnect, SetProfile, SetExit,
PreviewBundle and ImportBundle; the other calls answer UNIMPLEMENTED, naming the milestone that
adds them.

```sh
cargo run -p fake-agent -- --scenario ready
```

- `--scenario`: `first-run` (the default: no profile), `ready` (laptop-07 imported, off), `rules`
  (off with 3 always and 2 never rules), `connected`, or `flaky` (drops, reconnects and goes down
  in a loop).
- `--connect-fails`: every connect ends down instead of connected.
- `--endpoint NAME`: another pipe name, or a socket path.

Its console takes `off`, `connecting`, `up`, `reconnecting`, `down`, `busy` and `fail` (the next
call answers that error), `reset`, `rules A N`, `cdn on|off`, `status`, `help` and `quit`. The
bundles in `fake-agent/fixtures/` are a node (`laptop-07.groupn`), a phone (`phone-03.groupn`) and a
file that is not a bundle.

## Windows app

`apps/windows` holds the WinUI 3 app (`App/`, Windows App SDK 2.7, .NET 10), its view models
(`ViewModels/`, a plain net10.0 library) with their MSTest tests (`ViewModels.Tests/`), and the
contract client (`AgentContract/`), all in `GrouPN.slnx`. The app is unpackaged and
self-contained, so `GrouPN.exe` runs from its build folder with nothing registered or installed.
.NET lives in `C:\Dev\dotnet` on ROYAL-PC; the build needs `DOTNET_ROOT` set to it.

```sh
cd apps/windows
dotnet build GrouPN.slnx -warnaserror
dotnet test GrouPN.slnx
App/bin/Debug/net10.0-windows10.0.26100.0/win-x64/GrouPN.exe
```

The app finds the agent on the pipe named by `--agent-pipe NAME`, then `GROUPN_AGENT_PIPE`, then
the fake agent's `groupn-fake-agent` until M3.1 sets the real agent's name. A second launch brings
the running app's window to the front. Unhandled exceptions go to
`%LOCALAPPDATA%\GrouPN\crash.log`.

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

## Transport

`transport` runs TLS on `vendor/rustls`, cfal's REALITY fork of rustls 0.23.46 plus our ClientHello
hook, with aws-lc-rs. Building it needs a C compiler; on Windows aarch64, clang-cl.

The tests against sing-box 1.14.4 are ignored by default. They make their own keys and
certificates, and the REALITY ones reach `www.microsoft.com` for the handshake:

```sh
SING_BOX_BIN=/path/to/sing-box cargo test -p transport -- --ignored
```

`spikes/transport/bench.sh` measures the crate's throughput against a local sing-box
(`BENCH_CLIENTS="singbox groupn"`), through the example `transport/examples/forward.rs`.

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

## SSHSIG spike

`spikes/sshsig` (crate `sshsig-spike`) is the server's half of the admin challenge: a
single-use challenge bound to one action and one caller, and the check of an SSHSIG signature
over its text (namespace `groupn-admin-v1`) by an ssh-ed25519 or sk-ssh-ed25519 admin key. Its
interop tests run `ssh-keygen` on keys they make in a temp dir.

`demo` walks through one challenge by hand. It writes the challenge, prints the
`ssh-keygen -Y sign` command, waits while you run it, verifies, then shows the replay refused.

```sh
cargo run -p sshsig-spike -- demo --admin-key ~/.ssh/id_ed25519.pub
```

## Transport spike

`spikes/transport` measures Rust VLESS + REALITY + Vision clients (shoes, leaf) against
sing-box on a loopback bench: iperf3, then the client, then a local sing-box REALITY server
with throwaway keys. `bench.sh` renders the configs from `configs/` and runs the frame path, the
TUN path (root) and ClientHello captures; `clienthello-dump` (crate) saves and prints a client's
first TLS record with its JA4. Keys, binaries and results stay in `~/Files/groupn-m0.8/`
(`GROUPN_BENCH_DIR`); the findings are in `spikes/transport/NOTES.md`.

```sh
spikes/transport/bench.sh render
spikes/transport/bench.sh frame 6 30
sudo spikes/transport/bench.sh tun 3 20
spikes/transport/bench.sh hello shoes 3
```

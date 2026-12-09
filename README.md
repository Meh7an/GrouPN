<p align="center">
  <img src="apps/linux/app/data/icons/hicolor/scalable/apps/groupn.app.svg" width="96" height="96" alt="">
</p>

<h1 align="center">GrouPN</h1>

<p align="center">
  A private network for a small group of computers and phones, reachable from anywhere, with
  native apps for Windows, macOS and Linux.
</p>

<p align="center">
  <a href="https://github.com/meh7an/GrouPN/actions/workflows/ci.yml"><img src="https://github.com/meh7an/GrouPN/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
</p>

---

GrouPN joins your devices into one private LAN through a single hub server. Each computer runs
a small background agent and a native app; phones join with the sing-box app. From the app you
connect, choose how much traffic uses the VPN, see which peers are online and what services
they offer, and decide which sites should always or never go through the VPN.

## Features

- **Three profiles.** LAN reaches your other devices and leaves the internet direct. Internet
  sends all internet traffic through the hub. Full does both.
- **Two exit routes.** REALITY over TCP 443 by default, and a CDN fallback (VLESS over a
  WebSocket through Cloudflare) when the hub has one set up.
- **Peers and services.** Every device with its presence, address and published subnets, and
  the services each one announces, with ports and a reachability check.
- **My address and my services.** Move this device to another free address, and choose which
  of its services the other peers see.
- **Routing rules.** Two lists, *always via VPN* and *never via VPN*, of domains, addresses and
  ranges. Always rules keep working while GrouPN is off.
- **Admin mode.** Add, revoke and move peers, export their bundles, edit services and change
  server settings. Each change is signed with an SSH key the server knows, and written to an
  audit log.
- **Diagnostics.** Health checks for the tunnel and the agent, and a report to share with
  keys, IDs and the server's address taken out.
- **Native on each OS.** WinUI 3 on Windows, a SwiftUI menu-bar app on macOS, and GTK 4 with
  libadwaita on Linux, each with a tray or menu-bar icon, keyboard access and screen-reader
  labels.
- **A command line.** `groupn` does everything the apps do, for scripts and headless machines.

## How it works

```
 app ──gRPC──> agent ──> WireGuard ──> wgframe ──> VLESS + REALITY (TCP 443) ──> hub
  (per user)   (service)      the agent's own TUN router ──> internet, via the hub or direct
```

The app never touches the network. It talks to the agent, a privileged service written in
Rust, over a local pipe or socket. The agent runs WireGuard for the LAN, carries it to the hub
as one framed TCP stream inside a TLS connection, and routes internet traffic and the routing
rules through its own TUN device. On the hub, a companion service keeps the list of peers,
their keys, addresses and services, and answers the agents over the private network.

[docs/architecture.md](docs/architecture.md) covers the pieces in detail.

## Platforms

| Platform | Versions | Package |
| --- | --- | --- |
| Windows | Windows 11, x64 and ARM64 | MSI |
| macOS | macOS 15 or later, Apple silicon | pkg |
| Linux | Ubuntu 26.04, Debian 13, Fedora 44 and 45; amd64 and arm64; GTK 4.18 and libadwaita 1.7 or later | `.deb`, `.rpm` |
| Android, iOS | The sing-box app, with a profile from your admin | No GrouPN app |

The hub is a Linux server with WireGuard and sing-box.

## Install

Download the installer for your system from the
[Releases](https://github.com/meh7an/GrouPN/releases) page, check it against
`SHA256SUMS`, and install it. The installers are not signed yet, so Windows and macOS each ask
once before the first install. [docs/install.md](docs/install.md) walks through every system,
including upgrades and removal.

## First connection

Your admin makes a bundle file for this device (`name.groupn`). Open GrouPN, choose
**Import bundle**, pick the file, and choose **Import and connect**. The same from a terminal:

```sh
groupn import laptop.groupn --profile lan --connect
groupn status --watch
```

[docs/usage.md](docs/usage.md) explains profiles, exit routes, peers, rules and the full
command line. [docs/admin.md](docs/admin.md) covers admin mode and running the hub, and
[docs/runbook.md](docs/runbook.md) covers backups, upgrades, adding devices, the CDN fallback and
recovery.

## Project status

GrouPN is at version 0.1. Everything listed under Features is built and tested in all three
apps. Not yet:

- Setting up a new hub from scratch. The hub companion takes over a server that already runs
  the WireGuard and sing-box layout GrouPN expects.
- Signed installers, and package repositories for apt and dnf.
- A GrouPN app for phones; phones use the sing-box app.
- More than one hub, and a kill switch that blocks *always* traffic while the VPN is down.

## Building from source

```sh
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The Rust toolchain is pinned in `rust-toolchain.toml`. Each app and installer has its own
toolchain; [docs/building.md](docs/building.md) lists them, along with the fake agent used to
work on the apps without a tunnel.

## Repository layout

| Path | What it holds |
| --- | --- |
| `agent/` | The agent service, `groupn-agent`: supervisor, health checks, local API |
| `cli/` | `groupn`, the command line |
| `transport/` | VLESS, Vision and the REALITY client, and the CDN exit |
| `router/` | The TUN router: FakeIP DNS, traffic sniffing, routing rules |
| `backend/` | WireGuard, routes and DNS for Windows, Linux and macOS |
| `wgframe/` | WireGuard's UDP as one framed TCP stream, as a library and a binary |
| `ipc/` | The agent's named pipe or Unix socket, with caller checks |
| `server/` | `groupn-server`, the hub companion (Axum, Diesel, SQLite) |
| `core/` | Config and key generation for the hub and the devices |
| `shared/` | Types shared by every crate |
| `proto/`, `contract/` | The app-to-agent gRPC contract, and its Rust side |
| `apps/` | The Windows, macOS and Linux apps |
| `packaging/` | The MSI, pkg, deb and rpm builds |
| `fake-agent/` | A scripted stand-in for the agent, for app development and UI tests |
| `vendor/` | rustls with REALITY and ClientHello hooks, and smoltcp with one fix |
| `spikes/` | Early research prototypes, kept for their notes and measurements |

## Security

The agent accepts local calls only from administrators and members of the `groupn` group. The
hub identifies each device by its own WireGuard address, and every admin change needs a fresh
SSH-key signature. [docs/security.md](docs/security.md) describes the model and its limits.
To report a vulnerability, see [SECURITY.md](SECURITY.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. The code under `vendor/` keeps its own licenses, and
[transport/THIRD-PARTY.md](transport/THIRD-PARTY.md) credits the code adapted from other
projects.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.

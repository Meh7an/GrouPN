# apps

The native apps, each an unprivileged client of the local agent:

| Folder | App | Built with |
| --- | --- | --- |
| `windows/` | `App/` (the app), `ViewModels/` and `ViewModels.Tests/`, all in `GrouPN.slnx` | C#, WinUI 3, Windows App SDK, .NET 10 |
| `macos/GrouPN/` | The menu-bar app: `GrouPNCore` (agent client and models) and the `GrouPN` app target | Swift, SwiftUI |
| `linux/` | `core/` (crate `groupn-linux-core`, no GTK) and `app/` (crate `groupn-linux`) | Rust, gtk4-rs, libadwaita |

The agent clients are generated from `proto/groupn/agent/v1/agent.proto`: at build time in
`windows/AgentContract/` for C#, and by `generate.sh` into checked-in code in
`macos/AgentContract/` for Swift. The Linux app uses the Rust
crate `contract`.

[docs/building.md](../docs/building.md) covers building each app and running it against the
fake agent.

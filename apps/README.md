# apps

The native client apps, each an unprivileged UI over the local agent:

- `windows/`: C#, WinUI 3 (milestone M4.2)
- `macos/`: Swift, SwiftUI menu-bar app (milestone M4.3)
- `linux/`: Rust, gtk4-rs and libadwaita (milestone M4.4)

The generated agent clients come first (milestone M1.2):

- `windows/AgentContract/`: a .NET 10 class library (namespace `GrouPN.Agent.V1`);
  `windows/global.json` pins the SDK to 10.0.4xx;
- `macos/AgentContract/`: a Swift package (macOS 15+, types `Groupn_Agent_V1_*`).

The Linux app uses the Rust crate `contract`.

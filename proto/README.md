# proto

`groupn/agent/v1/agent.proto` is the one contract between the native apps and the local agent.
Every language generates its code from it at build time, so no generated code is checked in:

| Language | Where | How |
|----------|-------|-----|
| Rust | `contract/` (crate `contract`) | protox and tonic-prost-build in `build.rs`; client and server; the mapping to `shared` |
| C# | `apps/windows/AgentContract/` | Grpc.Tools compiles this file in place; client only |
| Swift | `apps/macos/AgentContract/` | grpc-swift-protobuf's build plugin; client only |

SwiftPM cannot read files outside a package, so the Swift package keeps a copy at
`Sources/AgentContract/groupn/agent/v1/agent.proto`. After every change here, copy the file there
too; `contract/tests/swift_copy.rs` fails on all three CI runners while the copy is stale.

Changes within `v1` are additive only (the rules are at the top of the file). Raise
`contract::CONTRACT_REVISION` with each one.

# proto

`groupn/agent/v1/agent.proto` is the one contract between the native apps and the local agent.
Rust and C# generate their code from it at build time. Swift's generated code is checked in,
because building protoc from source in every Swift build took most of the Swift CI job:

| Language | Where | How |
|----------|-------|-----|
| Rust | `contract/` (crate `contract`) | protox and tonic-prost-build in `build.rs`; client and server; the mapping to `shared` |
| C# | `apps/windows/AgentContract/` | Grpc.Tools compiles this file in place; client only |
| Swift | `apps/macos/AgentContract/` | `generate.sh` runs grpc-swift-protobuf's command plugin into `Sources/AgentContract/Generated/`; client only |

The Swift package keeps a copy at `Sources/AgentContract/groupn/agent/v1/agent.proto`. After every
change here, copy the file there too, run `sh apps/macos/AgentContract/generate.sh` and commit
its output. `contract/tests/swift_copy.rs` fails on all three CI runners while the copy is stale,
and the Swift generated client CI job fails while the generated code is.

Changes within `v1` are additive only (the rules are at the top of the file). Raise
`contract::CONTRACT_REVISION` with each one.

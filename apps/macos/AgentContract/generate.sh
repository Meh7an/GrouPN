#!/bin/sh
# Regenerates the Swift agent client in Sources/AgentContract/Generated from the package's copy of
# agent.proto. Run it after every change to the proto; CI fails while the checked-in code is stale.
# grpc-swift-protobuf's command plugin builds protoc from source, so nothing is installed.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
sources="$here/Sources/AgentContract"

mkdir -p "$sources/Generated"
swift package --package-path "$here" --allow-writing-to-package-directory \
    generate-grpc-code-from-protos \
    --no-servers --access-level public --file-naming PathToUnderscores \
    --import-path "$sources" --output-path "$sources/Generated" \
    -- "$sources/groupn/agent/v1/agent.proto"

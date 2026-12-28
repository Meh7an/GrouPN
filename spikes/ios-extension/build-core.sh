#!/usr/bin/env bash
# build-core.sh device|sim|bindings|framework : libios_core_trial.a for the iPhone or the simulator, the Swift bindings,
# and CoreTrial.xcframework from what was built. Everything lands in generated/, which is not in git.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
out="$here/generated"
jobs="${JOBS:-4}"
export IPHONEOS_DEPLOYMENT_TARGET=26.0
# The bindings are read from the library's symbols, so they have to stay in.
export CARGO_PROFILE_RELEASE_STRIP=debuginfo

library() {
    cargo build -j "$jobs" --release -p ios-core-trial --lib --target "$1"
    mkdir -p "$out/$1"
    cp "$repo/target/$1/release/libios_core_trial.a" "$out/$1/"
}

cd "$repo"
case "${1:-}" in
device) library aarch64-apple-ios ;;
sim) library aarch64-apple-ios-sim ;;
bindings)
    cargo run -j "$jobs" -q -p ios-core-trial --bin uniffi-bindgen-ios-trial -- generate \
        --library "$out/aarch64-apple-ios/libios_core_trial.a" \
        --language swift --no-format --out-dir "$out/swift"
    mkdir -p "$out/headers" "$out/bindings"
    cp "$out/swift/ios_core_trial.swift" "$out/bindings/"
    cp "$out/swift/ios_core_trialFFI.h" "$out/headers/"
    cp "$out/swift/ios_core_trialFFI.modulemap" "$out/headers/module.modulemap"
    ;;
framework)
    [ -d "$out/CoreTrial.xcframework" ] && mv "$out/CoreTrial.xcframework" "$(mktemp -d)/"
    xcodebuild -create-xcframework \
        -library "$out/aarch64-apple-ios/libios_core_trial.a" -headers "$out/headers" \
        -library "$out/aarch64-apple-ios-sim/libios_core_trial.a" -headers "$out/headers" \
        -output "$out/CoreTrial.xcframework"
    ;;
*)
    echo "usage: build-core.sh device|sim|bindings|framework" >&2
    exit 64
    ;;
esac

#!/usr/bin/env bash
# check.sh app | phone | build | run DEVICE ARGUMENTS... : `app` builds the project for the simulator and `phone` for the
# iPhone, both unsigned. `build` makes the simulator program of check/, which has no tunnel, and `run` spawns it.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
out="$here/generated"

project() {
    xcodebuild -project "$here/trial/trial.xcodeproj" -scheme trial -configuration Release \
        -derivedDataPath "$here/build" -jobs 4 "$@" build
}

case "${1:-}" in
app)
    # Signed for the simulator only, on this Mac, so that the app group's folder is there.
    project -destination 'generic/platform=iOS Simulator' ARCHS=arm64 CODE_SIGN_IDENTITY=-
    ;;
phone) project -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO ;;
build)
    xcrun --sdk iphonesimulator swiftc -sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)" \
        -target arm64-apple-ios26.0-simulator -swift-version 5 -I "$out/headers" -O -module-name check \
        "$out/bindings/ios_core_trial.swift" "$here/trial/shared/Shared.swift" "$here/check/main.swift" \
        -L "$out/aarch64-apple-ios-sim" -lios_core_trial -lresolv \
        -framework Security -framework SystemConfiguration -framework CoreFoundation \
        -o "$out/check"
    ls -la "$out/check"
    ;;
run)
    device="$2"
    shift 2
    xcrun simctl spawn "$device" "$out/check" "$@"
    ;;
*) exit 64 ;;
esac

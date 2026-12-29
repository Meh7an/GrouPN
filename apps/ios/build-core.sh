#!/usr/bin/env bash
# build-core.sh sim|device... : the core for the iOS app, from apps/mobile-core. Builds the library for the simulator, the
# iPhone or both, and puts it with its Swift bindings into GrouPNKit: Core/ and Sources/MobileCore/, which are not in git.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
kit="$here/GrouPNKit"
out="$kit/Core"
jobs="${JOBS:-4}"
export IPHONEOS_DEPLOYMENT_TARGET=26.0
# The bindings are read from the library's symbols, so they have to stay in.
export CARGO_PROFILE_RELEASE_STRIP=debuginfo

[ $# -gt 0 ] || { echo "usage: build-core.sh sim|device..." >&2; exit 64; }

cd "$repo"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"
libraries=()
for platform in "$@"; do
    case "$platform" in
        sim) target=aarch64-apple-ios-sim ;;
        device) target=aarch64-apple-ios ;;
        *) echo "build-core.sh: sim or device, not $platform" >&2; exit 64 ;;
    esac
    cargo rustc -j "$jobs" --release --locked --target "$target" \
        -p mobile-core --no-default-features --features sealed --lib --crate-type staticlib
    libraries+=("$target_dir/$target/release/libmobile_core.a")
done

fresh="$(mktemp -d)"
cargo run -j "$jobs" -q --locked -p mobile-core --bin uniffi-bindgen -- generate \
    --library "${libraries[0]}" --language swift --no-format --out-dir "$fresh/swift"
mkdir -p "$fresh/headers"
cp "$fresh/swift/mobile_coreFFI.h" "$fresh/headers/"
cp "$fresh/swift/mobile_coreFFI.modulemap" "$fresh/headers/module.modulemap"

arguments=()
for library in "${libraries[@]}"; do
    arguments+=(-library "$library" -headers "$fresh/headers")
done
xcodebuild -create-xcframework "${arguments[@]}" -output "$fresh/MobileCoreFFI.xcframework" >/dev/null

# The framework is replaced whole; the one before it goes to the temporary folder.
mkdir -p "$out"
[ ! -d "$out/MobileCoreFFI.xcframework" ] || mv "$out/MobileCoreFFI.xcframework" "$fresh/before"
mv "$fresh/MobileCoreFFI.xcframework" "$out/"
mkdir -p "$kit/Sources/MobileCore"
cp "$fresh/swift/mobile_core.swift" "$kit/Sources/MobileCore/"
echo "built: $*"

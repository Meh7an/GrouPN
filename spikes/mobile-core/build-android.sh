#!/usr/bin/env bash
# Builds libmobile_core_spike.so for the app's ABIs, generates the Kotlin bindings next to the app's
# sources, then assembles the debug APK. Run from anywhere on royalmac.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
app="$here/android"
abis="${ABIS:-arm64-v8a}"

export ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}"
export JAVA_HOME="${JAVA_HOME:-/Applications/Android Studio.app/Contents/jbr/Contents/Home}"
# The workspace strips release builds; bindgen needs the UniFFI metadata symbols kept.
export CARGO_PROFILE_RELEASE_STRIP=debuginfo

targets=()
for abi in $abis; do
    targets+=(-t "$abi")
done

cd "$repo"
cargo ndk "${targets[@]}" -P 29 -o "$app/app/src/main/jniLibs" build --release -p mobile-core-spike --lib
first_abi="${abis%% *}"
cargo run -q -p mobile-core-spike --bin uniffi-bindgen-spike -- generate \
    --library "$app/app/src/main/jniLibs/$first_abi/libmobile_core_spike.so" \
    --language kotlin --no-format --out-dir "$app/app/src/main/java"

cd "$app"
./gradlew --quiet assembleDebug
ls -l "$app/app/build/outputs/apk/debug/"

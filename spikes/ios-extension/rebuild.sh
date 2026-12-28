#!/usr/bin/env bash
# rebuild.sh [core] : the signed app for the iPhone from the sources as they are, with the profiles already on this Mac and
# no access to the Apple account; with `core` the Rust library and its bindings first.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
app="$here/build/Build/Products/Release-iphoneos/trial.app"
mkdir -p "$here/build"
if [ "${1:-}" = core ]; then
    bash "$here/build-core.sh" device
    bash "$here/build-core.sh" bindings
fi
code=0
xcodebuild -project "$here/trial/trial.xcodeproj" -scheme trial -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath "$here/build" -jobs "${JOBS:-4}" \
    -xcconfig "$here/Local.xcconfig" build >"$here/build/rebuild.log" 2>&1 || code=$?
grep -E 'error:|\*\* BUILD' "$here/build/rebuild.log" | sort -u | sed -E 's/\([A-Z0-9]{10}\)/(hidden)/g'
[ "$code" = 0 ] && codesign --verify --deep --strict "$app" && echo "signed $(date -r "$app/trial" '+%H:%M:%S')"
exit "$code"

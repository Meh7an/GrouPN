#!/usr/bin/env bash
# sign.sh : builds the trial for the iPhone, signed. For Mehran only: -allowProvisioningUpdates lets Xcode make the
# three development profiles in his Apple account, and the App IDs too if they aren't registered yet. Needs his account
# in Xcode's settings and the team id in Local.xcconfig, which is not in git.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
log="$here/build/sign.log"
mkdir -p "$here/build"
code=0
xcodebuild -project "$here/trial/trial.xcodeproj" -scheme trial -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath "$here/build" -jobs 4 \
    -xcconfig "$here/Local.xcconfig" -allowProvisioningUpdates build >"$log" 2>&1 || code=$?
grep -E 'error:|\*\* BUILD' "$log" | sort -u
app="$here/build/Build/Products/Release-iphoneos/trial.app"
[ "$code" = 0 ] && codesign --verify --deep --strict "$app" && echo "Signed: ready for the iPhone."
exit "$code"

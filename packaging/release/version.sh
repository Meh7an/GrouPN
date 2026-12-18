#!/bin/sh
# Prints the release version as `version=X.Y.Z` and `test=true|false`, for GITHUB_OUTPUT, once
# every place that carries the version agrees. A tag must name that version: vX.Y.Z for a
# release, vX.Y.Z-test.N for a dry run.
# Usage: packaging/release/version.sh [TAG]
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)

fail() {
    echo "version.sh: $*" >&2
    exit 1
}

cargo_version() {
    awk -F'"' '/^version *=/ { print $2; exit }' "$root/$1/Cargo.toml"
}

version=$(cargo_version agent)
case "$version" in
    "" | *[!0-9.]* | .* | *. | *..*) fail "agent/Cargo.toml has no X.Y.Z version: '$version'" ;;
esac
# The MSI's ProductVersion takes three numeric fields and nothing else.
[ "$(echo "$version" | awk -F. '{ print NF }')" = 3 ] || fail "$version is not X.Y.Z"

check() {
    [ "$2" = "$version" ] || fail "$1 says '$2', agent/Cargo.toml says $version"
}

for crate in cli server wgframe hub apps/linux/app; do
    check "$crate/Cargo.toml" "$(cargo_version "$crate")"
done
check apps/macos/GrouPN/bundle/Info.plist "$(awk '
    /<key>CFBundleShortVersionString<\/key>/ {
        getline
        gsub(/.*<string>|<\/string>.*/, "")
        print
        exit
    }' "$root/apps/macos/GrouPN/bundle/Info.plist")"
check apps/windows/ViewModels/ProductInfo.cs "$(awk -F'"' \
    '/const string Version =/ { print $2; exit }' "$root/apps/windows/ViewModels/ProductInfo.cs")"
check apps/android/app/build.gradle.kts "$(awk -F'"' \
    '/^val appVersion =/ { print $2; exit }' "$root/apps/android/app/build.gradle.kts")"

tag=${1:-}
test=false
case "$tag" in
    "" | "v$version") ;;
    "v$version-test."*)
        case "${tag#"v$version-test."}" in
            "" | *[!0-9]*) fail "tag $tag: the test number must be digits" ;;
        esac
        test=true
        ;;
    *) fail "tag $tag does not name version $version (v$version or v$version-test.N)" ;;
esac

echo "version=$version"
echo "test=$test"

#!/bin/sh
# Builds GrouPN-<version>.pkg for arm64 Macs in target/groupn-pkg/: the agent, wireguard-go, the
# CLI and the menu-bar app, every binary ad-hoc signed. The pkg itself stays unsigned: pkgs take
# only a Developer ID Installer signature, never an ad-hoc one.
# WIREGUARD_GO overrides the path of the M2.5 wireguard-go build; its sha256 must still be pinned.
# WIREGUARD_GO_LICENSE overrides the path of its LICENSE (default: beside the binary, as in its
# source tree).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out="$repo/target/groupn-pkg"
root="$out/root"
support="$root/Library/Application Support/GrouPN"
wireguard_go=${WIREGUARD_GO:-"$HOME/Files/groupn-m2.5/src/wireguard-go/wireguard-go"}
wireguard_go_license=${WIREGUARD_GO_LICENSE:-"$(dirname "$wireguard_go")/LICENSE"}
swift_package="$repo/apps/macos/GrouPN"
# Both builds are b3bc704e with Go 1.27.4 and -trimpath, signed groupn.wireguard-go. wireguard-go
# links with cgo, so Xcode's linker is part of the bytes: M2.5's on royalmac (Xcode 27.2), and the
# release workflow's on macos-26 (Xcode 26.6).
wireguard_go_sha256s="001974296cbba65c21cccf80529da6ae383440b3eb14a1333446cbe6c9e8661d
4a99e4059a3613580821f4b5096044632ad0510ae40c00db33f959aef586960e"

fail() {
    echo "build-pkg: $*" >&2
    exit 1
}

version=$(awk -F'"' '/^version *=/ { print $2; exit }' "$repo/agent/Cargo.toml")
[ -n "$version" ] || fail "no version in agent/Cargo.toml"
app_version=$(plutil -extract CFBundleShortVersionString raw \
    "$repo/apps/macos/GrouPN/bundle/Info.plist")
[ "$app_version" = "$version" ] || fail "the app is $app_version, the agent is $version"

[ "$(uname -m)" = arm64 ] || fail "builds on an arm64 Mac only"
[ -f "$wireguard_go" ] || fail "no wireguard-go at $wireguard_go"
actual=$(shasum -a 256 "$wireguard_go" | awk '{ print $1 }')
echo "$wireguard_go_sha256s" | grep -qx "$actual" ||
    fail "wireguard-go sha256 is $actual, not a pinned one"
[ -f "$wireguard_go_license" ] || fail "no wireguard-go license at $wireguard_go_license"

(cd "$repo" && "${CARGO:-cargo}" build --release --locked \
    -p agent -p groupn --bin groupn-agent --bin groupn)
sh "$repo/apps/macos/GrouPN/make-app.sh"

rm -rf "$out"
mkdir -p "$support" "$root/Library/LaunchDaemons" "$root/Library/LaunchAgents" \
    "$root/Applications" "$out/scripts" "$out/resources"

install -m 0755 "$repo/target/release/groupn-agent" "$support/groupn-agent"
codesign --force --sign - --identifier groupn.agent "$support/groupn-agent"
install -m 0755 "$repo/target/release/groupn" "$support/groupn"
codesign --force --sign - --identifier groupn.cli "$support/groupn"
# The M2.5 build is already ad-hoc signed; signing it again would change the pinned bytes.
install -m 0755 "$wireguard_go" "$support/wireguard-go"
install -m 0755 "$here/uninstall.sh" "$support/uninstall.sh"
install -m 0644 "$repo/LICENSE-MIT" "$repo/LICENSE-APACHE" "$support/"

# The shared notices, then what only the pkg carries: wireguard-go, the app's Swift packages
# (every pin in Package.resolved, as make-app.sh checked them out) and Apple's Swift runtime.
notices="$support/THIRD-PARTY-NOTICES.txt"
sh "$repo/packaging/notices/notices.sh" common "$notices"
{
    printf '\n================================================================================\n'
    printf 'wireguard-go (https://git.zx2c4.com/wireguard-go), in %s\n\n' \
        '/Library/Application Support/GrouPN/wireguard-go'
    cat "$wireguard_go_license"
    awk -F'"' '/"location"/ { location = $4 } /"version"/ { print location, $4 }' \
        "$swift_package/Package.resolved" | while read -r location pin; do
        name=$(basename "$location" .git)
        checkout="$swift_package/.build/checkouts/$name"
        [ -d "$checkout" ] || fail "no checkout of $name in $swift_package/.build/checkouts"
        printf '\n================================================================================\n'
        printf 'Swift package %s %s (%s), in GrouPN.app\n' "$name" "$pin" "$location"
        for file in $(find "$checkout" -maxdepth 1 -type f \
            \( -iname 'LICENSE*' -o -iname 'NOTICE*' \) | sort) \
            $(find "$checkout/Sources" -type f -iname 'LICENSE*' 2>/dev/null | sort); do
            printf '\n--- %s\n\n' "${file#"$checkout"/}"
            cat "$file"
        done
    done
    printf '\n================================================================================\n'
    printf 'libswiftCompatibilitySpan.dylib in GrouPN.app is part of the Swift runtime, under the\n'
    printf 'Apache License 2.0 with the Runtime Library Exception (https://swift.org/LICENSE.txt).\n'
} >>"$notices"
chmod 0644 "$notices"
install -m 0644 "$repo/agent/dist/macos/groupn.agent.plist" "$root/Library/LaunchDaemons/"
install -m 0644 "$here/groupn.app.plist" "$root/Library/LaunchAgents/"
ditto --noextattr --noqtn "$repo/target/groupn-app/GrouPN.app" "$root/Applications/GrouPN.app"

for binary in "$support/groupn-agent" "$support/groupn" "$support/wireguard-go" \
    "$root/Applications/GrouPN.app/Contents/MacOS/GrouPN"; do
    [ "$(lipo -archs "$binary")" = arm64 ] || fail "$binary is not arm64 only"
    codesign --verify --strict "$binary" || fail "$binary has no valid signature"
done

install -m 0755 "$here/scripts/preinstall" "$here/scripts/postinstall" "$out/scripts/"
install -m 0644 "$here/resources/welcome.html" "$out/resources/"
sips -s format png -Z 256 "$repo/apps/macos/GrouPN/bundle/AppIcon.icns" \
    --out "$out/resources/background.png" >/dev/null

# pkgbuild marks app bundles relocatable by default, so Installer would update a copy of the
# app found elsewhere (a build folder) instead of installing into /Applications.
pkgbuild --analyze --root "$root" "$out/components.plist"
plutil -replace 0.BundleIsRelocatable -bool false "$out/components.plist"

pkgbuild \
    --root "$root" \
    --component-plist "$out/components.plist" \
    --scripts "$out/scripts" \
    --identifier groupn.pkg \
    --version "$version" \
    --install-location / \
    --ownership recommended \
    "$out/groupn-component.pkg"

productbuild \
    --distribution "$here/Distribution.xml" \
    --resources "$out/resources" \
    --package-path "$out" \
    "$out/GrouPN-$version.pkg"
echo "built $out/GrouPN-$version.pkg"

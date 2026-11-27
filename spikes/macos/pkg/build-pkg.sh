#!/bin/sh
# Builds GrouPNSpike.pkg: the ad-hoc signed daemon, its launchd plist and the menu-bar app.
# The pkg itself stays unsigned: pkgs take only a Developer ID Installer signature, never an
# ad-hoc one. Run on a Mac from anywhere; the result lands in target/groupn-spike-pkg/.
# CARGO overrides the cargo command, for a Mac that builds from vendored crates.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out="$repo/target/groupn-spike-pkg"
root="$out/root"
support="$root/Library/Application Support/GrouPNSpike"
app_name="GrouPN Spike.app"

(cd "$repo" && "${CARGO:-cargo}" build --release --locked -p ipc-spike)
sh "$here/../make-app.sh"

rm -rf "$out"
mkdir -p "$support" "$root/Library/LaunchDaemons" "$root/Applications" "$out/scripts"

install -m 0755 "$repo/target/release/ipc-spike" "$support/ipc-spike"
codesign --force --sign - --identifier groupn.spike.daemon "$support/ipc-spike"
install -m 0644 "$here/groupn.spike.daemon.plist" "$root/Library/LaunchDaemons/"
ditto --noextattr --noqtn "$repo/target/groupn-spike-app/$app_name" "$root/Applications/$app_name"
install -m 0755 "$here/scripts/preinstall" "$here/scripts/postinstall" "$out/scripts/"

# pkgbuild marks app bundles relocatable by default, so Installer would update a copy of the
# app found elsewhere (a build folder) instead of installing into /Applications.
pkgbuild --analyze --root "$root" "$out/components.plist"
plutil -replace 0.BundleIsRelocatable -bool false "$out/components.plist"

pkgbuild \
    --root "$root" \
    --component-plist "$out/components.plist" \
    --scripts "$out/scripts" \
    --identifier groupn.spike \
    --version 0.1.0 \
    --install-location / \
    --ownership recommended \
    "$out/GrouPNSpike.pkg"
echo "built $out/GrouPNSpike.pkg"

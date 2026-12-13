#!/bin/sh
# Builds the groupn-server .deb and .rpm for this machine's architecture.
# Usage: packaging/linux/build-server.sh [--no-build] [--bin-dir DIR] [--out DIR]
#   --no-build     package the binaries already built (default: build them first)
#   --bin-dir DIR  take groupn-server and groupn-hub from DIR instead of
#                  $CARGO_TARGET_DIR/<musl target>/release (default target/); implies --no-build
#   --out DIR      where the packages go (default target/packages)
# The build needs the musl C tools (musl-tools on Ubuntu) and the musl target of rustup, and
# CC_<target with underscores>=musl-gcc in the environment, as the release workflow sets it.
# NFPM names the nfpm binary when it is not on PATH. GROUPN_ARCH overrides the architecture
# (Go names, as nFPM takes them: arm64, amd64).
set -eu

usage="usage: build-server.sh [--no-build] [--bin-dir DIR] [--out DIR]"
root=$(cd "$(dirname "$0")/../.." && pwd)
build=yes
bin=
out=$root/target/packages

while [ $# -gt 0 ]; do
    case "$1" in
        --no-build) build=no ;;
        --bin-dir)
            bin=$(cd "${2:?$usage}" && pwd) || exit 1
            build=no
            shift
            ;;
        --out)
            out=${2:?$usage}
            shift
            ;;
        *)
            echo "$usage" >&2
            exit 2
            ;;
    esac
    shift
done

cd "$root"
nfpm=${NFPM:-nfpm}
command -v "$nfpm" >/dev/null || { echo "nfpm not found; set NFPM" >&2; exit 1; }
command -v file >/dev/null || { echo "file not found" >&2; exit 1; }

version=$(awk -F'"' '/^version *=/ { print $2; exit }' server/Cargo.toml)
[ -n "$version" ] || { echo "no version in server/Cargo.toml" >&2; exit 1; }
hub_version=$(awk -F'"' '/^version *=/ { print $2; exit }' hub/Cargo.toml)
[ "$hub_version" = "$version" ] ||
    { echo "hub/Cargo.toml says '$hub_version', server/Cargo.toml says $version" >&2; exit 1; }

case "${GROUPN_ARCH:-$(uname -m)}" in
    aarch64 | arm64)
        arch=arm64
        rpm_arch=aarch64
        target=aarch64-unknown-linux-musl
        ;;
    x86_64 | amd64)
        arch=amd64
        rpm_arch=x86_64
        target=x86_64-unknown-linux-musl
        ;;
    *)
        echo "unsupported architecture: ${GROUPN_ARCH:-$(uname -m)}" >&2
        exit 1
        ;;
esac

# The packaged unit is the shipped one with the installed path in ExecStart; nothing else may
# differ, so a change to one is made to the other.
unit=packaging/linux/server/groupn-server.service
dist_unit=server/dist/groupn-server.service
without_exec() {
    grep -v '^ExecStart=' "$1" || true
}
[ "$(without_exec "$unit")" = "$(without_exec "$dist_unit")" ] ||
    { echo "$unit differs from $dist_unit beyond its ExecStart line" >&2; exit 1; }
[ "$(grep '^ExecStart=' "$unit")" = "ExecStart=/usr/bin/groupn-server serve" ] ||
    { echo "$unit: ExecStart is not /usr/bin/groupn-server serve" >&2; exit 1; }

if [ "$build" = yes ]; then
    cargo build --release --locked --target "$target" \
        -p server --bin groupn-server -p hub --bin groupn-hub
fi
[ -n "$bin" ] || bin=${CARGO_TARGET_DIR:-$root/target}/$target/release
for binary in groupn-server groupn-hub; do
    [ -x "$bin/$binary" ] || { echo "missing $bin/$binary" >&2; exit 1; }
    file "$bin/$binary" | grep -qE 'static(-pie|ally) linked' ||
        { file "$bin/$binary" >&2; echo "$binary is not a static binary" >&2; exit 1; }
done

stage=$root/target/nfpm-stage-server
mkdir -p "$stage" "$out"
for binary in groupn-server groupn-hub; do
    cp "$bin/$binary" "$stage/$binary"
done
sh packaging/notices/notices.sh common "$stage/THIRD-PARTY-NOTICES.txt"
export GROUPN_ARCH=$arch GROUPN_VERSION=$version
for format in deb rpm; do
    "$nfpm" package --config packaging/linux/server/groupn-server.yaml --packager "$format" \
        --target "$out"
done

deb=groupn-server_${version}-1_$arch.deb
rpm=groupn-server-${version}-1.$rpm_arch.rpm
for package in "$deb" "$rpm"; do
    [ -f "$out/$package" ] || { echo "nfpm did not write $out/$package" >&2; exit 1; }
done

echo "version $version, arch $arch, target $target"
cd "$out"
sha256sum "$deb" "$rpm"

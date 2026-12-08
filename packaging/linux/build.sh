#!/bin/sh
# Builds the groupn and groupn-desktop .deb and .rpm for this machine's architecture.
# Usage: packaging/linux/build.sh [--no-build] [--out DIR]
#   --no-build  package the binaries already in $CARGO_TARGET_DIR/release (default target/)
#   --out DIR   where the packages go (default target/packages)
# NFPM names the nfpm binary when it is not on PATH. GROUPN_ARCH overrides the architecture
# (Go names, as nFPM takes them: arm64, amd64).
set -eu

usage="usage: build.sh [--no-build] [--out DIR]"
root=$(cd "$(dirname "$0")/../.." && pwd)
build=yes
out=$root/target/packages

while [ $# -gt 0 ]; do
    case "$1" in
        --no-build) build=no ;;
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
command -v objdump >/dev/null || { echo "objdump not found (binutils)" >&2; exit 1; }

version=$(awk -F'"' '/^version *=/ { print $2; exit }' agent/Cargo.toml)
[ -n "$version" ] || { echo "no version in agent/Cargo.toml" >&2; exit 1; }

case "${GROUPN_ARCH:-$(uname -m)}" in
    aarch64 | arm64) arch=arm64 ;;
    x86_64 | amd64) arch=amd64 ;;
    *)
        echo "unsupported architecture: ${GROUPN_ARCH:-$(uname -m)}" >&2
        exit 1
        ;;
esac

if [ "$build" = yes ]; then
    cargo build --release --locked -p agent -p groupn -p groupn-linux
fi
bin=${CARGO_TARGET_DIR:-$root/target}/release
for binary in groupn-agent groupn groupn-linux; do
    [ -x "$bin/$binary" ] || { echo "missing $bin/$binary" >&2; exit 1; }
done

# The newest glibc symbol version any binary links against is the packages' glibc floor.
glibc=$(for binary in groupn-agent groupn groupn-linux; do
    objdump -T "$bin/$binary"
done | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/^GLIBC_//' | sort -uV | tail -n 1)
[ -n "$glibc" ] || { echo "no glibc symbol versions found" >&2; exit 1; }

stage=$root/target/nfpm-stage
mkdir -p "$stage" "$out"
for binary in groupn-agent groupn groupn-linux; do
    cp "$bin/$binary" "$stage/$binary"
done
sh packaging/notices/notices.sh common "$stage/THIRD-PARTY-NOTICES.txt"
export GROUPN_ARCH=$arch GROUPN_VERSION=$version GROUPN_GLIBC=$glibc
for package in groupn groupn-desktop; do
    for format in deb rpm; do
        "$nfpm" package --config "packaging/linux/$package.yaml" --packager "$format" \
            --target "$out"
    done
done

echo "version $version, arch $arch, glibc >= $glibc"
cd "$out"
sha256sum ./*"$version"*

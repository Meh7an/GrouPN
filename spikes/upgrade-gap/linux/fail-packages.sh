#!/usr/bin/env bash
# M0.1 never-published failure packages, built in the Ubuntu VM from the released 0.1.1 debs
# (whose binaries the rpms share) with the project's own nFPM configs:
#   0.1.2: postinst / %post exits 1 before it restarts the agent
#   0.1.3: postinst as released, but groupn-agent replaced by a program that exits 1
# Run from groupn-m0.1/ in the Ubuntu VM: fail-packages.sh <src-tree> <nfpm>
set -euo pipefail

SRC=${1:?the synced source tree}
NFPM=${2:?nfpm}
HERE=$(cd "$(dirname "$0")" && pwd)
WORK="$HERE/fail-build"

rm -rf "$WORK"
mkdir -p "$WORK/out"

stage_tree() {
    local tree=$1
    mkdir -p "$tree/target/nfpm-stage" "$tree/agent/dist/linux" "$tree/packaging/linux" \
        "$tree/apps/linux/app"
    dpkg-deb -x "$HERE/groupn_0.1.1-1_arm64.deb" "$tree/x"
    dpkg-deb -x "$HERE/groupn-desktop_0.1.1-1_arm64.deb" "$tree/x"
    cp "$tree/x/usr/bin/groupn-agent" "$tree/x/usr/bin/groupn" "$tree/x/usr/bin/groupn-linux" \
        "$tree/target/nfpm-stage/"
    cp "$tree/x/usr/share/doc/groupn/THIRD-PARTY-NOTICES.txt" "$tree/target/nfpm-stage/"
    cp "$SRC/agent/dist/linux/groupn-agent.service" "$tree/agent/dist/linux/"
    cp -R "$SRC/packaging/linux/." "$tree/packaging/linux/"
    cp -R "$SRC/apps/linux/app/data" "$tree/apps/linux/app/"
    cp "$SRC/LICENSE-MIT" "$SRC/LICENSE-APACHE" "$tree/"
}

package() {
    local tree=$1 version=$2 kind
    for kind in deb rpm; do
        (cd "$tree" && GROUPN_ARCH=arm64 GROUPN_VERSION=$version GROUPN_GLIBC=2.39 \
            "$NFPM" pkg --packager "$kind" -f packaging/linux/groupn.yaml -t "$WORK/out/" >/dev/null &&
            GROUPN_ARCH=arm64 GROUPN_VERSION=$version GROUPN_GLIBC=2.39 \
                "$NFPM" pkg --packager "$kind" -f packaging/linux/groupn-desktop.yaml \
                -t "$WORK/out/" >/dev/null)
    done
}

stage_tree "$WORK/postinst"
awk 'NR == 4 { print "echo \"GrouPN M0.1: forced postinst failure\" >&2"; print "exit 1" } { print }' \
    "$WORK/postinst/packaging/linux/groupn/postinstall.sh" >"$WORK/postinstall.sh"
mv "$WORK/postinstall.sh" "$WORK/postinst/packaging/linux/groupn/postinstall.sh"
package "$WORK/postinst" 0.1.2

stage_tree "$WORK/agent"
printf '#!/bin/sh\necho "GrouPN M0.1: this agent fails at start" >&2\nexit 1\n' \
    >"$WORK/agent/target/nfpm-stage/groupn-agent"
chmod 755 "$WORK/agent/target/nfpm-stage/groupn-agent"
package "$WORK/agent" 0.1.3

ls -la "$WORK/out"

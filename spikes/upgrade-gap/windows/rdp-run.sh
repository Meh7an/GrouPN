#!/usr/bin/env bash
# M0.1 RDP check, on royalmac, with Mehran's Windows App session open through the hub
# (royalmac:13389 -> hub 3389 -> overlay -> 10.66.0.201:3389). Each case forces one gap, waits
# for the client, and compares the device's TCP connection on 3389 before and after:
# the same one = the session survived; a new one = the client reconnected by itself; none =
# dropped. Windows' own session events (24 disconnected, 25 reconnected) are read at the end.
#   rdp-run.sh <case>...   cases: cut-2 cut-5 cut-10 stop-2 stop-5 stop-10 msi-late msi-early
set -euo pipefail

HUB=mehran@${HUB_IP:-10.211.55.6}
VM="Windows 11"
ROOT='C:\Users\mehran\groupn-m0.1'
OUT="$HOME/Files/groupn-m0.1/results"
SSH=(ssh -o ControlPath="${SSH_CONTROL_PATH:-none}")
SETTLE=${SETTLE:-45}
mkdir -p "$OUT"
LOG="$OUT/rdp-$(date -u +%H%M%S).txt"

stamp() {
    echo "$(date -u +%FT%T.000Z) $*" | tee -a "$LOG"
}

as_system() {
    prlctl exec "$VM" powershell -NoProfile -ExecutionPolicy Bypass -File "$ROOT\\m01.ps1" "$@"
}

# The hub only forwards (DNAT), so the session is a socket on the device, not on the hub.
# PowerShell exits 1 when no connection matches; that is "none", not a failure.
session() {
    { prlctl exec "$VM" powershell -NoProfile -Command \
        "Get-NetTCPConnection -LocalPort 3389 -State Established -ErrorAction SilentlyContinue | ForEach-Object { '{0}:{1}' -f \$_.RemoteAddress, \$_.RemotePort }" ||
        true; } | tr -d '\r' | sort | tr '\n' ' '
}

msi_case() {
    local variant=$1
    as_system msi "$ROOT\\v012-$variant.msi" "$ROOT\\logs\\rdp-$variant.log" | tee -a "$LOG"
}

restore() {
    as_system uninstall "$ROOT\\v012-$1.msi" "$ROOT\\logs\\rdp-back-$1-x.log" >>"$LOG"
    as_system msi "$ROOT\\GrouPN-0.1.1-arm64.msi" "$ROOT\\logs\\rdp-back-$1-i.log" >>"$LOG"
}

started=$(date -u +%FT%TZ)
for case in "$@"; do
    before=$(session)
    stamp "== $case: session before [${before% }]"
    case "$case" in
    cut-*) "${SSH[@]}" "$HUB" "cd groupn-m0.1/hub && sudo ./hub.sh cut ${case#cut-}" | tee -a "$LOG" ;;
    stop-*) as_system stop-start "${case#stop-}" | tee -a "$LOG" ;;
    msi-*) msi_case "${case#msi-}" ;;
    *) stamp "unknown case $case" && continue ;;
    esac
    sleep "$SETTLE"
    after=$(session)
    if [ -z "${after// /}" ]; then
        verdict=dropped
    elif [ "$after" = "$before" ]; then
        verdict=survived
    else
        verdict="reconnected by itself"
    fi
    stamp "$case: session after [${after% }] -> $verdict"
    case "$case" in
    msi-*)
        restore "${case#msi-}"
        sleep "$SETTLE"
        stamp "restored 0.1.1: session [$(session)]"
        ;;
    esac
done
as_system rdp-events "$started" | tee -a "$LOG"
echo "log: $LOG"

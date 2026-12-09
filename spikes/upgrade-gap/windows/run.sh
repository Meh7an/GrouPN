#!/usr/bin/env bash
# One timed run against the "Windows 11" VM, observed from the lab hub, on royalmac.
#   run.sh <name> <secs> <m01.ps1 action> [args...]
# The hub probes 10.66.0.201 for <secs> seconds; the action starts 10 s in. Results go to
# ~/Files/groupn-m0.1/results/<name>.{device,events,probe,ping}.
set -euo pipefail

NAME=${1:?run name}
SECS=${2:?seconds}
shift 2
HUB=mehran@${HUB_IP:-10.211.55.6}
VM="Windows 11"
ROOT='C:\Users\mehran\groupn-m0.1'
OUT="$HOME/Files/groupn-m0.1/results"
SSH=(ssh -o ControlPath="${SSH_CONTROL_PATH:-none}")
mkdir -p "$OUT"

as_system() {
    prlctl exec "$VM" powershell -NoProfile -ExecutionPolicy Bypass -File "$ROOT\\m01.ps1" "$@"
}

started=$(date -u +%FT%TZ)
"${SSH[@]}" "$HUB" "cd groupn-m0.1/hub && sudo ./hub.sh observe 10.66.0.201 $SECS $NAME"
sleep 10
as_system "$@" | tee "$OUT/$NAME.device"
elapsed=$(($(date +%s) - $(date -j -u -f %FT%TZ "$started" +%s)))
remaining=$((SECS + 2 - elapsed))
if [ "$remaining" -gt 0 ]; then
    sleep "$remaining"
fi
as_system events "$started" | sort >"$OUT/$NAME.events"
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.probe" >"$OUT/$NAME.probe"
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.ping" >"$OUT/$NAME.ping"
grep -E 'gap|stall|dropped|session after|summary|unanswered' "$OUT/$NAME.probe" || true

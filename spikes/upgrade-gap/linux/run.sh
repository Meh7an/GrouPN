#!/usr/bin/env bash
# One timed run against a Linux test device, observed from the lab hub, on royalmac.
#   run.sh <name> <secs> <device-ip> <overlay-address> <m01.sh action> [args...]
# The hub probes the device's overlay address for <secs> seconds; the action starts 10 s in.
# Results go to ~/Files/groupn-m0.1/results/<name>.{device,events,probe,ping}.
set -euo pipefail

NAME=${1:?run name}
SECS=${2:?seconds}
DEVICE=mehran@${3:?device ip}
OVERLAY=${4:?overlay address}
shift 4
HUB=mehran@${HUB_IP:-10.211.55.6}
DIR=${DEVICE_DIR:-groupn-m0.1}
OUT="$HOME/Files/groupn-m0.1/results"
SSH=(ssh -o ControlPath="${SSH_CONTROL_PATH:-none}")
mkdir -p "$OUT"

started=$(date -u '+%Y-%m-%d %H:%M:%S UTC')
"${SSH[@]}" "$HUB" "cd groupn-m0.1/hub && sudo ./hub.sh observe $OVERLAY $SECS $NAME"
sleep 10
"${SSH[@]}" "$DEVICE" "cd $DIR && sudo ./m01.sh $*" | tee "$OUT/$NAME.device"
elapsed=$(($(date +%s) - $(date -j -u -f '%Y-%m-%d %H:%M:%S UTC' "$started" +%s)))
remaining=$((SECS + 2 - elapsed))
if [ "$remaining" -gt 0 ]; then
    sleep "$remaining"
fi
"${SSH[@]}" "$DEVICE" "cd $DIR && sudo ./m01.sh events '$started'" >"$OUT/$NAME.events"
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.probe" >"$OUT/$NAME.probe"
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.ping" >"$OUT/$NAME.ping"
grep -E 'gap|stall|dropped|session after|summary|unanswered' "$OUT/$NAME.probe" || true

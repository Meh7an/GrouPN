#!/usr/bin/env bash
# A forced transport gap, on royalmac: the hub watches a device for <secs> seconds and drops its
# own TCP 443 for <gap> seconds, 10 s in. The device keeps its adapters and address.
#   cut-run.sh <name> <secs> <overlay-address> <gap>
set -euo pipefail

NAME=${1:?run name}
SECS=${2:?seconds}
OVERLAY=${3:?overlay address}
GAP=${4:?gap seconds}
HUB=mehran@${HUB_IP:-10.211.55.6}
OUT="$HOME/Files/groupn-m0.1/results"
SSH=(ssh -o ControlPath="${SSH_CONTROL_PATH:-none}")
mkdir -p "$OUT"

"${SSH[@]}" "$HUB" "cd groupn-m0.1/hub && sudo ./hub.sh observe $OVERLAY $SECS $NAME"
sleep 10
"${SSH[@]}" "$HUB" "cd groupn-m0.1/hub && sudo ./hub.sh cut $GAP" | tee "$OUT/$NAME.device"
sleep $((SECS - 10 - GAP + 2))
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.probe" >"$OUT/$NAME.probe"
"${SSH[@]}" "$HUB" "cat groupn-m0.1/hub/run/obs-$NAME.ping" >"$OUT/$NAME.ping"
grep -E 'gap|stall|dropped|session after|summary|unanswered' "$OUT/$NAME.probe" || true

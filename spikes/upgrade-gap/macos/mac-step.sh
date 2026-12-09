#!/usr/bin/env bash
# M0.1 on royalmac, run by Mehran in a terminal (sudo asks for the privileged step):
#   mac-step.sh pkg <path-to-GrouPN.pkg>   reinstall the pkg over the running agent
#   mac-step.sh kickstart                  launchctl kickstart -k system/groupn.agent
# A 5 Hz ping to the hub's overlay address runs from 10 s before the step to 50 s after it;
# the script prints the longest silence, the step's own times and the agent's report lines.
set -euo pipefail

STEP=${1:?pkg or kickstart}
OUT="$HOME/Files/groupn-m0.1/results"
HUB=10.66.0.1
mkdir -p "$OUT"
NAME="mac-$STEP-$(date -u +%H%M%S)"

stamp() {
    echo "$(date -u +%FT%TZ) $*" | tee -a "$OUT/$NAME.device"
}

# The password prompt comes first, so a slow answer cannot push the step past the ping's window.
sudo -v
ping --apple-time -i 0.2 -t 62 "$HUB" >"$OUT/$NAME.ping" 2>&1 &
PING=$!
stamp "before: $(groupn status 2>/dev/null | awk '$1 == "connection"' || true)"
sleep 10
case "$STEP" in
pkg)
    stamp "installer -pkg ${2:?pkg path}"
    sudo installer -pkg "$2" -target / >>"$OUT/$NAME.device" 2>&1
    ;;
kickstart)
    stamp "launchctl kickstart -k system/groupn.agent"
    sudo launchctl kickstart -k system/groupn.agent
    ;;
*)
    echo "unknown step $STEP" >&2
    exit 2
    ;;
esac
stamp "step returned"
until groupn status 2>/dev/null | grep -q '^connection  connected'; do
    sleep 0.5
done
stamp "connected again"
wait "$PING" || true
groupn diagnostics --out "$OUT/$NAME.report" >/dev/null 2>&1 || true

# --apple-time prints local wall-clock times; the longest wait between replies is the gap.
awk '/bytes from/ {
    split($1, t, ":"); now = t[1] * 3600 + t[2] * 60 + t[3]
    if (last != "" && now - last > worst) { worst = now - last; from = previous }
    last = now; previous = $1
} END { printf "longest silence %.2f s after %s (local time)\n", worst, from }' "$OUT/$NAME.ping" |
    tee -a "$OUT/$NAME.device"
grep -E 'stopping|stopped|connecting again|connected upstream|WireGuard is' "$OUT/$NAME.report" |
    grep -viE 'api|hash|token|secret' | tail -8 || true
echo "results: $OUT/$NAME.*"

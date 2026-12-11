#!/usr/bin/env bash
# M0.3 re-origination cost on Linux: one TCP stream to the far side's `echo --blast` port, on
# the physical path and through the tap (TUN, the router, its direct socket), each way.
#
#   FAR=<echo address> throughput.sh [rounds] [seconds]
set -euo pipefail

SPIKE=${SPIKE:-/tmp/per-app-spike}
FAR=${FAR:?set FAR to the far side address}
ROUNDS=${1:-3}
SECONDS_EACH=${2:-30}
OUT=${OUT:-/tmp/m03}
mkdir -p "$OUT"

cpu_seconds() { ps -o times= -p "$1" | tr -d ' '; }

for round in $(seq 1 "$ROUNDS"); do
    for dir in up down; do
        printf 'physical %s %s: ' "$round" "$dir"
        "$SPIKE" blast --target "$FAR:47003" --dir "$dir" --seconds "$SECONDS_EACH"

        sudo sh -c "nohup $SPIKE tap --routes $FAR/32 --seconds $((SECONDS_EACH + 8)) \
            --out $OUT/tp-$round-$dir.csv > $OUT/tp-$round-$dir.log 2>&1 &"
        sleep 3
        tap=$(pgrep -f "^$SPIKE tap")
        before=$(cpu_seconds "$tap")
        printf 'tap %s %s: ' "$round" "$dir"
        "$SPIKE" blast --target "$FAR:47003" --dir "$dir" --seconds "$SECONDS_EACH"
        echo "  tap cpu seconds: $before -> $(cpu_seconds "$tap")"
        while pgrep -f "^$SPIKE tap" >/dev/null; do sleep 1; done
    done
done

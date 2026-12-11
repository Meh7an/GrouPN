#!/usr/bin/env bash
# Throughput over the overlay from the device's shell (an ordinary app uid inside the VPN) to
# lab/bench_peer.py on the hub: RUNS downloads of SECONDS each, then RUNS uploads of MB each.
# Usage: bench-device.sh [adb serial] [runs] [seconds] [megabytes]. Downloads end by `timeout`
# (toybox nc keeps reading after its input ends, whatever -q says); uploads end when the peer
# closes after the client's half-close. The hub's bench.log has each connection's own rate.
set -euo pipefail

adb="${ADB:-$HOME/Library/Android/sdk/platform-tools/adb}"
serial="${1:--e}"
runs="${2:-3}"
seconds="${3:-10}"
megabytes="${4:-50}"
peer="10.66.0.1 5201"

device() {
    if [ "$serial" = "-e" ] || [ "$serial" = "-d" ]; then
        "$adb" "$serial" shell "$@"
    else
        "$adb" -s "$serial" shell "$@"
    fi
}

for run in $(seq 1 "$runs"); do
    device "s=\$(date +%s%N); bytes=\$(printf d | timeout $seconds nc $peer | wc -c); \
        e=\$(date +%s%N); echo \"down $run: \$bytes bytes in \$(( (e - s) / 1000000 )) ms, \
        \$(( bytes * 8 / ((e - s) / 1000) )) Mbps\""
done
for run in $(seq 1 "$runs"); do
    device "s=\$(date +%s%N); (printf u; dd if=/dev/zero bs=1048576 count=$megabytes 2>/dev/null) \
        | timeout 300 nc $peer; e=\$(date +%s%N); bytes=$((megabytes * 1048576)); \
        echo \"up $run: \$bytes bytes in \$(( (e - s) / 1000000 )) ms, \
        \$(( bytes * 8 / ((e - s) / 1000) )) Mbps\""
done

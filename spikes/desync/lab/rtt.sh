#!/bin/sh
# Adds MS milliseconds of round trip between the clients and everything behind the censor, half
# each way on the root-nat link, as root. 0 removes it.
set -eu

MS=$1
HALF=$((MS / 2))

for link in "root r-nat" "nat nat-r"; do
    set -- $link
    if [ "$1" = root ]; then run=""; else run="ip netns exec $1"; fi
    $run tc qdisc del dev "$2" root 2>/dev/null || true
    if [ "$HALF" -gt 0 ]; then
        $run tc qdisc add dev "$2" root netem delay "${HALF}ms"
    fi
done
echo "rtt: +${MS} ms"

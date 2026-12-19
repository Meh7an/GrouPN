#!/bin/sh
# Stops every lab process and removes the namespaces and the route, as root.
set -u

for name in dpi proxy target hub; do
    if [ -f "/run/m6-$name.pid" ]; then
        kill "$(cat "/run/m6-$name.pid")" 2>/dev/null
        rm -f "/run/m6-$name.pid"
    fi
done
ip route del 10.99.0.0/16 2>/dev/null
ip link del r-nat 2>/dev/null
for name in nat dpi hub; do
    ip netns del "$name" 2>/dev/null
done
echo "down"

#!/bin/sh
# Builds M6.0's censor chain inside this VM, as root. Clients reach the lab hub at 10.99.3.2
# through four network namespaces in a row:
#   root (UPLINK) -> nat (normalising NAT) -> dpi (NFQUEUE censor) -> hub (groupn-hub, target)
# Runtime only: a reboot or the VM snapshot's revert removes all of it.
set -eu

UPLINK=${UPLINK:-enp0s5}

for name in nat dpi hub; do
    ip netns add "$name"
    ip -n "$name" link set lo up
done

ip link add r-nat type veth peer name nat-r netns nat
ip link add nat-dpi netns nat type veth peer name dpi-nat netns dpi
ip link add dpi-hub netns dpi type veth peer name hub-dpi netns hub

ip addr add 10.99.1.1/30 dev r-nat
ip -n nat addr add 10.99.1.2/30 dev nat-r
ip -n nat addr add 10.99.2.1/30 dev nat-dpi
ip -n dpi addr add 10.99.2.2/30 dev dpi-nat
ip -n dpi addr add 10.99.3.1/24 dev dpi-hub
ip -n hub addr add 10.99.3.2/24 dev hub-dpi

ip link set r-nat up
ip -n nat link set nat-r up
ip -n nat link set nat-dpi up
ip -n dpi link set dpi-nat up
ip -n dpi link set dpi-hub up
ip -n hub link set hub-dpi up

ip route add 10.99.0.0/16 via 10.99.1.2
ip -n nat route add default via 10.99.1.1
ip -n nat route add 10.99.3.0/24 via 10.99.2.2
ip -n dpi route add default via 10.99.2.1
ip -n hub route add default via 10.99.3.1

sysctl -qw net.ipv4.ip_forward=1
for name in nat dpi; do
    ip netns exec "$name" sysctl -qw net.ipv4.ip_forward=1
done
for name in root nat dpi hub; do
    if [ "$name" = root ]; then run=""; else run="ip netns exec $name"; fi
    $run sysctl -qw net.ipv4.conf.all.rp_filter=0
    $run sysctl -qw net.ipv4.conf.default.rp_filter=0
done

# The censor must see segments as the client sent them: no coalescing on the way in, and full
# checksums on packets the namespaces make themselves (the terminating proxy's, the hub's).
ethtool -K "$UPLINK" gro off lro off >/dev/null 2>&1 || true
for pair in "root r-nat" "nat nat-r" "nat nat-dpi" "dpi dpi-nat" "dpi dpi-hub" "hub hub-dpi"; do
    set -- $pair
    if [ "$1" = root ]; then run=""; else run="ip netns exec $1"; fi
    $run ethtool -K "$2" tx off gro off tso off gso off >/dev/null
done

echo "up: hub address 10.99.3.2; route 10.99.0.0/16 to this VM's $UPLINK address"

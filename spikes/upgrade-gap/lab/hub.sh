#!/usr/bin/env bash
# M0.1 lab hub inside a Linux VM, run as root from the folder lab.sh pushed: the hub's real
# pieces (kernel WireGuard on 10.66.0.1, wgframe server on 127.0.0.1:7001, sing-box REALITY on
# 443) with throwaway keys.
#   hub.sh start    bring the hub up (idempotent)
#   hub.sh stop     take down only what this script started
#   hub.sh status   the link, the peers' last handshakes and the two processes
#   hub.sh cut <s>  drop the hub's TCP 443 for <s> seconds (the devices keep their adapters)
#   hub.sh observe <addr> <s> <name>  probe and ping a device for <s> seconds into run/obs-*
#   hub.sh rdp on|off [addr]  forward the hub's 3389 to a device's RDP (firewalld, runtime)
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
LINK=labhub0
RUN="$HERE/run"
mkdir -p "$RUN"

running() {
    [ -f "$RUN/$1.pid" ] && kill -0 "$(cat "$RUN/$1.pid")" 2>/dev/null
}

spawn() {
    local name=$1
    shift
    if running "$name"; then
        return
    fi
    nohup "$@" >>"$RUN/$name.log" 2>&1 </dev/null &
    echo $! >"$RUN/$name.pid"
}

open_port() {
    if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
        firewall-cmd --quiet --add-port=443/tcp
    fi
}

close_port() {
    if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
        firewall-cmd --quiet --remove-port=443/tcp || true
    fi
}

start() {
    if ! ip link show "$LINK" >/dev/null 2>&1; then
        ip link add "$LINK" type wireguard
        # Ubuntu's AppArmor profile lets wg read only /etc/wireguard; the copy lives there just
        # for this call.
        install -m 600 "$HERE/hub.conf" "/etc/wireguard/m01-$LINK.conf"
        wg setconf "$LINK" "/etc/wireguard/m01-$LINK.conf"
        rm -f "/etc/wireguard/m01-$LINK.conf"
        ip address add 10.66.0.1/24 dev "$LINK"
        ip link set "$LINK" mtu 60000 up
    fi
    spawn wgframe "$HERE/wgframe" server -tcp 127.0.0.1:7001 -udp 127.0.0.1:51820
    spawn sing-box "$HERE/sing-box" run -c "$HERE/server.json"
    open_port
    status
}

stop() {
    local name
    for name in sing-box wgframe; do
        if running "$name"; then
            kill "$(cat "$RUN/$name.pid")"
        fi
        rm -f "$RUN/$name.pid"
    done
    close_port
    ip link del "$LINK" 2>/dev/null || true
    echo "hub stopped"
}

status() {
    ip -brief address show "$LINK" 2>/dev/null || echo "$LINK absent"
    wg show "$LINK" latest-handshakes 2>/dev/null | awk '{ print "peer handshake", $2 }'
    local name
    for name in wgframe sing-box; do
        if running "$name"; then echo "$name running"; else echo "$name stopped"; fi
    done
}

# An nftables table of its own, deleted afterwards, so the VM's own rules stay untouched.
cut() {
    local seconds=${1:?seconds}
    nft add table inet m01cut
    nft add chain inet m01cut input '{ type filter hook input priority -10; }'
    nft add rule inet m01cut input tcp dport 443 drop
    echo "$(date -u +%FT%T.%3NZ) cut start ${seconds}s"
    sleep "$seconds"
    nft delete table inet m01cut
    echo "$(date -u +%FT%T.%3NZ) cut end"
}

# The probe and a timestamped ping toward a device, in the background, for <secs> seconds.
observe() {
    local target=${1:?device overlay address} seconds=${2:?seconds} name=${3:?run name}
    nohup "$HERE/upgrade-probe" watch "$target:7070" --interval-ms 50 --secs "$seconds" \
        >"$RUN/obs-$name.probe" 2>&1 </dev/null &
    nohup ping -D -O -i 0.2 -w "$seconds" "$target" >"$RUN/obs-$name.ping" 2>&1 </dev/null &
    echo "$(date -u +%FT%T.%3NZ) observing $target for ${seconds}s as $name"
}

# RDP from royalmac's own client into a device over the overlay: firewalld (runtime only)
# forwards the hub's 3389 to the device and masquerades, so the session's path past the hub is
# the overlay the upgrades cut.
rdp() {
    local device=${2:-10.66.0.201}
    case "${1:-}" in
    on)
        firewall-cmd --quiet --add-forward-port="port=3389:proto=tcp:toport=3389:toaddr=$device"
        firewall-cmd --quiet --add-masquerade
        echo "rdp forward to $device on"
        ;;
    off)
        firewall-cmd --quiet --remove-forward-port="port=3389:proto=tcp:toport=3389:toaddr=$device" || true
        firewall-cmd --quiet --remove-masquerade || true
        echo "rdp forward off"
        ;;
    esac
}

case "${1:-}" in
start) start ;;
rdp) rdp "${2:-}" "${3:-}" ;;
stop) stop ;;
status) status ;;
cut) cut "${2:-}" ;;
observe) observe "${2:-}" "${3:-}" "${4:-}" ;;
*) sed -n 2,11p "$0" ;;
esac

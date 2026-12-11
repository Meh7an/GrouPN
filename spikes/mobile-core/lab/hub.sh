#!/usr/bin/env bash
# The lab hub for M0.5, run as root in "GrouPN Fedora" from the folder holding hub.conf (M0.1's
# WireGuard config), serve.env (GROUPN_* settings for M0.2's server, mode 0600), serve (M0.2's
# example, linux-arm64) and bench_peer.py. Usage: hub.sh start|stop|status.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
link=labhub0
run="$here/run"
ports=(443/tcp 5201/tcp)
mkdir -p "$run"

running() {
    [ -f "$run/$1.pid" ] && kill -0 "$(cat "$run/$1.pid")" 2>/dev/null
}

spawn() {
    local name=$1
    shift
    if running "$name"; then
        return
    fi
    nohup "$@" >>"$run/$name.log" 2>&1 </dev/null &
    echo $! >"$run/$name.pid"
}

firewall() {
    local action=$1 port
    if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
        for port in "${ports[@]}"; do
            firewall-cmd --quiet "--$action-port=$port" || true
        done
    fi
}

start() {
    if ! ip link show "$link" >/dev/null 2>&1; then
        ip link add "$link" type wireguard
        wg setconf "$link" "$here/hub.conf"
        ip address add 10.66.0.1/24 dev "$link"
        ip link set "$link" mtu 60000 up
    fi
    set -a
    # shellcheck disable=SC1091
    . "$here/serve.env"
    set +a
    spawn serve "$here/serve" 0.0.0.0:443
    spawn bench python3 "$here/bench_peer.py" 10.66.0.1 5201
    firewall add
    status
}

stop() {
    local name
    for name in bench serve; do
        if running "$name"; then
            kill "$(cat "$run/$name.pid")"
        fi
        rm -f "$run/$name.pid"
    done
    firewall remove
    ip link del "$link" 2>/dev/null || true
    echo "hub stopped"
}

status() {
    ip -brief address show "$link" 2>/dev/null || echo "$link absent"
    wg show "$link" latest-handshakes 2>/dev/null | awk '{ print "peer handshake", $2 }'
    wg show "$link" transfer 2>/dev/null | awk '$2 > 0 { print "peer rx", $2, "tx", $3 }'
    local name
    for name in serve bench; do
        if running "$name"; then echo "$name running"; else echo "$name stopped"; fi
    done
}

case "${1:-}" in
start) start ;;
stop) stop ;;
status) status ;;
*)
    echo "usage: hub.sh start|stop|status" >&2
    exit 2
    ;;
esac

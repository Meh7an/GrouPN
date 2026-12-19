#!/bin/sh
# Sets the normalising NAT in the nat namespace, as root:
#   none       plain routing
#   forward    conntrack drops what it marks INVALID (out-of-window sequence or ack, bad
#              checksum) before the DPI, and the source is rewritten, as research §4.3 reports
#   terminate  every connection to 443 ends at a proxy here; a new one goes on to the hub
# Usage: nat.sh none|forward|terminate [DIR with desync-tools]
set -eu

MODE=$1
DIR=${2:-$(dirname "$0")}
PIDFILE=/run/m6-proxy.pid

ns() { ip netns exec nat "$@"; }

if [ -f "$PIDFILE" ]; then
    kill "$(cat "$PIDFILE")" 2>/dev/null || true
    rm -f "$PIDFILE"
fi
for table in filter nat mangle; do
    ns iptables -t "$table" -F
done

case "$MODE" in
    none) ;;
    forward)
        ns sysctl -qw net.netfilter.nf_conntrack_tcp_be_liberal=0 2>/dev/null || true
        ns sysctl -qw net.netfilter.nf_conntrack_checksum=1 2>/dev/null || true
        ns iptables -A FORWARD -m conntrack --ctstate INVALID -j DROP
        ns iptables -t nat -A POSTROUTING -o nat-dpi -j MASQUERADE
        ;;
    terminate)
        ns iptables -t nat -A PREROUTING -i nat-r -p tcp --dport 443 -j REDIRECT --to-ports 15001
        ip netns exec nat setsid "$DIR/desync-tools" proxy --listen 0.0.0.0:15001 \
            </dev/null >>"$DIR/proxy.log" 2>&1 &
        echo $! >"$PIDFILE"
        ;;
    *)
        echo "nat.sh: mode is none, forward or terminate" >&2
        exit 2
        ;;
esac
echo "nat: $MODE"

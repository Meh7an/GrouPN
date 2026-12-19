#!/bin/sh
# Starts or stops the toy censor in the dpi namespace, as root. Only the client flows to the
# hub go to the queue; the hub's own dials to its target do not.
# Usage: dpi.sh start DIR [desync-tools dpi flags...]   |   dpi.sh stop
set -eu

PIDFILE=/run/m6-dpi.pid

ns() { ip netns exec dpi "$@"; }

stop() {
    if [ -f "$PIDFILE" ]; then
        kill "$(cat "$PIDFILE")" 2>/dev/null || true
        rm -f "$PIDFILE"
    fi
    ns iptables -t mangle -F
    ns iptables -F
}

case "${1:-}" in
    start)
        DIR=$2
        shift 2
        stop
        ns iptables -t mangle -A PREROUTING -p tcp -d 10.99.3.2 --dport 443 \
            -j NFQUEUE --queue-num 0
        ns iptables -t mangle -A PREROUTING -p tcp -s 10.99.3.2 --sport 443 \
            -j NFQUEUE --queue-num 0
        ns iptables -A FORWARD -p tcp -m mark --mark 1 -j REJECT --reject-with tcp-reset
        ip netns exec dpi setsid "$DIR/desync-tools" dpi --queue 0 "$@" \
            </dev/null >>"${LOG:-$DIR/dpi.log}" 2>&1 &
        echo $! >"$PIDFILE"
        echo "dpi: started with $*"
        ;;
    stop)
        stop
        echo "dpi: stopped"
        ;;
    *)
        echo "usage: dpi.sh start DIR [flags...] | dpi.sh stop" >&2
        exit 2
        ;;
esac

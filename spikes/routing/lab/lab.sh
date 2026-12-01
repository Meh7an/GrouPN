#!/usr/bin/env bash
# M0.7 loopback lab: the router's VPN leg is shoes (SOCKS5 on 127.0.0.1:1080, Chrome 158 hello)
# speaking REALITY + Vision to a local sing-box 1.14.4 server whose direct outbound is bound to
# the physical interface, so it never loops into the spike's TUN. M0.8's throwaway keys.
# Works with the bash 3.2 that macOS ships.
set -euo pipefail
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${GROUPN_LAB_DIR:-$HOME/Files/groupn-m0.7}
KEYS=${GROUPN_LAB_KEYS:-$HOME/Files/groupn-m0.8/keys/bench.env}
RUN=$WORK/run
SING_BOX=${SING_BOX:-/usr/local/bin/sing-box}
SHOES=${SHOES:-$HOME/Files/groupn-m0.11/shoes/target/release/shoes}

usage() {
    cat >&2 <<'EOF'
usage:
  lab.sh render         fill the templates with the bench keys and the interface into $WORK/run
  lab.sh up             start the server and shoes in the background (logs in $WORK/run)
  lab.sh down           stop them
  lab.sh server-down    stop only the server: REALITY is down, shoes still answers SOCKS
  lab.sh server-up      start the server again
  lab.sh frame SECS     iperf3 through shoes' port forward (the wgframe stream's path)
EOF
    exit 2
}

interface() {
    route -n get default | awk '/interface:/ { print $2 }'
}

render() {
    mkdir -p "$RUN"
    # shellcheck disable=SC1090
    . "$KEYS"
    local iface name
    iface=$(interface)
    for name in server shoes; do
        jq --arg priv "$REALITY_PRIVATE_KEY" --arg pub "$REALITY_PUBLIC_KEY" \
            --arg uuid "$VLESS_UUID" --arg sid "$SHORT_ID" --arg iface "$iface" \
            'walk(if type == "string" then
                gsub("@REALITY_PRIVATE_KEY@"; $priv) | gsub("@REALITY_PUBLIC_KEY@"; $pub)
                | gsub("@VLESS_UUID@"; $uuid) | gsub("@SHORT_ID@"; $sid)
                | gsub("@IFACE@"; $iface)
              else . end)' \
            "$HERE/$name.json" >"$RUN/$name.json"
    done
    "$SING_BOX" check -c "$RUN/server.json"
    "$SHOES" check "$RUN/shoes.json" >/dev/null
    echo "rendered and checked for $iface: $RUN"
}

start() {
    local name=$1
    shift
    "$@" >>"$RUN/$name.log" 2>&1 &
    echo $! >"$RUN/$name.pid"
}

stop() {
    local pidfile=$RUN/$1.pid
    if [ -f "$pidfile" ]; then
        kill "$(cat "$pidfile")" 2>/dev/null || true
        rm -f "$pidfile"
    fi
}

wait_port() {
    local port=$1 tries=0
    until lsof -nP -iTCP:"$port" -sTCP:LISTEN >/dev/null 2>&1; do
        tries=$((tries + 1))
        if [ "$tries" -gt 100 ]; then
            echo "port $port did not open" >&2
            return 1
        fi
        sleep 0.1
    done
}

case ${1:-} in
render) render ;;
up)
    start server "$SING_BOX" run -c "$RUN/server.json"
    start shoes "$SHOES" "$RUN/shoes.json"
    wait_port 8443
    wait_port 1080
    echo "lab up: server 127.0.0.1:8443, SOCKS5 127.0.0.1:1080, forward 127.0.0.1:7000"
    ;;
down)
    stop shoes
    stop server
    stop iperf3
    echo "lab down"
    ;;
server-down)
    stop server
    echo "server down at $(date +%s)"
    ;;
server-up)
    start server "$SING_BOX" run -c "$RUN/server.json"
    wait_port 8443
    echo "server up at $(date +%s)"
    ;;
frame)
    [ -n "${2:-}" ] || usage
    start iperf3 iperf3 -s -B 127.0.0.1 -p 7001
    wait_port 7001
    iperf3 -c 127.0.0.1 -p 7000 -t "$2" -f m | tail -4
    stop iperf3
    ;;
*) usage ;;
esac

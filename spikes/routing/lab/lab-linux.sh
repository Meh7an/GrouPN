#!/usr/bin/env bash
# M0.7 loopback lab on Linux, the twin of lab.sh: the router's VPN leg is shoes (SOCKS5 on
# 127.0.0.1:1080, Chrome 158 hello) speaking REALITY + Vision to a local sing-box 1.14.4 server
# whose direct outbound is bound to the physical interface, so it never loops into the spike's
# TUN. Its own throwaway keys, never printed. Runs as the user; nothing here needs root.
set -euo pipefail
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${GROUPN_LAB_DIR:-$HOME/groupn-m0.7}
KEYS=$WORK/keys/lab.env
RUN=$WORK/run
SING_BOX=${SING_BOX:-$WORK/bin/sing-box}
SHOES=${SHOES:-$WORK/bin/shoes}
BLAST=${BLAST:-$WORK/target/release/tun-windows}
# lab.sh's 7000 and 7001 are wgframe's ports on a node, so this lab keeps off them.
FORWARD_PORT=7100
FRAME_PORT=7101

usage() {
    cat >&2 <<'EOF'
usage:
  lab-linux.sh keys         make the throwaway keys, once
  lab-linux.sh render       fill the templates with the keys and the interface into $WORK/run
  lab-linux.sh up           start the server and shoes in the background (logs in $WORK/run)
  lab-linux.sh down         stop them
  lab-linux.sh server-down  stop only the server: REALITY is down, shoes still answers SOCKS
  lab-linux.sh server-up    start the server again
  lab-linux.sh frame SECS   blast through shoes' port forward (the wgframe stream's path)
EOF
    exit 2
}

# Outside every captured range, so the answer is the physical path during a run too.
interface() {
    ip -4 route get 8.8.8.8 | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") print $(i + 1) }'
}

keys() {
    if [ -f "$KEYS" ]; then
        echo "keys exist: $KEYS"
        return
    fi
    mkdir -p "$(dirname "$KEYS")"
    local pair
    pair=$("$SING_BOX" generate reality-keypair)
    {
        printf 'REALITY_PRIVATE_KEY=%s\n' "$(awk '/^PrivateKey:/ { print $2 }' <<<"$pair")"
        printf 'REALITY_PUBLIC_KEY=%s\n' "$(awk '/^PublicKey:/ { print $2 }' <<<"$pair")"
        printf 'VLESS_UUID=%s\n' "$("$SING_BOX" generate uuid)"
        printf 'SHORT_ID=%s\n' "$("$SING_BOX" generate rand 8 --hex)"
    } >"$KEYS"
    echo "keys written to $KEYS (not printed)"
}

render() {
    mkdir -p "$RUN"
    # shellcheck disable=SC1090
    . "$KEYS"
    local iface name text
    iface=$(interface)
    [ -n "$iface" ]
    for name in server shoes; do
        text=$(<"$HERE/$name.json")
        text=${text//@REALITY_PRIVATE_KEY@/$REALITY_PRIVATE_KEY}
        text=${text//@REALITY_PUBLIC_KEY@/$REALITY_PUBLIC_KEY}
        text=${text//@VLESS_UUID@/$VLESS_UUID}
        text=${text//@SHORT_ID@/$SHORT_ID}
        text=${text//@IFACE@/$iface}
        text=${text//127.0.0.1:7000/127.0.0.1:$FORWARD_PORT}
        text=${text//127.0.0.1:7001/127.0.0.1:$FRAME_PORT}
        printf '%s\n' "$text" >"$RUN/$name.json"
    done
    "$SING_BOX" check -c "$RUN/server.json"
    "$SHOES" check "$RUN/shoes.json" >/dev/null
    echo "rendered and checked for $iface: $RUN"
}

# setsid and no stdin, so the lab outlives the SSH session that started it.
start() {
    local name=$1
    shift
    setsid "$@" >>"$RUN/$name.log" 2>&1 </dev/null &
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
    until [ -n "$(ss -Hltn "sport = :$port")" ]; do
        tries=$((tries + 1))
        if [ "$tries" -gt 100 ]; then
            echo "port $port did not open" >&2
            return 1
        fi
        sleep 0.1
    done
}

start_server() {
    start server "$SING_BOX" run -c "$RUN/server.json"
    wait_port 8443
}

case ${1:-} in
keys) keys ;;
render) render ;;
up)
    start_server
    start shoes "$SHOES" "$RUN/shoes.json"
    wait_port 1080
    echo "lab up: server 127.0.0.1:8443, SOCKS5 127.0.0.1:1080, forward 127.0.0.1:$FORWARD_PORT"
    ;;
down)
    stop shoes
    stop server
    stop blast
    echo "lab down"
    ;;
server-down)
    stop server
    echo "server down at $(date +%s.%N)"
    ;;
server-up)
    start_server
    echo "server up at $(date +%s.%N)"
    ;;
frame)
    [ -n "${2:-}" ] || usage
    start blast "$BLAST" blast-server --listen "127.0.0.1:$FRAME_PORT"
    wait_port "$FRAME_PORT"
    "$BLAST" blast --connect "127.0.0.1:$FORWARD_PORT" --secs "$2"
    stop blast
    ;;
*) usage ;;
esac

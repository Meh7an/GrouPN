#!/usr/bin/env bash
# Loopback bench for M0.8: iperf3 -> client -> local sing-box REALITY server -> iperf3.
# BENCH_PATH=cdn (M0.11) swaps in the CDN exit: VLESS over WebSocket + TLS to a local sing-box
# inbound with gen.py's CDN settings, shoes sending Chrome 158's wss:// hello.
# Works with the bash 3.2 that macOS ships.
set -euo pipefail
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
BENCH_PATH=${BENCH_PATH:-reality}
case $BENCH_PATH in
reality)
    WORK=${GROUPN_BENCH_DIR:-$HOME/Files/groupn-m0.8}
    KEYS=$WORK/keys/bench.env
    ;;
cdn)
    WORK=${GROUPN_BENCH_DIR:-$HOME/Files/groupn-m0.11}
    KEYS=$WORK/keys/cdn.env
    export GROUPN_CHROME_HELLO=1
    ;;
*)
    echo "BENCH_PATH must be reality or cdn" >&2
    exit 2
    ;;
esac
RUN=$WORK/run
RESULTS=${GROUPN_RESULTS_DIR:-$WORK/results}
SING_BOX=${SING_BOX:-/usr/local/bin/sing-box}
SHOES=${SHOES:-$WORK/shoes/target/release/shoes}
LEAF=${LEAF:-$WORK/leaf/target/release/leaf}
DUMP=${DUMP:-$REPO/target/debug/clienthello-dump}
# M2.7's transport crate, through its example.
GROUPN=${GROUPN:-$REPO/target/release/examples/forward}

FRAME_PORT=7000
IPERF_PORT=7001
SERVER_PORT=8443
DUMP_PORT=9443
SOCKS_PORT=1080
CLIENTS=${BENCH_CLIENTS:-singbox shoes}
TUN_CLIENTS="singbox shoes leaf"
TUN_TARGET=198.19.255.1
PIDS=()

usage() {
    cat >&2 <<'EOF'
usage:
  bench.sh render                       fill the templates with the bench keys into $WORK/run
                                        (BENCH_PATH=cdn: the CDN exit, singbox and shoes only)
  bench.sh smoke CLIENT                 one 5 s run each way (CLIENT: singbox, shoes or groupn)
  bench.sh interop CLIENT               one connection through the stack (also leaf)
  bench.sh frame ROUNDS SECS [FIRST]    alternating rounds, results appended to frame.tsv
                                        (BENCH_CLIENTS="singbox groupn" picks the clients)
  bench.sh summary [frame|tun]          medians per client and direction
  bench.sh hello CLIENT COUNT           save COUNT ClientHellos from CLIENT into $WORK/hello
  sudo bench.sh tun ROUNDS SECS [FIRST [CLIENT...]]
                                        TUN path (default: singbox shoes leaf); tun.tsv
                                        (TUN_MTU overrides the templates' 9000)
EOF
    exit 2
}

cleanup() {
    local pid
    for pid in "${PIDS[@]:-}"; do
        [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
    done
    for pid in "${PIDS[@]:-}"; do
        [ -n "$pid" ] && wait "$pid" 2>/dev/null || true
    done
    PIDS=()
    if [ "$(id -u)" = 0 ]; then
        route -n delete -host "$TUN_TARGET" >/dev/null 2>&1 || true
        [ -n "${SUDO_USER:-}" ] && chown -R "$SUDO_USER" "$RUN" "$RESULTS" 2>/dev/null || true
    fi
}
trap cleanup EXIT

render_cdn() {
    local name template
    for name in server singbox-client shoes-client; do
        template=${name/-client/-cdn-client}
        [ "$name" = server ] && template=server-cdn
        jq --arg uuid "$VLESS_UUID" --arg path "$CDN_PATH" --arg fp "$CERT_SHA256" \
            --arg cert "$WORK/keys/cdn.crt" --arg key "$WORK/keys/cdn.key" \
            'walk(if type == "string" then
                gsub("@VLESS_UUID@"; $uuid) | gsub("@CDN_PATH@"; $path)
                | gsub("@CERT_SHA256@"; $fp) | gsub("@CERT_PATH@"; $cert)
                | gsub("@KEY_PATH@"; $key)
              else . end)' \
            "$HERE/configs/$template.json" >"$RUN/$name.json"
    done
    "$SING_BOX" check -c "$RUN/server.json"
    "$SING_BOX" check -c "$RUN/singbox-client.json"
    "$SHOES" check "$RUN/shoes-client.json" >/dev/null
    echo "rendered and checked: $RUN"
}

render() {
    mkdir -p "$RUN"
    # shellcheck disable=SC1090
    . "$KEYS"
    if [ "$BENCH_PATH" = cdn ]; then
        render_cdn
        return
    fi
    local name
    for name in server singbox-client shoes-client leaf-client singbox-tun shoes-tun leaf-tun; do
        jq --arg priv "$REALITY_PRIVATE_KEY" --arg pub "$REALITY_PUBLIC_KEY" \
            --arg uuid "$VLESS_UUID" --arg sid "$SHORT_ID" \
            'walk(if type == "string" then
                gsub("@REALITY_PRIVATE_KEY@"; $priv) | gsub("@REALITY_PUBLIC_KEY@"; $pub)
                | gsub("@VLESS_UUID@"; $uuid) | gsub("@SHORT_ID@"; $sid)
              else . end)' \
            "$HERE/configs/$name.json" >"$RUN/$name.json"
    done
    "$SING_BOX" check -c "$RUN/server.json"
    "$SING_BOX" check -c "$RUN/singbox-client.json"
    "$SING_BOX" check -c "$RUN/singbox-tun.json"
    "$SHOES" check "$RUN/shoes-client.json" >/dev/null
    "$SHOES" check "$RUN/shoes-tun.json" >/dev/null
    "$LEAF" -T -c "$RUN/leaf-client.json" >/dev/null
    "$LEAF" -T -c "$RUN/leaf-tun.json" >/dev/null
    echo "rendered and checked: $RUN"
}

# A port counts only when the process given owns it: another program may already listen there.
wait_port() {
    local port=$1 pid=${2:-} tries=0
    local owner=()
    if [ -n "$pid" ]; then owner=(-a -p "$pid"); fi
    until lsof -nP ${owner[@]+"${owner[@]}"} -iTCP:"$port" -sTCP:LISTEN >/dev/null 2>&1; do
        if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
            echo "the process for port $port exited; see its log in $RUN" >&2
            return 1
        fi
        tries=$((tries + 1))
        if [ "$tries" -gt 100 ]; then
            echo "port $port did not open" >&2
            return 1
        fi
        sleep 0.1
    done
}

start() {
    local log=$1
    shift
    "$@" >"$log" 2>&1 &
    PIDS+=("$!")
    LAST_PID=$!
}

start_client() {
    local client=$1 config=$2
    case $client in
    singbox) start "$RUN/client-$client.log" "$SING_BOX" run -c "$config" ;;
    shoes) start "$RUN/client-$client.log" "$SHOES" --no-reload "$config" ;;
    leaf) start "$RUN/client-$client.log" "$LEAF" -c "$config" ;;
    groupn) start "$RUN/client-$client.log" run_groupn ;;
    *) usage ;;
    esac
}

# The example reads its settings from the environment, so no key is on a command line.
run_groupn() {
    # shellcheck disable=SC1090
    . "$KEYS"
    export GROUPN_SERVER=127.0.0.1:$SERVER_PORT GROUPN_UUID=$VLESS_UUID
    if [ "$BENCH_PATH" = cdn ]; then
        export GROUPN_SERVER_NAME=cdn.groupn.test GROUPN_PATH=$CDN_PATH \
            GROUPN_CERT=$WORK/keys/cdn.crt
    else
        export GROUPN_SERVER_NAME=www.microsoft.com GROUPN_PUBLIC_KEY=$REALITY_PUBLIC_KEY \
            GROUPN_SHORT_ID=$SHORT_ID
    fi
    exec "$GROUPN" "127.0.0.1:$FRAME_PORT" "$BENCH_PATH"
}

# leaf has no listening forward inbound, so it is reached through SOCKS.
client_port() {
    if [ "$1" = leaf ]; then echo "$SOCKS_PORT"; else echo "$FRAME_PORT"; fi
}

poke() {
    if [ "$1" = leaf ]; then
        printf 'x' | nc -w 2 -X 5 -x "127.0.0.1:$SOCKS_PORT" 127.0.0.1 "$IPERF_PORT" || true
    else
        printf 'x' | nc -w 2 127.0.0.1 "$FRAME_PORT" || true
    fi
}

cpu_secs() {
    ps -o time= -p "$1" |
        awk -F: '{ total = 0; for (i = 1; i <= NF; i++) total = total * 60 + $i; print total }'
}

# Prints: mbps client_cores server_cores
measure() {
    local dir=$1 secs=$2 client_pid=$3 server_pid=$4
    local target=${5:-127.0.0.1} port=${6:-$FRAME_PORT}
    local flag="--connect-timeout 5000" json c0 s0 c1 s1 mbps
    [ "$dir" = down ] && flag="$flag -R --rcv-timeout 10000"
    c0=$(cpu_secs "$client_pid")
    s0=$(cpu_secs "$server_pid")
    # shellcheck disable=SC2086
    if ! json=$(iperf3 -c "$target" -p "$port" -t "$secs" -J $flag); then
        echo "stalled"
        return 0
    fi
    c1=$(cpu_secs "$client_pid")
    s1=$(cpu_secs "$server_pid")
    mbps=$(printf '%s' "$json" | jq '.end.sum_received.bits_per_second / 1e6')
    awk -v m="$mbps" -v c0="$c0" -v c1="$c1" -v s0="$s0" -v s1="$s1" -v t="$secs" \
        'BEGIN { printf "%.0f\t%.2f\t%.2f\n", m, (c1 - c0) / t, (s1 - s0) / t }'
}

with_stack() {
    local client=$1 config=$2
    start "$RUN/iperf3.log" iperf3 -s -p "$IPERF_PORT" --forceflush
    wait_port "$IPERF_PORT" "$LAST_PID"
    start "$RUN/server.log" "$SING_BOX" run -c "$RUN/server.json"
    SERVER_PID=$LAST_PID
    wait_port "$SERVER_PORT" "$SERVER_PID"
    start_client "$client" "$config"
    CLIENT_PID=$LAST_PID
    wait_port "$(client_port "$client")" "$CLIENT_PID"
}

interop() {
    local client=$1
    : >"$RUN/interop.out"
    start "$RUN/interop.out" nc -l 127.0.0.1 "$IPERF_PORT"
    wait_port "$IPERF_PORT" "$LAST_PID"
    start "$RUN/server.log" "$SING_BOX" run -c "$RUN/server.json"
    wait_port "$SERVER_PORT" "$LAST_PID"
    start_client "$client" "$RUN/$client-client.json"
    wait_port "$(client_port "$client")" "$LAST_PID"
    poke "$client" >/dev/null 2>&1
    sleep 0.5
    if grep -q x "$RUN/interop.out"; then
        echo "$client: a byte reached 127.0.0.1:$IPERF_PORT through the local $BENCH_PATH server"
    else
        echo "$client: nothing reached 127.0.0.1:$IPERF_PORT" >&2
        cleanup
        return 1
    fi
    cleanup
}

smoke() {
    local client=$1
    with_stack "$client" "$RUN/$client-client.json"
    printf 'up\t%s\n' "$(measure up 5 "$CLIENT_PID" "$SERVER_PID")"
    printf 'down\t%s\n' "$(measure down 5 "$CLIENT_PID" "$SERVER_PID")"
    cleanup
}

frame() {
    local rounds=$1 secs=$2 first=${3:-1} round order client dir dirs
    mkdir -p "$RESULTS"
    for round in $(seq "$first" $((first + rounds - 1))); do
        order=$(rotate "$CLIENTS" "$round")
        dirs=$(directions "$round")
        for client in $order; do
            with_stack "$client" "$RUN/$client-client.json"
            for dir in $dirs; do
                printf '%s\t%s\t%s\t%s\n' "$round" "$client" "$dir" \
                    "$(measure "$dir" "$secs" "$CLIENT_PID" "$SERVER_PID")" |
                    tee -a "$RESULTS/frame.tsv"
            done
            cleanup
        done
    done
}

# Each round starts with a different client, so none always runs first.
rotate() {
    echo "$1" | awk -v r="$2" '{ for (i = 0; i < NF; i++) printf "%s ", $((i + r - 1) % NF + 1) }'
}

directions() {
    if [ $(($1 % 2)) -eq 1 ]; then echo "up down"; else echo "down up"; fi
}

# shoes passes no device name on macOS and gets the next free utun, so the client's device is
# the utun that was not there before it started.
new_utun() {
    local before=$1 name
    for name in $(ifconfig -l); do
        case $name in utun*) ;; *) continue ;; esac
        case " $before " in *" $name "*) ;; *) echo "$name"; return ;; esac
    done
}

# shoes on macOS creates the utun but sets no address and leaves it down (its address,
# netmask and up step are Linux only), so the bench does what the agent would.
configure_utun() {
    local client=$1 iface=$2 address peer
    case $client in
    shoes) address=172.20.0.1 peer=172.20.0.2 ;;
    leaf) address=172.21.0.1 peer=172.21.0.2 ;;
    esac
    if ! ifconfig "$iface" | grep -q "inet $address "; then
        ifconfig "$iface" inet "$address" "$peer" netmask 255.255.255.252 up
    fi
}

tun_config() {
    local client=$1 config=$RUN/$1-tun-run.json mtu=${TUN_MTU:-9000}
    case $client in
    singbox) jq ".inbounds[0].mtu = $mtu" "$RUN/singbox-tun.json" >"$config" ;;
    shoes) jq ".[0].mtu = $mtu" "$RUN/shoes-tun.json" >"$config" ;;
    leaf) jq ".inbounds[0].settings.mtu = $mtu" "$RUN/leaf-tun.json" >"$config" ;;
    *) usage ;;
    esac
    echo "$config"
}

# sing-box adds its own route; for shoes and leaf the script routes the target to their utun.
wait_tun_route() {
    local client=$1 before=$2 iface="" tries=0 current
    while :; do
        current=$(route -n get "$TUN_TARGET" 2>/dev/null | awk '$1 == "interface:" { print $2 }')
        if [ "$client" = singbox ]; then
            case $current in utun*) break ;; esac
        elif [ -n "$iface" ] && [ "$current" = "$iface" ]; then
            break
        fi
        if [ "$client" != singbox ] && [ -z "$iface" ]; then
            iface=$(new_utun "$before")
            if [ -n "$iface" ]; then
                configure_utun "$client" "$iface"
                route -n add -host "$TUN_TARGET" -interface "$iface" >/dev/null
                echo "$client: routed $TUN_TARGET to $iface" >&2
            fi
        fi
        tries=$((tries + 1))
        if [ "$tries" -gt 100 ]; then
            echo "$client: no route to $TUN_TARGET through a utun" >&2
            return 1
        fi
        sleep 0.1
    done
}

tun() {
    local rounds=$1 secs=$2 first=${3:-1} round client dir before clients
    shift 3 2>/dev/null || shift $#
    clients=${*:-$TUN_CLIENTS}
    if [ "$(id -u)" != 0 ]; then
        echo "the TUN path needs root: sudo $0 tun $rounds $secs $first $clients" >&2
        exit 1
    fi
    mkdir -p "$RESULTS"
    for round in $(seq "$first" $((first + rounds - 1))); do
        for client in $(rotate "$clients" "$round"); do
            start "$RUN/iperf3.log" iperf3 -s -p "$IPERF_PORT" --forceflush
            start "$RUN/server.log" "$SING_BOX" run -c "$RUN/server.json"
            SERVER_PID=$LAST_PID
            before=$(ifconfig -l)
            start_client "$client" "$(tun_config "$client")"
            CLIENT_PID=$LAST_PID
            wait_port "$IPERF_PORT"
            wait_port "$SERVER_PORT"
            wait_tun_route "$client" "$before"
            for dir in $(directions "$round"); do
                printf '%s\t%s\t%s\t%s\n' "$round" "$client" "$dir" \
                    "$(measure "$dir" "$secs" "$CLIENT_PID" "$SERVER_PID" \
                        "$TUN_TARGET" "$IPERF_PORT")" |
                    tee -a "$RESULTS/tun.tsv"
            done
            cleanup
        done
    done
}

summary() {
    local file=$RESULTS/${1:-frame}.tsv
    printf 'client\tdir\truns\tmedian_mbps\tmin\tmax\tclient_cores\tserver_cores\n'
    sort -k2,2 -k3,3 -k4,4n "$file" | awk -F'\t' '
        function flush() {
            if (n == 0) return
            mid = (n % 2) ? v[(n + 1) / 2] : (v[n / 2] + v[n / 2 + 1]) / 2
            printf "%s\t%s\t%d\t%.0f\t%d\t%d\t%.2f\t%.2f\n",
                c, d, n, mid, v[1], v[n], cc / n, sc / n
        }
        $2 != c || $3 != d { flush(); c = $2; d = $3; n = 0; cc = 0; sc = 0 }
        $4 == "stalled" { next }
        { v[++n] = $4; cc += $5; sc += $6 }
        END { flush() }'
}

hello() {
    local client=$1 count=$2 config i
    mkdir -p "$WORK/hello"
    config=$RUN/$client-hello.json
    case $client in
    singbox) jq ".outbounds[0].server_port = $DUMP_PORT" "$RUN/singbox-client.json" >"$config" ;;
    shoes) jq ".[0].rules[0].client_chain.address = \"127.0.0.1:$DUMP_PORT\"" \
        "$RUN/shoes-client.json" >"$config" ;;
    leaf) jq ".outbounds[2].settings.port = $DUMP_PORT" "$RUN/leaf-client.json" >"$config" ;;
    *) usage ;;
    esac
    start_client "$client" "$config"
    wait_port "$(client_port "$client")"
    for i in $(seq 1 "$count"); do
        start "$RUN/dump.log" "$DUMP" listen "127.0.0.1:$DUMP_PORT" "$WORK/hello/$client-$i.bin"
        local dump_pid=$LAST_PID
        wait_port "$DUMP_PORT"
        poke "$client" >/dev/null 2>&1
        wait "$dump_pid" || true
    done
    cleanup
    "$DUMP" show "$WORK/hello/$client"-*.bin
}

[ $# -ge 1 ] || usage
case $1 in
render) render ;;
smoke) [ $# -eq 2 ] || usage; smoke "$2" ;;
interop) [ $# -eq 2 ] || usage; interop "$2" ;;
frame) [ $# -ge 3 ] || usage; frame "$2" "$3" "${4:-1}" ;;
summary) summary "${2:-frame}" ;;
tun) [ $# -ge 3 ] || usage; tun "$2" "$3" "${4:-1}" "${@:5}" ;;
hello) [ $# -eq 3 ] || usage; hello "$2" "$3" ;;
*) usage ;;
esac

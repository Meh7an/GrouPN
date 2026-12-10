#!/usr/bin/env bash
# Loopback bench for M0.2: iperf3 -> our client (transport's `forward`) -> one REALITY server
# (sing-box 1.14.4, shoes v0.3.8 or this spike) -> iperf3. The server changes, the client stays.
# The `wg` mode compares this spike's wgframe in-process against the loopback hop to wgframe.
# Every process is started here and stopped here. Works with the bash 3.2 that macOS ships.
set -euo pipefail
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
WORK=${GROUPN_BENCH_DIR:-$HOME/Files/groupn-m0.2}
KEYS=$WORK/keys/bench.env
RUN=$WORK/run
RESULTS=${GROUPN_RESULTS_DIR:-$WORK/results}
SING_BOX=${SING_BOX:-$(command -v sing-box || echo /opt/homebrew/bin/sing-box)}
SHOES=${SHOES:-$WORK/shoes/target/release/shoes}
OURS=${OURS:-$REPO/target/release/examples/serve}
FORWARD=${FORWARD:-$REPO/target/release/examples/forward}
UDP_BENCH=${UDP_BENCH:-$REPO/target/release/examples/udp_bench}
WGFRAME=${WGFRAME:-$REPO/target/release/wgframe}
TEMPLATES=$REPO/spikes/transport/configs

FRAME_PORT=7000
IPERF_PORT=7001
SERVER_PORT=8443
SINGBOX_CLIENT_PORT=7000
WG_NODE=127.0.0.1:51821
WG_HUB=127.0.0.1:51820
SERVERS=${BENCH_SERVERS:-singbox shoes groupn}
PIDS=()

usage() {
    cat >&2 <<'EOF'
usage:
  bench.sh keys                         make throwaway bench keys once (never printed)
  bench.sh render                       fill the server and client templates into $WORK/run
  bench.sh interop CLIENT               5 s each way through this spike (CLIENT: groupn, singbox)
  bench.sh smoke SERVER                 5 s each way (SERVER: singbox, shoes, groupn)
  bench.sh frame ROUNDS SECS [FIRST]    rounds over $BENCH_SERVERS, appended to frame.tsv
  bench.sh wg ROUNDS SECS [FIRST]       wgframe in-process against loopback, wg.tsv
  bench.sh summary [frame|wg]           medians per server (or mode) and direction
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
}
trap cleanup EXIT

keys() {
    if [ -f "$KEYS" ]; then
        echo "keys exist: $KEYS"
        return
    fi
    mkdir -p "$(dirname "$KEYS")"
    local pair
    pair=$("$SING_BOX" generate reality-keypair)
    {
        printf 'REALITY_PRIVATE_KEY=%s\n' "$(printf '%s\n' "$pair" | awk '/^PrivateKey:/ { print $2 }')"
        printf 'REALITY_PUBLIC_KEY=%s\n' "$(printf '%s\n' "$pair" | awk '/^PublicKey:/ { print $2 }')"
        printf 'VLESS_UUID=%s\n' "$("$SING_BOX" generate uuid)"
        printf 'SHORT_ID=%s\n' "$("$SING_BOX" generate rand --hex 8)"
    } >"$KEYS"
    echo "keys written: $KEYS"
}

render() {
    mkdir -p "$RUN"
    # shellcheck disable=SC1090
    . "$KEYS"
    local fill
    fill='walk(if type == "string" then
        gsub("@REALITY_PRIVATE_KEY@"; $priv) | gsub("@REALITY_PUBLIC_KEY@"; $pub)
        | gsub("@VLESS_UUID@"; $uuid) | gsub("@SHORT_ID@"; $sid)
      else . end)'
    local source name
    for source in "$TEMPLATES/server.json" "$TEMPLATES/singbox-client.json" \
        "$HERE/configs/shoes-server.json"; do
        name=$(basename "$source")
        jq --arg priv "$REALITY_PRIVATE_KEY" --arg pub "$REALITY_PUBLIC_KEY" \
            --arg uuid "$VLESS_UUID" --arg sid "$SHORT_ID" "$fill" "$source" >"$RUN/$name"
    done
    "$SING_BOX" check -c "$RUN/server.json"
    "$SING_BOX" check -c "$RUN/singbox-client.json"
    "$SHOES" check "$RUN/shoes-server.json" >/dev/null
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
        if [ "$tries" -gt 150 ]; then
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

# The spike and the client read their settings from the environment, so no key is on a command
# line.
run_ours() {
    # shellcheck disable=SC1090
    . "$KEYS"
    export GROUPN_PRIVATE_KEY=$REALITY_PRIVATE_KEY GROUPN_SHORT_ID=$SHORT_ID \
        GROUPN_UUID=$VLESS_UUID GROUPN_SERVER_NAME=www.microsoft.com \
        GROUPN_TARGET=www.microsoft.com:443 GROUPN_FRAME=${1:-loopback}
    exec "$OURS" "127.0.0.1:$SERVER_PORT"
}

run_forward() {
    # shellcheck disable=SC1090
    . "$KEYS"
    export GROUPN_SERVER=127.0.0.1:$SERVER_PORT GROUPN_UUID=$VLESS_UUID \
        GROUPN_SERVER_NAME=www.microsoft.com GROUPN_PUBLIC_KEY=$REALITY_PUBLIC_KEY \
        GROUPN_SHORT_ID=$SHORT_ID GROUPN_TARGET=127.0.0.1:$IPERF_PORT
    exec "$FORWARD" "127.0.0.1:$FRAME_PORT" reality
}

start_server() {
    local server=$1 frame=${2:-loopback}
    case $server in
    singbox) start "$RUN/server-$server.log" "$SING_BOX" run -c "$RUN/server.json" ;;
    shoes) start "$RUN/server-$server.log" "$SHOES" --no-reload "$RUN/shoes-server.json" ;;
    groupn) start "$RUN/server-$server.log" run_ours "$frame" ;;
    *) usage ;;
    esac
    SERVER_PID=$LAST_PID
    wait_port "$SERVER_PORT" "$SERVER_PID"
}

start_client() {
    local client=$1
    case $client in
    groupn) start "$RUN/client-$client.log" run_forward ;;
    singbox) start "$RUN/client-$client.log" "$SING_BOX" run -c "$RUN/singbox-client.json" ;;
    *) usage ;;
    esac
    CLIENT_PID=$LAST_PID
    wait_port "$FRAME_PORT" "$CLIENT_PID"
}

cpu_secs() {
    local pid total=0 secs
    for pid in "$@"; do
        secs=$(ps -o time= -p "$pid" |
            awk -F: '{ t = 0; for (i = 1; i <= NF; i++) t = t * 60 + $i; print t }')
        total=$(awk -v a="$total" -v b="${secs:-0}" 'BEGIN { print a + b }')
    done
    echo "$total"
}

# Prints: mbps client_cores server_cores
measure() {
    local dir=$1 secs=$2 client_pid=$3 server_pid=$4
    local flag="--connect-timeout 5000" json c0 s0 c1 s1 mbps
    [ "$dir" = down ] && flag="$flag -R --rcv-timeout 10000"
    c0=$(cpu_secs "$client_pid")
    s0=$(cpu_secs "$server_pid")
    # shellcheck disable=SC2086
    if ! json=$(iperf3 -c 127.0.0.1 -p "$FRAME_PORT" -t "$secs" -J $flag); then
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
    local server=$1 client=${2:-groupn}
    start "$RUN/iperf3.log" iperf3 -s -p "$IPERF_PORT" --forceflush
    wait_port "$IPERF_PORT" "$LAST_PID"
    start_server "$server"
    start_client "$client"
}

smoke() {
    local server=$1 client=${2:-groupn}
    with_stack "$server" "$client"
    printf 'up\t%s\n' "$(measure up 5 "$CLIENT_PID" "$SERVER_PID")"
    printf 'down\t%s\n' "$(measure down 5 "$CLIENT_PID" "$SERVER_PID")"
    cleanup
}

frame() {
    local rounds=$1 secs=$2 first=${3:-1} round server dir
    mkdir -p "$RESULTS"
    for round in $(seq "$first" $((first + rounds - 1))); do
        for server in $(rotate "$SERVERS" "$round"); do
            with_stack "$server"
            for dir in $(directions "$round"); do
                printf '%s\t%s\t%s\t%s\n' "$round" "$server" "$dir" \
                    "$(measure "$dir" "$secs" "$CLIENT_PID" "$SERVER_PID")" |
                    tee -a "$RESULTS/frame.tsv"
            done
            cleanup
        done
    done
}

# Prints: mbps server_cores (the spike, plus the wgframe server process on the loopback hop)
measure_wg() {
    local dir=$1 secs=$2 s0 s1 mbps
    s0=$(cpu_secs "${HUB_PIDS[@]}")
    if ! mbps=$("$UDP_BENCH" "$dir" "$WG_NODE" "$WG_HUB" "$secs" "${UDP_MBPS:-0}"); then
        echo "stalled"
        return 0
    fi
    s1=$(cpu_secs "${HUB_PIDS[@]}")
    awk -v m="$mbps" -v s0="$s0" -v s1="$s1" -v t="$((secs + 1))" \
        'BEGIN { printf "%.0f\t%.2f\n", m, (s1 - s0) / t }'
}

wg() {
    local rounds=$1 secs=$2 first=${3:-1} round mode dir
    mkdir -p "$RESULTS"
    for round in $(seq "$first" $((first + rounds - 1))); do
        for mode in $(rotate "${WG_MODES:-loopback inprocess}" "$round"); do
            HUB_PIDS=()
            if [ "$mode" = loopback ]; then
                start "$RUN/wgframe-server.log" "$WGFRAME" server -tcp "127.0.0.1:$IPERF_PORT" \
                    -udp "$WG_HUB"
                wait_port "$IPERF_PORT" "$LAST_PID"
                HUB_PIDS+=("$LAST_PID")
                start_server "${WG_SERVER:-groupn}" loopback
            else
                start_server groupn "inprocess:$WG_HUB"
            fi
            HUB_PIDS+=("$SERVER_PID")
            start_client groupn
            start "$RUN/wgframe-client.log" "$WGFRAME" client -udp "$WG_NODE" \
                -tcp "127.0.0.1:$FRAME_PORT"
            sleep 0.5
            for dir in $(directions "$round"); do
                printf '%s\t%s\t%s\t%s\n' "$round" "$mode" "$dir" "$(measure_wg "$dir" "$secs")" |
                    tee -a "$RESULTS/wg.tsv"
            done
            cleanup
        done
    done
}

# Each round starts with a different entry, so none always runs first.
rotate() {
    echo "$1" | awk -v r="$2" '{ for (i = 0; i < NF; i++) printf "%s ", $((i + r - 1) % NF + 1) }'
}

directions() {
    if [ $(($1 % 2)) -eq 1 ]; then echo "up down"; else echo "down up"; fi
}

summary() {
    local file=$RESULTS/${1:-frame}.tsv
    if [ "${1:-frame}" = wg ]; then
        printf 'mode\tdir\truns\tmedian_mbps\tmin\tmax\tserver_cores\tcores_per_gbps\n'
    else
        printf 'server\tdir\truns\tmedian_mbps\tmin\tmax\tserver_cores\tcores_per_gbps\n'
    fi
    sort -k2,2 -k3,3 -k4,4n "$file" | awk -F'\t' -v wg="${1:-frame}" '
        function flush() {
            if (n == 0) return
            mid = (n % 2) ? v[(n + 1) / 2] : (v[n / 2] + v[n / 2 + 1]) / 2
            printf "%s\t%s\t%d\t%.0f\t%d\t%d\t%.2f\t%.2f\n",
                c, d, n, mid, v[1], v[n], sc / n, (sc / n) / (mid / 1000)
        }
        $2 != c || $3 != d { flush(); c = $2; d = $3; n = 0; sc = 0 }
        $4 == "stalled" { next }
        { v[++n] = $4; sc += (wg == "wg") ? $5 : $6 }
        END { flush() }'
}

[ $# -ge 1 ] || usage
case $1 in
keys) keys ;;
render) render ;;
interop) [ $# -eq 2 ] || usage; smoke groupn "$2" ;;
smoke) [ $# -eq 2 ] || usage; smoke "$2" ;;
frame) [ $# -ge 3 ] || usage; frame "$2" "$3" "${4:-1}" ;;
wg) [ $# -ge 3 ] || usage; wg "$2" "$3" "${4:-1}" ;;
summary) summary "${2:-frame}" ;;
*) usage ;;
esac

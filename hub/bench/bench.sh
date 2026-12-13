#!/usr/bin/env bash
# Loopback bench for M2.1: our transport client (`forward`) through one REALITY server, sing-box
# 1.14.4 or groupn-hub (built with the `bench` feature, so it reaches loopback sinks), to an
# iperf3 sink (`frame`) or to wgframe and a UDP sink (`wg`: the hub's in-process wgframe against
# sing-box's hop to a wgframe process). M0.2's method (spikes/reality-server/bench.sh), with a
# local TLS 1.3 target (a sing-box TLS inbound) in place of www.microsoft.com. Every process is
# started here and stopped here; keys are M0.2's throwaway bench keys, never printed.
set -euo pipefail
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
WORK=${GROUPN_BENCH_DIR:-$HOME/Files/groupn-v02-m2.1}
KEYS=${GROUPN_BENCH_KEYS:-$HOME/Files/groupn-m0.2/keys/bench.env}
RUN=$WORK/run
RESULTS=$WORK/results
SING_BOX=${SING_BOX:-$(command -v sing-box || echo /opt/homebrew/bin/sing-box)}
HUB=${HUB:-$REPO/target/release/groupn-hub}
FORWARD=${FORWARD:-$REPO/target/release/examples/forward}
UDP_BENCH=${UDP_BENCH:-$REPO/target/release/examples/udp_bench}
WGFRAME=${WGFRAME:-$REPO/target/release/wgframe}

NAME=www.microsoft.com
CLIENT_PORT=7000
FRAME_PORT=7001
IPERF_PORT=5201
SERVER_PORT=8443
TARGET_PORT=8444
# Not 51820/51821: a GrouPN node on the bench machine holds its own wgframe port.
WG_NODE=127.0.0.1:52821
WG_HUB=127.0.0.1:52820
SERVERS=${BENCH_SERVERS:-singbox hub}
PIDS=()

usage() {
    cat >&2 <<'EOF'
usage:
  bench.sh render                       configs and the target's certificate into $WORK/run
  bench.sh smoke SERVER                 5 s each way through SERVER (singbox, hub)
  bench.sh frame ROUNDS SECS [FIRST]    rounds over $BENCH_SERVERS to iperf3, frame.tsv
  bench.sh wg ROUNDS SECS [FIRST]       hub in-process against sing-box + wgframe, wg.tsv
  bench.sh summary [frame|wg]           medians per server and direction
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

render() {
    mkdir -p "$RUN"
    # shellcheck disable=SC1090
    . "$KEYS"
    local pair
    pair=$("$SING_BOX" generate tls-keypair "$NAME")
    printf '%s\n' "$pair" | awk '/BEGIN PRIVATE KEY/,/END PRIVATE KEY/' >"$RUN/target.key"
    printf '%s\n' "$pair" | awk '/BEGIN CERTIFICATE/,/END CERTIFICATE/' >"$RUN/target.crt"
    jq -n --arg crt "$RUN/target.crt" --arg key "$RUN/target.key" --arg name "$NAME" \
        --argjson port "$TARGET_PORT" --arg uuid "$VLESS_UUID" '{
        log: {level: "warn"},
        inbounds: [{type: "vless", listen: "127.0.0.1", listen_port: $port,
            users: [{uuid: $uuid}],
            tls: {enabled: true, server_name: $name, certificate_path: $crt, key_path: $key}}]
        }' >"$RUN/target.json"
    jq -n --arg key "$REALITY_PRIVATE_KEY" --arg sid "$SHORT_ID" --arg uuid "$VLESS_UUID" \
        --arg name "$NAME" --argjson port "$SERVER_PORT" --argjson target "$TARGET_PORT" '{
        log: {level: "warn"},
        inbounds: [{type: "vless", listen: "127.0.0.1", listen_port: $port,
            users: [{name: "bench", uuid: $uuid, flow: "xtls-rprx-vision"}],
            tls: {enabled: true, server_name: $name, reality: {enabled: true,
                handshake: {server: "127.0.0.1", server_port: $target},
                private_key: $key, short_id: [$sid]}}}],
        outbounds: [{type: "direct"}]
        }' >"$RUN/singbox-server.json"
    jq -n --arg key "$REALITY_PRIVATE_KEY" --arg sid "$SHORT_ID" --arg uuid "$VLESS_UUID" \
        --arg name "$NAME" --arg listen "127.0.0.1:$SERVER_PORT" --arg wg "$WG_HUB" \
        --argjson target "$TARGET_PORT" '{
        listen: $listen, server_name: $name, target: {host: "127.0.0.1", port: $target},
        private_key: $key, short_ids: [$sid], wireguard: $wg,
        users: [{name: "bench", uuid: $uuid}]
        }' >"$RUN/hub.json"
    "$SING_BOX" check -c "$RUN/target.json"
    "$SING_BOX" check -c "$RUN/singbox-server.json"
    "$HUB" check --config "$RUN/hub.json"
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

# The client reads its settings from the environment, so no key is on a command line.
run_forward() {
    # shellcheck disable=SC1090
    . "$KEYS"
    export GROUPN_SERVER=127.0.0.1:$SERVER_PORT GROUPN_UUID=$VLESS_UUID \
        GROUPN_SERVER_NAME=$NAME GROUPN_PUBLIC_KEY=$REALITY_PUBLIC_KEY \
        GROUPN_SHORT_ID=$SHORT_ID GROUPN_TARGET=$1
    exec "$FORWARD" "127.0.0.1:$CLIENT_PORT" reality
}

start_target() {
    start "$RUN/target.log" "$SING_BOX" run -c "$RUN/target.json"
    wait_port "$TARGET_PORT" "$LAST_PID"
}

start_server() {
    case $1 in
    singbox) start "$RUN/server-singbox.log" "$SING_BOX" run -c "$RUN/singbox-server.json" ;;
    hub) start "$RUN/server-hub.log" "$HUB" run --config "$RUN/hub.json" ;;
    *) usage ;;
    esac
    SERVER_PID=$LAST_PID
    wait_port "$SERVER_PORT" "$SERVER_PID"
}

start_client() {
    start "$RUN/client.log" run_forward "$1"
    CLIENT_PID=$LAST_PID
    wait_port "$CLIENT_PORT" "$CLIENT_PID"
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
    if ! json=$(iperf3 -c 127.0.0.1 -p "$CLIENT_PORT" -t "$secs" -J $flag); then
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
    start "$RUN/iperf3.log" iperf3 -s -p "$IPERF_PORT" --forceflush
    wait_port "$IPERF_PORT" "$LAST_PID"
    start_target
    start_server "$1"
    start_client "127.0.0.1:$IPERF_PORT"
}

smoke() {
    with_stack "$1"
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

# Prints: mbps server_cores (the server, plus the wgframe process on sing-box's hop)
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
    local rounds=$1 secs=$2 first=${3:-1} round server dir
    mkdir -p "$RESULTS"
    for round in $(seq "$first" $((first + rounds - 1))); do
        for server in $(rotate "$SERVERS" "$round"); do
            HUB_PIDS=()
            start_target
            if [ "$server" = singbox ]; then
                start "$RUN/wgframe-server.log" "$WGFRAME" server -tcp "127.0.0.1:$FRAME_PORT" \
                    -udp "$WG_HUB"
                wait_port "$FRAME_PORT" "$LAST_PID"
                HUB_PIDS+=("$LAST_PID")
            fi
            start_server "$server"
            HUB_PIDS+=("$SERVER_PID")
            start_client "127.0.0.1:$FRAME_PORT"
            start "$RUN/wgframe-client.log" "$WGFRAME" client -udp "$WG_NODE" \
                -tcp "127.0.0.1:$CLIENT_PORT"
            sleep 0.5
            for dir in $(directions "$round"); do
                printf '%s\t%s\t%s\t%s\n' "$round" "$server" "$dir" \
                    "$(measure_wg "$dir" "$secs")" | tee -a "$RESULTS/wg.tsv"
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
    local kind=${1:-frame}
    printf 'server\tdir\truns\tmedian_mbps\tmin\tmax\tserver_cores\tcores_per_gbps\n'
    sort -k2,2 -k3,3 -k4,4n "$RESULTS/$kind.tsv" | awk -F'\t' -v kind="$kind" '
        function flush() {
            if (n == 0) return
            mid = (n % 2) ? v[(n + 1) / 2] : (v[n / 2] + v[n / 2 + 1]) / 2
            printf "%s\t%s\t%d\t%.0f\t%d\t%d\t%.2f\t%.2f\n",
                c, d, n, mid, v[1], v[n], sc / n, (sc / n) / (mid / 1000)
        }
        $2 != c || $3 != d { flush(); c = $2; d = $3; n = 0; sc = 0 }
        $4 == "stalled" { next }
        { v[++n] = $4; sc += (kind == "wg") ? $5 : $6 }
        END { flush() }'
}

[ $# -ge 1 ] || usage
case $1 in
render) render ;;
smoke) [ $# -eq 2 ] || usage; smoke "$2" ;;
frame) [ $# -ge 3 ] || usage; frame "$2" "$3" "${4:-1}" ;;
wg) [ $# -ge 3 ] || usage; wg "$2" "$3" "${4:-1}" ;;
summary) summary "${2:-frame}" ;;
*) usage ;;
esac

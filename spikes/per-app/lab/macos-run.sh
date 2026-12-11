#!/usr/bin/env bash
# M0.3 on royalmac, run by Mehran with sudo. The tap opens its own utun (198.19.200.1/30, beside
# the live agent's) and routes only the far side's /32 into it; nothing else changes. A trap
# removes that route if the tap could not, and the routing table must match the one before.
#
#   sudo FAR=<far side address> spikes/per-app/lab/macos-run.sh lookups     (about 3 minutes)
#   sudo FAR=<far side address> spikes/per-app/lab/macos-run.sh browsers    (under a minute)
#   sudo FAR=<far side address> spikes/per-app/lab/macos-run.sh throughput  (about 2 minutes)
#
# lookups: the lookup cost as root (bench), then for pcblist and libproc in turn the tap with
# gentle, burst and fire-and-forget flows from Mehran's user. browsers: Safari, Chrome and curl
# fetching a page from the far side while the tap names their sockets' owners.
set -euo pipefail

FAR=${FAR:?set FAR to the far side address}
[ "$(id -u)" = 0 ] || { echo "run with sudo" >&2; exit 1; }
USER_NAME=${SUDO_USER:?run with sudo from your own account}
REPO=$(cd "$(dirname "$0")/../../.." && pwd)
SPIKE=${SPIKE:-$REPO/target/release/per-app-spike}
OUT=/Users/$USER_NAME/Files/groupn-m0.3/results/macos
mkdir -p "$OUT"

say() { printf '== %s %s\n' "$(date +%T)" "$*" | tee -a "$OUT/run.txt"; }
as_user() { sudo -u "$USER_NAME" "$@"; }
# Routes set by someone, without the ARP and cloned host entries that come and go by themselves.
routes() { netstat -rn -f inet | awk 'NR > 4 && $3 !~ /[LW]/ { print $1, $2, $3, $4 }' | sort; }

routes > "$OUT/routes-before.txt"

finish() {
    pkill -f "^$SPIKE tap" 2>/dev/null || true
    sleep 1
    route -n delete -host "$FAR" >/dev/null 2>&1 || true
    routes > "$OUT/routes-after.txt"
    if diff "$OUT/routes-before.txt" "$OUT/routes-after.txt" >/dev/null; then
        say "routing table equal to the one before"
    else
        say "routing table differs from the one before:"
        diff "$OUT/routes-before.txt" "$OUT/routes-after.txt" | tee -a "$OUT/run.txt"
    fi
    chown -R "$USER_NAME" "$OUT"
}
trap finish EXIT

tap_start() {
    "$SPIKE" tap --lookup "$2" --routes "$FAR/32" --seconds "$3" --out "$OUT/$1.csv" \
        > "$OUT/$1.log" 2>&1 &
    sleep 3
    say "$(route -n get "$FAR" | awk '/interface/ { print "route to the far side: " $2 }')"
}

tap_end() {
    while pgrep -f "^$SPIKE tap" >/dev/null; do sleep 1; done
    grep -v INFO "$OUT/$1.log" | cut -c1-220 | tee -a "$OUT/run.txt"
}

flows() { as_user "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 "$@" | tee -a "$OUT/run.txt"; }

case ${1:-} in
lookups)
    for method in pcblist libproc; do
        say "bench $method as root"
        "$SPIKE" bench --lookup "$method" --rounds 200 2>&1 | cut -c1-220 | tee -a "$OUT/run.txt"
    done
    for method in pcblist libproc; do
        say "tap with $method"
        tap_start "flows-$method" "$method" 50
        # No DNS class: the far side's port 53 is systemd-resolved's.
        flows --count 300 --gap-ms 20 --only tcp,udp
        flows --count 1000 --threads 16 --gap-ms 1 --only tcp
        flows --count 1000 --threads 8 --gap-ms 0 --fire 1 --only udp
        tap_end "flows-$method"
    done
    ;;
browsers)
    # libproc names the process holding each socket's descriptor; pcblist's last pid proved
    # unreliable (the tap's own pid after it wrote the reply into the utun).
    say "browsers and curl, tap with libproc"
    tap_start browsers-libproc libproc 45
    as_user open -a Safari "http://$FAR:8080/?safari-$RANDOM"
    sleep 12
    if [ -d "/Applications/Google Chrome.app" ]; then
        as_user open -a "Google Chrome" "http://$FAR:8080/?chrome-$RANDOM"
        sleep 12
    fi
    as_user curl -s -o /dev/null -w 'curl %{http_code}\n' "http://$FAR:8080/?curl" | tee -a "$OUT/run.txt"
    tap_end browsers-libproc
    ;;
throughput)
    for round in 1 2; do
        for dir in up down; do
            say "physical $round $dir: $(as_user "$SPIKE" blast --target "$FAR:47003" --dir "$dir" --seconds 12)"
            tap_start "tp-$round-$dir" pcblist 17
            tap=$(pgrep -f "^$SPIKE tap")
            before=$(ps -o time= -p "$tap" | tr -d ' ')
            result=$(as_user "$SPIKE" blast --target "$FAR:47003" --dir "$dir" --seconds 12)
            say "tap $round $dir: $result; tap cpu $before -> $(ps -o time= -p "$tap" | tr -d ' ')"
            tap_end "tp-$round-$dir"
        done
    done
    ;;
*)
    echo "usage: sudo FAR=<address> $0 lookups|browsers|throughput" >&2
    exit 2
    ;;
esac

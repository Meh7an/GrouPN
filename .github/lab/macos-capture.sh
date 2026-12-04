#!/bin/bash
# M2.5's runs that move the default route (internet and full), on a disposable macOS runner:
# with no real server, every flow and name fails closed, so they would cut a working Mac off.
# Run as root from the repository root after the console and wireguard-go are built:
#   sudo bash .github/lab/macos-capture.sh <wireguard-go>
# Keys are random per run and never printed. Output goes to target/macos-lab/.
set -u

wggo="$1"
console="$PWD/target/debug/examples/console"
out="$PWD/target/macos-lab"
cmds="$out/cmds"
profile="$out/lab-profile.json"
key="State:/Network/Service/groupn-router/DNS"

if [ "$(id -u)" != 0 ]; then echo "run as root"; exit 1; fi
mkdir -p "$cmds"
: > "$out/snapshots.txt"

url_key() { openssl rand -base64 32 | tr '+/' '-_' | tr -d '='; }
umask 077
cat > "$profile" <<EOF
{
  "peer": { "name": "lab", "kind": "node", "host": 200, "subnets": [] },
  "wg_private_key": "$(openssl rand -base64 32)",
  "vless_uuid": "$(uuidgen | tr 'A-Z' 'a-z')",
  "server": {
    "address": "203.0.113.10",
    "reality_sni": "example.com",
    "reality_public_key": "$(url_key)",
    "short_id": "$(openssl rand -hex 8)",
    "wg_public_key": "$(openssl rand -base64 32)"
  },
  "cdn": null,
  "lan_routes": ["10.66.0.0/24", "192.168.240.0/24"],
  "app_hosts": [30],
  "node_mtu": 60000,
  "app_mtu": 9000
}
EOF
umask 022
printf 'connect internet\nwait 25\nstatus\ndisconnect\nquit\n' > "$cmds/c1.txt"
printf 'connect full\nwait 120\nquit\n' > "$cmds/c2.txt"
printf 'quit\n' > "$cmds/quit.txt"

state() {
    netstat -rn -f inet | grep -E '^(0/1|128\.0/1|203\.0\.113\.10|10\.66|198\.18|198\.19)' \
        | awk '{print $1, $3, $4}'
    netstat -rn -f inet | awk '$1 == "default" && $3 ~ /I/ {print "scoped default", $2, $4}'
    netstat -rn -f inet6 | grep -E '^(::/1|8000::/1|fd5e)' | awk '{print $1, $4}'
    echo "utuns with our addresses: $(ifconfig -a | awk '/^[a-z]/{i=$1} /inet (10\.66\.0\.200|198\.19\.0\.1) /{print i}' | tr '\n' ' ')"
    echo "groupn dir: $(ls /var/run/groupn 2>/dev/null | tr '\n' ' ')"
    echo "wireguard-go: $(pgrep -x wireguard-go | tr '\n' ' ')"
    echo "dns key: $(printf 'show %s\n' "$key" | scutil | head -1)"
}

snap() {
    {
        echo "== $1 $(date +%T)"
        state
        echo "-- 1.1.1.1 goes via $(route -n get 1.1.1.1 | awk '/interface:/{print $2}')"
        echo "-- 203.0.113.10 goes via $(route -n get 203.0.113.10 | awk '/interface:/{print $2}')"
        for server in $(scutil --dns | awk '/nameserver\[[0-9]+\]/{print $3}' | sort -u); do
            echo "-- resolver $server goes via $(route -n get "$server" 2>/dev/null | awk '/interface:/{print $2}')"
        done
    } >> "$out/snapshots.txt" 2>&1
}

probe() {
    {
        echo "== $1 probes"
        scutil --dns | grep -B2 -A4 'nameserver\[0\] : 198\.19\.0\.2' | head -16
        echo "-- system resolver:"
        dscacheutil -q host -a name example.org
        echo "-- dig to the physical resolver:"
        dig +time=2 +tries=1 example.org A | grep -E 'status:|^example\.org|timed out|SERVER'
        curl -sS -o /dev/null -w 'https %{http_code}\n' --max-time 5 https://example.org
    } >> "$out/snapshots.txt" 2>&1
}

start() {
    "$console" --profile "$profile" --wireguard-go "$wggo" --max-secs 200 \
        < "$cmds/$1.txt" > "$out/$1.out" 2> "$out/$1.log" &
    pid=$!
}

state > "$out/baseline.txt"
snap baseline

echo "C1: internet up with the exit down, then down"
start c1
sleep 12; snap "c1 up"; probe "c1"
wait "$pid"; snap "c1 after quit"

echo "C2: full up, kill -9, then a start sweeps"
start c2
sleep 12; snap "c2 up"; probe "c2"
kill -9 "$pid"; sleep 2; snap "c2 after kill"
start quit; wait "$pid"; snap "c2 after the sweep"

state > "$out/final.txt"
rm -f "$profile"
failed=0
if grep -q '^-- 203\.0\.113\.10 goes via utun' "$out/snapshots.txt"; then
    echo "the exit's address went into a utun"; failed=1
fi
if diff "$out/baseline.txt" "$out/final.txt" > "$out/diff.txt"; then
    echo "nothing left: the same as the baseline"
else
    echo "differs from the baseline:"; cat "$out/diff.txt"; failed=1
fi
exit "$failed"

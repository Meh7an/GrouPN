#!/usr/bin/env bash
# M0.3 re-origination cost on Windows, driven from royalmac through prlctl: one TCP stream from
# the "Windows 11" VM to royalmac's `echo --blast` port, through the tap (Wintun, the router,
# its direct socket) and on the physical path, each way. The tap runs as SYSTEM, the blast as
# the VM's user.
#
# Windows kept sending new connections to an address it had just used on the physical path
# out that path, past a /32 route into Wintun (destination cache flush or not), so every tap
# blast runs first, in one tap session, after a probe connection is seen leaving from the TUN's
# address; the physical blasts follow.
#
#   FAR=<royalmac LAN address> windows-throughput.sh [rounds] [seconds]
set -euo pipefail

VM=${VM:-Windows 11}
FAR=${FAR:?set FAR to royalmac LAN address}
ROUNDS=${1:-3}
SECONDS_EACH=${2:-30}
SPIKE='C:\Users\mehran\groupn-m0.3\target\release\per-app-spike.exe'
OUT='C:\Users\mehran\groupn-m0.3'
TUN_ADDRESS=198.19.200.1

as_user() { prlctl exec "$VM" --current-user cmd /c "$1"; }
blast() { as_user "$SPIKE blast --target $FAR:47003 --dir $1 --seconds $SECONDS_EACH"; }
# Read when the tap is the only spike process running.
tap_cpu() {
    prlctl exec "$VM" powershell -NoProfile -Command \
        "[math]::Round((Get-Process per-app-spike | Measure-Object CPU -Sum).Sum, 1)"
}
route_in_tun() {
    prlctl exec "$VM" powershell -NoProfile -Command \
        "(Find-NetRoute -RemoteIPAddress $FAR | Select-Object -First 1).InterfaceAlias" 2>/dev/null | grep -q 'GrouPN Router'
}
# One short connection; its TIME_WAIT entry shows the source address Windows picked.
probe_in_tun() {
    as_user "$SPIKE flows --target $FAR --tcp 47001 --udp 47002 --count 1 --gap-ms 0 --only tcp" >/dev/null
    prlctl exec "$VM" cmd /c "netstat -an -p tcp" | grep -q "$TUN_ADDRESS:[0-9]* *$FAR:47001"
}

tap_seconds=$((ROUNDS * 2 * (SECONDS_EACH + 10) + 400))
prlctl exec "$VM" cmd /c "del /q $OUT\\stop 2>nul & $SPIKE tap --routes $FAR/32 --seconds $tap_seconds --stop-file $OUT\\stop --out $OUT\\tp.csv" >/dev/null 2>&1 &
tap=$!
until route_in_tun; do sleep 1; done
waited=0
until probe_in_tun; do
    [ "$waited" -lt 360 ] || { echo "connections never took the TUN; giving up" >&2; exit 1; }
    sleep 10
    waited=$((waited + 10))
done
echo "new connections take the TUN (after ${waited} s)"
for round in $(seq 1 "$ROUNDS"); do
    for dir in up down; do
        before=$(tap_cpu)
        result=$(blast "$dir")
        printf 'tap %s %s: %s; tap cpu seconds %s -> %s\n' "$round" "$dir" "$result" "$before" "$(tap_cpu)"
    done
done
prlctl exec "$VM" cmd /c "echo stop> $OUT\\stop"
wait "$tap" || true
until ! route_in_tun; do sleep 1; done
for round in $(seq 1 "$ROUNDS"); do
    for dir in up down; do
        printf 'physical %s %s: %s\n' "$round" "$dir" "$(blast "$dir")"
    done
done

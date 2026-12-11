#!/usr/bin/env bash
# M0.3 Linux per-app lab, run as the VM's user (sudo for the root steps). The tap routes the far
# side's /32 into its TUN, standing in for a profile that captures everything; a *never via VPN*
# cgroup's sockets are marked by nftables and `ip rule` sends them past the TUN.
#
#   FAR=<echo address> linux-cgroup.sh <test>
#   tests: launch never move reload-split reload-atomic recreate userslice | teardown
#
# Undo by hand: sudo nft delete table inet groupn_spike; sudo nft delete table inet
# groupn_spike_user; sudo ip rule del priority 4752; sudo ip route flush table 4752;
# sudo rmdir /sys/fs/cgroup/groupn-never (once empty).
set -euo pipefail

SPIKE=${SPIKE:-/tmp/per-app-spike}
FAR=${FAR:?set FAR to the far side address}
LAB=$(cd "$(dirname "$0")" && pwd)
CG=/sys/fs/cgroup/groupn-never
MARK=0x0067726e
TABLE=4752
GATEWAY=$(ip -4 route show default | awk '{ print $3; exit }')
LINK=$(ip -4 route show default | awk '{ print $5; exit }')
OUT=${OUT:-/tmp/m03}
mkdir -p "$OUT"

say() { printf '== %s %s\n' "$(date +%T.%3N)" "$*"; }

tap_start() {
    sudo sh -c "nohup $SPIKE tap --routes $FAR/32 --seconds $2 --out $OUT/$1.csv > $OUT/$1.log 2>&1 &"
    sleep 3
}

tap_end() {
    while pgrep -f "^$SPIKE tap" >/dev/null; do sleep 1; done
    grep -v INFO "$OUT/$1.log" | cut -c1-220
}

flows() { "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 "$@"; }
blast() { "$SPIKE" blast --target "$FAR:47003" --dir up "$@"; }

# Starts "$@" as this user, moved into the cgroup before it execs: what a launcher asking the
# agent to place it would do. Prints the pid.
launch_in_cgroup() {
    sh -c 'sleep 1; exec "$@"' launcher "$@" &
    local pid=$!
    echo "$pid" | sudo tee "$CG/cgroup.procs" >/dev/null
    say "launched pid $pid into $(sed 's/^0:://' "/proc/$pid/cgroup")"
    LAUNCHED=$pid
}

cgroup_up() {
    [ -d "$CG" ] || sudo mkdir "$CG"
    say "cgroup $CG id $(stat -c %i "$CG")"
}

rules_up() {
    sudo nft -f "$LAB/never-reload.nft"
    sudo ip route replace default via "$GATEWAY" dev "$LINK" table "$TABLE"
    sudo ip rule show | grep -q "lookup $TABLE" ||
        sudo ip rule add fwmark "$MARK" lookup "$TABLE" priority "$TABLE"
    say "rules up: $(sudo nft list table inet groupn_spike | grep -c cgroupv2) nft rule, ip rule $(ip rule show | grep "lookup $TABLE")"
}

teardown() {
    sudo nft delete table inet groupn_spike 2>/dev/null || true
    sudo nft delete table inet groupn_spike_user 2>/dev/null || true
    sudo ip rule del priority "$TABLE" 2>/dev/null || true
    sudo ip route flush table "$TABLE" 2>/dev/null || true
    [ -d "$CG" ] && sudo rmdir "$CG" 2>/dev/null || true
    say "teardown: nft $(sudo nft list tables | grep -c groupn_spike) tables, ip rules $(ip rule show | grep -c "lookup $TABLE"), cgroup $([ -d "$CG" ] && echo left || echo gone)"
}

case ${1:-} in
launch)
    # The lookup half: no rules, so the cgroup's flows reach the TUN and the tap names the cgroup.
    cgroup_up
    tap_start launch 25
    launch_in_cgroup "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20
    wait "$LAUNCHED"
    tap_end launch
    ;;
never)
    cgroup_up
    rules_up
    tap_start never 30
    say "outside the cgroup:"
    flows --count 100 --gap-ms 20 --only tcp,udp
    say "inside the cgroup:"
    launch_in_cgroup "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20 --only tcp,udp
    wait "$LAUNCHED"
    tap_end never
    ;;
move)
    # A running app moved into the cgroup: new sockets follow, open ones keep their cgroup.
    cgroup_up
    rules_up
    tap_start move 45
    "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 400 --gap-ms 50 --only tcp &
    local_flows=$!
    "$SPIKE" blast --target "$FAR:47003" --dir up --seconds 20 &
    local_blast=$!
    sleep 8
    echo "$local_flows" | sudo tee "$CG/cgroup.procs" >/dev/null
    echo "$local_blast" | sudo tee "$CG/cgroup.procs" >/dev/null
    say "moved flows $local_flows and blast $local_blast"
    ss -tn --cgroup dst "$FAR" | grep 47003 || true
    wait "$local_flows" "$local_blast"
    tap_end move
    ;;
reload-split | reload-atomic)
    # A never-app's held stream while the rule is replaced.
    cgroup_up
    rules_up
    tap_start "$1" 35
    launch_in_cgroup "$SPIKE" blast --target "$FAR:47003" --dir up --seconds 20
    sleep 6
    if [ "$1" = reload-split ]; then
        sudo nft delete table inet groupn_spike
        sleep 0.5
        sudo nft -f "$LAB/never.nft"
    else
        sudo nft -f "$LAB/never-reload.nft"
    fi
    say "reloaded ($1)"
    wait "$LAUNCHED" && say "blast survived" || say "blast failed"
    tap_end "$1"
    ;;
recreate)
    # The cgroup removed and made again under a loaded rule.
    cgroup_up
    rules_up
    sudo rmdir "$CG"
    sudo mkdir "$CG"
    say "cgroup made again, id $(stat -c %i "$CG")"
    tap_start recreate 25
    launch_in_cgroup "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20 --only tcp
    wait "$LAUNCHED"
    tap_end recreate
    say "reloading the rule picks up the new id:"
    sudo nft -f "$LAB/never-reload.nft"
    tap_start recreate-reloaded 25
    launch_in_cgroup "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20 --only tcp
    wait "$LAUNCHED"
    tap_end recreate-reloaded
    ;;
userslice)
    rules_up
    sudo nft delete table inet groupn_spike
    systemd-run --user --quiet --slice=groupn-never.slice --unit=groupn-hold sleep 120
    slice=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/groupn.slice/groupn-never.slice
    say "slice id $(stat -c %i "$slice")"
    sudo nft -f "$LAB/never-user.nft"
    tap_start userslice 30
    systemd-run --user --quiet --scope --slice=groupn-never.slice \
        "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20 --only tcp
    tap_end userslice
    systemctl --user stop groupn-hold.service
    sleep 1
    say "slice after its last unit stopped: $([ -d "$slice" ] && echo "kept, id $(stat -c %i "$slice")" || echo gone)"
    tap_start userslice-again 30
    systemd-run --user --quiet --scope --slice=groupn-never.slice \
        "$SPIKE" flows --target "$FAR" --tcp 47001 --udp 47002 --count 100 --gap-ms 20 --only tcp
    say "slice id now $(stat -c %i "$slice" 2>/dev/null || echo none)"
    tap_end userslice-again
    ;;
teardown)
    teardown
    ;;
*)
    echo "usage: FAR=<address> $0 launch|never|move|reload-split|reload-atomic|recreate|userslice|teardown" >&2
    exit 2
    ;;
esac

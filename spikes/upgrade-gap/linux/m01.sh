#!/usr/bin/env bash
# M0.1 helper on a Linux test device (Ubuntu or Fedora VM), run with sudo from groupn-m0.1/.
# Every line it prints starts with a UTC stamp.
#   m01.sh install <pkg>...          apt or dnf install of local packages, timed, then Connected
#   m01.sh restart                   systemctl restart, timed, then Connected
#   m01.sh stop-start <seconds>      stop, wait, start, then Connected
#   m01.sh start-probe | stop-probe  the echo server the hub watches over the overlay
#   m01.sh state                     package, unit, links, connection
#   m01.sh events <since-utc>        the unit's journal after a time
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
UNIT=groupn-agent.service

stamp() {
    echo "$(date -u +%FT%T.%3NZ) $*"
}

connection() {
    groupn status 2>/dev/null | awk '$1 == "connection" { $1 = ""; print substr($0, 2); exit }'
}

wait_connected() {
    local deadline=$((SECONDS + $1)) state
    while [ "$SECONDS" -lt "$deadline" ]; do
        state=$(connection || true)
        case "$state" in
        connected*)
            stamp "connected ($state)"
            return
            ;;
        esac
        sleep 1
    done
    stamp "not connected after $1s: $(connection || true)"
}

install() {
    stamp "before: $(connection || true)"
    if command -v apt-get >/dev/null; then
        stamp "apt-get install $*"
        apt-get install -y -q --allow-downgrades "$@" >"$HERE/apt.log" 2>&1 || stamp "apt exit $?"
    else
        stamp "dnf install $*"
        dnf install -y -q --allowerasing "$@" >"$HERE/dnf.log" 2>&1 || stamp "dnf exit $?"
    fi
    stamp "installed; unit $(systemctl is-active "$UNIT" || true)"
    wait_connected 60
}

case "${1:-}" in
install)
    shift
    install "$@"
    ;;
restart)
    stamp restart
    systemctl restart "$UNIT"
    stamp "unit $(systemctl is-active "$UNIT" || true)"
    wait_connected 60
    ;;
stop-start)
    stamp stop
    systemctl stop "$UNIT"
    stamp "stopped; waiting ${2:?seconds}s"
    sleep "$2"
    stamp start
    systemctl start "$UNIT"
    wait_connected 60
    ;;
start-probe)
    nohup "$HERE/upgrade-probe" serve 0.0.0.0:7070 >"$HERE/probe.log" 2>&1 </dev/null &
    echo $! >"$HERE/probe.pid"
    stamp "probe started, pid $!"
    ;;
stop-probe)
    if [ -f "$HERE/probe.pid" ] && ps -p "$(cat "$HERE/probe.pid")" -o command= | grep -q upgrade-probe; then
        kill "$(cat "$HERE/probe.pid")"
        stamp "probe stopped"
    fi
    rm -f "$HERE/probe.pid"
    ;;
state)
    stamp "package $(dpkg-query -W -f '${Version}' groupn 2>/dev/null || rpm -q groupn)"
    stamp "unit $(systemctl is-active "$UNIT" || true), since $(systemctl show -p ActiveEnterTimestamp --value "$UNIT")"
    ip -brief link | awk '$1 ~ /^(wg|groupn|tun)/ { print "link", $1, $2 }' | while read -r line; do stamp "$line"; done
    stamp "connection: $(connection || true)"
    ;;
events)
    journalctl -u "$UNIT" --since "${2:?since}" -o short-iso-precise --no-pager \
        | grep -viE 'api|hash|token|secret|uuid'
    ;;
*) sed -n 2,10p "$0" ;;
esac

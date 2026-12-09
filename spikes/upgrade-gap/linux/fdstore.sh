#!/usr/bin/env bash
# M0.1 fdstore check on a Linux test VM, run as root from groupn-m0.1/ (fdstore-tun beside it).
# A runtime unit (/run/systemd/system/m01-fdstore.service, removed at the end) runs
# fdstore-tun; a 100 Hz ping -D into its TUN runs across each case.
#   fdstore.sh restart                 systemctl restart (FileDescriptorStorePreserve default)
#   fdstore.sh stop-start [preserve]   stop, 1 s, start; "preserve" sets FileDescriptorStorePreserve=yes
#   fdstore.sh clean
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
UNIT=m01-fdstore.service
UNIT_FILE=/run/systemd/system/$UNIT
LINK=m01tun0

stamp() {
    echo "$(date -u +%FT%T.%3NZ) $*"
}

write_unit() {
    {
        printf '[Unit]\nDescription=M0.1 fdstore spike\n\n[Service]\nType=notify\n'
        printf 'NotifyAccess=main\nExecStart=%s/fdstore-tun\nFileDescriptorStoreMax=1\n' "$HERE"
        # Left out, systemd keeps the store across a restart and drops it on a stop.
        if [ "$1" != default ]; then
            printf 'FileDescriptorStorePreserve=%s\n' "$1"
        fi
    } >"$UNIT_FILE"
    systemctl daemon-reload
}

ifindex() {
    ip -o link show "$LINK" 2>/dev/null | awk -F: '{ print $1 }' || true
}

begin() {
    write_unit "$1"
    systemctl start "$UNIT"
    stamp "started, $LINK ifindex $(ifindex)"
    ping -D -O -i 0.01 -w 6 198.18.99.2 >"$HERE/fdstore-$2.ping" 2>&1 &
    PING=$!
    sleep 2
}

finish() {
    wait "$PING" || true
    stamp "after: $LINK ifindex $(ifindex), unit $(systemctl is-active "$UNIT" || true)"
    local lost max
    lost=$(grep -c 'no answer yet' "$HERE/fdstore-$1.ping" || true)
    max=$(grep -o 'time=[0-9.]*' "$HERE/fdstore-$1.ping" | cut -d= -f2 | sort -n | tail -1)
    stamp "ping: $(tail -2 "$HERE/fdstore-$1.ping" | head -1); no answer $lost; slowest ${max:-none} ms"
    journalctl -u "$UNIT" --since "-12s" -o short-iso-precise --no-pager | grep fdstore-tun || true
}

case "${1:-}" in
restart)
    begin default restart
    stamp "systemctl restart"
    systemctl restart "$UNIT"
    stamp "restarted"
    finish restart
    ;;
stop-start)
    preserve=no
    [ "${2:-}" = preserve ] && preserve=yes
    begin "$preserve" "stop-start-$preserve"
    stamp "systemctl stop"
    systemctl stop "$UNIT"
    stamp "stopped, $LINK ifindex $(ifindex)"
    sleep 1
    systemctl start "$UNIT"
    stamp "started again"
    finish "stop-start-$preserve"
    ;;
clean)
    systemctl stop "$UNIT" 2>/dev/null || true
    rm -f "$UNIT_FILE"
    systemctl daemon-reload
    ip link del "$LINK" 2>/dev/null || true
    stamp "cleaned"
    ;;
*) sed -n 2,8p "$0" ;;
esac

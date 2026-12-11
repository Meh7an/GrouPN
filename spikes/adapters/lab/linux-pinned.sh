#!/usr/bin/env bash
# M0.4 lab on royalmac: the pinned service on "GrouPN Linux" against the M0.1 lab hub.
#   linux-pinned.sh <name>
# The hub serves the probe on 10.66.0.1:7070. The device runs `adapter-spike run` with
# WireGuard's routes stripped and `pin 10.66.0.1 7070`, holds a probe session to the pin while
# the profile goes internet, off, internet, then the pin is withdrawn. Routes, reachability of
# the pinned port and of another port (22) are read at each step. Logs land in $RESULTS/<name>.*.
set -euo pipefail

NAME=${1:?run name}
DEVICE=10.211.55.5
HUB=10.211.55.6
SERVICE=10.66.0.1
SSH_DIR=${SSH_DIR:?set SSH_DIR to the folder of the SSH masters}
RESULTS=${RESULTS:?set RESULTS to the results folder}

device() { ssh -o ControlPath="$SSH_DIR/ssh-$DEVICE" "mehran@$DEVICE" "$@"; }
hub() { ssh -o ControlPath="$SSH_DIR/ssh-$HUB" "mehran@$HUB" "$@"; }
mark() { printf '%s %s\n' "$(date -u +%FT%TZ)" "$1" | tee -a "$RESULTS/$NAME.host"; }
control() { device "printf '$1' > m04/control"; mark "control: $1"; }
look() {
    device "echo '-- $1'; ip route get $SERVICE | head -1; ip route | grep -E '10\.66|groupn' || true; \
        for port in 7070 22; do printf 'tcp %s: ' \$port; \
        nc -z -w 3 $SERVICE \$port 2>/dev/null && echo open || echo closed; done" \
        | tee -a "$RESULTS/$NAME.checks"
}

: >"$RESULTS/$NAME.host"
: >"$RESULTS/$NAME.checks"
hub "ss -ltn | grep -q ':7070 ' || (cd groupn-m0.1/hub && setsid nohup ./upgrade-probe \
    serve 0.0.0.0:7070 > run/serve-7070.log 2>&1 < /dev/null &); \
    sudo firewall-cmd --quiet --add-port=7070/tcp --add-port=7070/udp"
control 'profile internet\npin 10.66.0.1 7070\n'
device "cd m04 && rm -f stop && (sudo nohup ./adapter-spike run --bundle lab-ubuntu.groupn \
    --control control --routes strip --nudge yes --probe-secs 5 --seconds 240 --stop-file stop \
    > $NAME.log 2>&1 < /dev/null &)"
mark "spike started"
for _ in $(seq 30); do
    if device "grep -q 'wgframe::client: connected' m04/$NAME.log"; then
        break
    fi
    sleep 1
done
mark "overlay connected"
sleep 2
look "internet, pinned"
device "cd m04 && (nohup ./upgrade-probe watch $SERVICE:7070 --interval-ms 50 --secs 90 \
    > $NAME.probe 2>&1 < /dev/null &)"
hub "ss -tn state established '( sport = :7070 )' | tail -n +2 | awk '{print \"hub sees\", \$4}'" \
    | tee -a "$RESULTS/$NAME.checks"
sleep 15
control 'profile off\npin 10.66.0.1 7070\n'
sleep 3
look "off, pinned"
sleep 12
control 'profile internet\npin 10.66.0.1 7070\n'
sleep 3
look "internet again, pinned"
sleep 12
control 'profile internet\n'
sleep 3
look "internet, pin withdrawn"
sleep 12
control 'profile off\n'
sleep 3
look "off, no pin"
sleep 30
device "touch m04/stop"
sleep 6
mark "stopped"
look "spike stopped"
device "ip -brief link | grep -E 'groupn' || echo 'no groupn links left'" | tee -a "$RESULTS/$NAME.checks"
device "cat m04/$NAME.log" >"$RESULTS/$NAME.log"
device "cat m04/$NAME.probe" >"$RESULTS/$NAME.probe"
echo "results: $RESULTS/$NAME.{host,checks,log,probe}"

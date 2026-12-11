#!/usr/bin/env bash
# M0.4 lab on royalmac: one failover run on "GrouPN Linux" against the M0.1 lab hub.
#   linux-failover.sh <name> <prefer> <net> <down-secs> [routes] [nudge yes|no]
# The device runs `adapter-spike run` preferring <prefer> (an adapter name), the hub probes the
# device's overlay address, and royalmac pulls the VM's <net> cable for <down-secs>. Logs land in
# $RESULTS/<name>.*; times on royalmac are to the second, the device and hub log milliseconds.
# SSH_DIR holds one SSH master per VM, named ssh-<address>. ACTION=blackhole keeps <net> (then an
# interface name) up but drops its traffic to and from 443; PROBE=<s> probes the exit that often.
set -euo pipefail

NAME=${1:?run name}
PREFER=${2:?adapter to prefer}
NET=${3:?net device to unplug, such as net1}
DOWN=${4:?seconds unplugged}
ROUTES=${5:-keep}
NUDGE=${6:-no}
VM="GrouPN Linux"
DEVICE=10.211.55.5
HUB=10.211.55.6
OVERLAY=10.66.0.202
BEFORE=15
AFTER=40
SSH_DIR=${SSH_DIR:?set SSH_DIR to the folder of the SSH masters}
RESULTS=${RESULTS:?set RESULTS to the results folder}

device() { ssh -o ControlPath="$SSH_DIR/ssh-$DEVICE" "mehran@$DEVICE" "$@"; }
hub() { ssh -o ControlPath="$SSH_DIR/ssh-$HUB" "mehran@$HUB" "$@"; }
mark() { printf '%s %s\n' "$(date -u +%FT%TZ)" "$1" | tee -a "$RESULTS/$NAME.host"; }

seconds=$((BEFORE + DOWN + AFTER + 30))
: >"$RESULTS/$NAME.host"
device "cd m04 && printf 'profile off\nprefer $PREFER\n' > control && rm -f stop \
    && (ss -ltn | grep -q ':7070 ' || (nohup ./upgrade-probe serve 0.0.0.0:7070 \
        > probe-serve.log 2>&1 < /dev/null &)) \
    && (sudo nohup ./adapter-spike run --bundle lab-ubuntu.groupn --control control \
        --routes $ROUTES --nudge $NUDGE --probe-secs ${PROBE:-0} --seconds $seconds \
        --stop-file stop \
        > $NAME.log 2>&1 < /dev/null &)"
mark "spike started, prefer $PREFER, nudge $NUDGE"
for _ in $(seq 30); do
    if device "grep -q 'wgframe::client: connected' m04/$NAME.log"; then
        break
    fi
    sleep 1
done
mark "overlay connected"
hub "cd groupn-m0.1/hub && sudo ./hub.sh observe $OVERLAY $((BEFORE + DOWN + AFTER)) $NAME"
sleep "$BEFORE"
if [ "${ACTION:-unplug}" = blackhole ]; then
    # <net> is then the device's interface: it stays up, its TCP to and from 443 is dropped.
    device "sudo nft add table inet m04cut \
        && sudo nft add chain inet m04cut out '{ type filter hook output priority -10; }' \
        && sudo nft add rule inet m04cut out oifname $NET tcp dport 443 drop \
        && sudo nft add chain inet m04cut in '{ type filter hook input priority -10; }' \
        && sudo nft add rule inet m04cut in iifname $NET tcp sport 443 drop"
    mark "blackholed $NET"
    sleep "$DOWN"
    device "sudo nft delete table inet m04cut"
    mark "restored $NET"
else
    prlctl set "$VM" --device-disconnect "$NET" >/dev/null
    mark "unplugged $NET"
    sleep "$DOWN"
    prlctl set "$VM" --device-connect "$NET" >/dev/null
    mark "plugged $NET back"
fi
sleep "$AFTER"
device "touch m04/stop"
sleep 3
mark "stopped"
device "cat m04/$NAME.log" >"$RESULTS/$NAME.log"
hub "cat groupn-m0.1/hub/run/obs-$NAME.probe" >"$RESULTS/$NAME.probe"
hub "cat groupn-m0.1/hub/run/obs-$NAME.ping" >"$RESULTS/$NAME.ping"
echo "results: $RESULTS/$NAME.{host,log,probe,ping}"

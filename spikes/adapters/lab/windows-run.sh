#!/usr/bin/env bash
# M0.4 lab on royalmac: runs on "Windows 11" against the M0.1 lab hub, the device driven by
# prlctl exec and lab/windows.ps1 (copied into the VM by `windows.ps1 copy`).
#   windows-run.sh failover <name> <prefer> <net> <down-secs>   royalmac pulls <net>'s cable
#   windows-run.sh pinned <name>                                 the pinned service steps
# Logs land in $RESULTS/<name>.*; SSH_DIR holds the hub's SSH master, named ssh-<address>.
set -euo pipefail

MODE=${1:?failover or pinned}
NAME=${2:?run name}
VM="Windows 11"
HUB=10.211.55.6
OVERLAY=10.66.0.201
SCRIPT='C:\m04\src\spikes\adapters\lab\windows.ps1'
SSH_DIR=${SSH_DIR:?set SSH_DIR to the folder of the SSH masters}
RESULTS=${RESULTS:?set RESULTS to the results folder}

device() { prlctl exec "$VM" powershell -NoProfile -ExecutionPolicy Bypass -File "$SCRIPT" "$@"; }
as_user() {
    prlctl exec "$VM" --current-user powershell -NoProfile -ExecutionPolicy Bypass -File "$SCRIPT" "$@"
}
hub() { ssh -o ControlPath="$SSH_DIR/ssh-$HUB" "mehran@$HUB" "$@"; }
mark() { printf '%s %s\n' "$(date -u +%FT%TZ)" "$1" | tee -a "$RESULTS/$NAME.host"; }
fetch() { prlctl exec "$VM" cmd /c type "C:\\m04\\bin\\$1" >"$RESULTS/$2"; }
wait_connected() {
    for _ in $(seq 40); do
        if prlctl exec "$VM" cmd /c findstr /c:"wgframe::client: connected" \
            "C:\\m04\\bin\\$NAME.log" >/dev/null 2>&1; then
            break
        fi
        sleep 1
    done
    mark "overlay connected"
}

: >"$RESULTS/$NAME.host"
case "$MODE" in
failover)
    PREFER=${3:?adapter to prefer}
    NET=${4:?net device to unplug}
    DOWN=${5:?seconds unplugged}
    BEFORE=15
    AFTER=40
    device control "profile off\\nprefer $PREFER\\n" >>"$RESULTS/$NAME.host"
    device start "$NAME" keep yes 0 $((BEFORE + DOWN + AFTER + 40)) >>"$RESULTS/$NAME.host"
    wait_connected
    hub "cd groupn-m0.1/hub && sudo ./hub.sh observe $OVERLAY $((BEFORE + DOWN + AFTER)) $NAME"
    sleep "$BEFORE"
    prlctl set "$VM" --device-disconnect "$NET" >/dev/null
    mark "unplugged $NET"
    sleep "$DOWN"
    prlctl set "$VM" --device-connect "$NET" >/dev/null
    mark "plugged $NET back"
    sleep "$AFTER"
    device stop >>"$RESULTS/$NAME.host"
    sleep 8
    fetch "$NAME.log" "$NAME.log"
    hub "cat groupn-m0.1/hub/run/obs-$NAME.probe" >"$RESULTS/$NAME.probe"
    ;;
pinned)
    step() {
        device control "$1" >>"$RESULTS/$NAME.host"
        sleep 3
        device look "$2" | tee -a "$RESULTS/$NAME.checks"
    }
    : >"$RESULTS/$NAME.checks"
    device control 'profile internet\npin 10.66.0.1 7070\n' >>"$RESULTS/$NAME.host"
    device start "$NAME" strip yes 5 240 >>"$RESULTS/$NAME.host"
    wait_connected
    sleep 2
    device look "internet, pinned" | tee -a "$RESULTS/$NAME.checks"
    as_user watch "$NAME" 90 >>"$RESULTS/$NAME.host"
    sleep 2
    hub "ss -tn state established '( sport = :7070 )' | tail -n +2 | awk '{print \"hub sees\", \$4}'" \
        | tee -a "$RESULTS/$NAME.checks"
    sleep 10
    step 'profile off\npin 10.66.0.1 7070\n' "off, pinned"
    sleep 12
    step 'profile internet\npin 10.66.0.1 7070\n' "internet again, pinned"
    sleep 12
    step 'profile internet\n' "internet, pin withdrawn"
    sleep 12
    step 'profile off\n' "off, no pin"
    sleep 30
    device stop >>"$RESULTS/$NAME.host"
    sleep 8
    device look "spike stopped" | tee -a "$RESULTS/$NAME.checks"
    fetch "$NAME.log" "$NAME.log"
    fetch "$NAME.probe" "$NAME.probe"
    ;;
*) sed -n 2,7p "$0" ;;
esac
echo "results: $RESULTS/$NAME.*"

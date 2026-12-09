#!/usr/bin/env bash
# M0.1 on royalmac, as the user (no root, nothing of GrouPN): does `launchctl kickstart -k`
# end a job's child as well as the job, and does AbandonProcessGroup keep the child? The job is
# a shell that starts a background `sleep` (standing in for wireguard-go under the agent) and
# then waits; a throwaway LaunchAgent under the scratch folder, booted out at the end.
#   launchd-group.sh <scratch-dir>
set -euo pipefail

DIR=${1:?scratch dir}
LABEL=tech.groupn.m01-launchd-group
PLIST="$DIR/$LABEL.plist"
DOMAIN="gui/$(id -u)"

stamp() {
    echo "$(date -u +%FT%TZ) $*"
}

write_plist() {
    {
        printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0">\n<dict>\n'
        printf '    <key>Label</key><string>%s</string>\n' "$LABEL"
        printf '    <key>ProgramArguments</key>\n    <array><string>/bin/sh</string>'
        printf '<string>-c</string><string>/bin/sleep 7301 &amp; wait</string></array>\n'
        printf '    <key>AbandonProcessGroup</key><%s/>\n</dict>\n</plist>\n' "$1"
    } >"$PLIST"
}

children() {
    pgrep -f '^/bin/sleep 7301$' | tr '\n' ' '
}

case_for() {
    write_plist "$1"
    launchctl bootstrap "$DOMAIN" "$PLIST"
    launchctl kickstart "$DOMAIN/$LABEL"
    sleep 1
    stamp "AbandonProcessGroup=$1: job pid $(launchctl print "$DOMAIN/$LABEL" | awk '$1 == "pid" { print $3 }'), child $(children)"
    launchctl kickstart -k "$DOMAIN/$LABEL"
    sleep 1
    stamp "  after kickstart -k: job pid $(launchctl print "$DOMAIN/$LABEL" | awk '$1 == "pid" { print $3 }'), children $(children)"
    launchctl bootout "$DOMAIN/$LABEL"
    sleep 1
    stamp "  after bootout: children $(children)"
    pkill -f '^/bin/sleep 7301$' || true
}

case_for false
case_for true
rm -f "$PLIST"

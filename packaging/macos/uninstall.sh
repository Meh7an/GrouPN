#!/bin/sh
# Removes GrouPN: the agent, wireguard-go, the CLI, the app, the login item and the PATH link.
# The saved profile (the device's keys) and the logs stay for a reinstall; --purge deletes them
# and the _groupn group too.
# Run as root: sudo "/Library/Application Support/GrouPN/uninstall.sh" [--purge]
set -u

support="/Library/Application Support/GrouPN"
group=_groupn

case "${1:-}" in
    "") purge=false ;;
    --purge) purge=true ;;
    *)
        echo "usage: $0 [--purge]" >&2
        exit 2
        ;;
esac

if [ "$(id -u)" -ne 0 ]; then
    echo "run as root: sudo \"$0\" $*" >&2
    exit 1
fi

console_user=$(echo "show State:/Users/ConsoleUser" | scutil | awk '/^  Name : / { print $3 }')
case "$console_user" in
    "" | root | loginwindow | _mbsetupuser) ;;
    *) launchctl bootout "gui/$(id -u "$console_user")/groupn.app" 2>/dev/null ;;
esac
# An app opened from Finder is not the login agent's job, and it would keep running from the
# deleted bundle.
pkill -x GrouPN 2>/dev/null
# bootout waits for the agent to exit, so its tunnel, routes and DNS are gone after this line.
launchctl bootout system/groupn.agent 2>/dev/null

# purge lives in the agent binary, so it runs before the binary goes.
if [ "$purge" = true ] && ! "$support/groupn-agent" purge; then
    echo "purge failed and nothing was deleted (the agent is stopped); run this again" >&2
    exit 1
fi

rm -f /Library/LaunchDaemons/groupn.agent.plist /Library/LaunchAgents/groupn.app.plist
if [ "$(readlink /usr/local/bin/groupn 2>/dev/null)" = "$support/groupn" ]; then
    rm -f /usr/local/bin/groupn
fi
rm -rf /Applications/GrouPN.app
rm -f "$support/groupn-agent" "$support/wireguard-go" "$support/groupn" "$support/uninstall.sh" \
    "$support/LICENSE-MIT" "$support/LICENSE-APACHE" "$support/THIRD-PARTY-NOTICES.txt"
# Without --purge the folder still holds the saved state, so it stays.
rmdir "$support" 2>/dev/null

if [ "$purge" = true ]; then
    rm -rf /var/run/groupn
    dseditgroup -o delete "$group" >/dev/null 2>&1
fi
pkgutil --forget groupn.pkg >/dev/null 2>&1

if [ "$purge" = true ]; then
    echo "GrouPN removed, with its settings, keys and logs"
else
    echo "GrouPN removed; settings and logs kept in $support/state and /Library/Logs/GrouPN"
fi

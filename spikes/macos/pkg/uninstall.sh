#!/bin/sh
# Removes everything GrouPNSpike.pkg installed. Run as root: sudo sh uninstall.sh
set -u

if [ "$(id -u)" -ne 0 ]; then
    echo "run as root: sudo sh $0" >&2
    exit 1
fi

launchctl bootout system/groupn.spike.daemon 2>/dev/null
rm -f /Library/LaunchDaemons/groupn.spike.daemon.plist
rm -rf "/Library/Application Support/GrouPNSpike" \
    /Library/Logs/GrouPNSpike \
    /var/run/groupn-spike \
    "/Applications/GrouPN Spike.app"
dseditgroup -o delete _groupnspike 2>/dev/null
pkgutil --forget groupn.spike 2>/dev/null
echo "GrouPN spike removed"

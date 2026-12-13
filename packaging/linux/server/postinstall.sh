#!/bin/sh
# deb postinst ("configure", with the previous version in $2 on an upgrade) and rpm %post (1 on
# install, 2 on upgrade or reinstall). Nothing is enabled or started here: `groupn-server init`
# does that on a new hub.
set -e

if [ ! -d /run/systemd/system ]; then
    exit 0
fi

systemctl daemon-reload

# try-restart does nothing for a unit that is not running, so a fresh install and a hub not yet
# initialised stay untouched. A running hub's streams redial in about a second, and the
# WireGuard sessions survive its restart.
case "$1" in
    configure)
        if [ -n "${2:-}" ]; then
            systemctl try-restart groupn-server.service groupn-hub.service || true
        fi
        ;;
    2)
        systemctl try-restart groupn-server.service groupn-hub.service || true
        ;;
esac

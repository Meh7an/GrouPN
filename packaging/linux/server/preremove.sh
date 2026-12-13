#!/bin/sh
# deb prerm ("remove", or "upgrade" before an upgrade) and rpm %preun (0 on uninstall, 1 on
# upgrade). Only an uninstall stops the services; on upgrade the new postinstall restarts them.
# Nothing is disabled or deleted: /etc/groupn, /etc/wireguard and /var/lib/groupn hold the hub's
# keys, and wg-quick@wg0 belongs to the machine's WireGuard setup.
set -e

case "$1" in
    remove | 0)
        if [ -d /run/systemd/system ]; then
            systemctl stop groupn-server.service || true
            systemctl stop groupn-hub.service || true
        fi
        ;;
esac

#!/bin/sh
# deb postrm ("remove", then "purge" on `apt purge`) and rpm %postun (0 on uninstall). rpm has no
# purge: there `groupn-agent purge` runs by hand before `dnf remove` (README.md).
set -e

case "$1" in
    remove | 0)
        if [ -d /run/systemd/system ]; then
            systemctl daemon-reload || true
        fi
        ;;
    purge)
        # The binary is gone by now, so this does what `groupn-agent purge` does: the saved
        # profile with the device's keys. /run/groupn holds only the agent's runtime state.
        rm -rf -- /var/lib/groupn /run/groupn
        if getent group groupn >/dev/null; then
            groupdel groupn
        fi
        ;;
esac

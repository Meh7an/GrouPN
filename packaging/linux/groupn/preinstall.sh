#!/bin/sh
# deb preinst ("install", or "upgrade" with the old version) and rpm %pre (1 on install, 2 on
# upgrade or reinstall). Before an upgrade's files land, the running agent's binary is kept, so
# postinstall can put it back when the new agent does not come up.
set -e

ROLLBACK=/var/lib/groupn/rollback

case "$1" in
    upgrade | 2)
        if [ -x /usr/bin/groupn-agent ]; then
            mkdir -p "$ROLLBACK"
            chmod 0700 "$ROLLBACK"
            cp -p /usr/bin/groupn-agent "$ROLLBACK/groupn-agent.new"
            mv -f "$ROLLBACK/groupn-agent.new" "$ROLLBACK/groupn-agent"
        fi
        ;;
esac

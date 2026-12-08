#!/bin/sh
# deb prerm ("remove", or "upgrade" before an upgrade) and rpm %preun (0 on uninstall, 1 on
# upgrade). Only an uninstall stops the agent; on upgrade the new postinstall restarts it.
set -e

case "$1" in
    remove | 0)
        if [ -d /run/systemd/system ]; then
            systemctl disable --now groupn-agent.service || true
        fi
        ;;
esac

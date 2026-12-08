#!/bin/sh
# deb postinst ("configure") and rpm %post (1 on install, 2 on upgrade or reinstall).
set -e

UNIT=groupn-agent.service
GROUP=groupn

create_group() {
    if command -v systemd-sysusers >/dev/null 2>&1; then
        systemd-sysusers groupn.conf
    elif ! getent group "$GROUP" >/dev/null; then
        groupadd --system "$GROUP"
    fi
}

# Group membership is read at login, so the installing user still has to log in again.
add_installing_user() {
    user=${SUDO_USER:-}
    if [ -z "$user" ] || [ "$user" = root ] || ! id "$user" >/dev/null 2>&1; then
        echo "GrouPN: to let a user run groupn and the app: sudo usermod -aG $GROUP <user>"
        echo "GrouPN: then that user logs out and back in."
        return
    fi
    if id -nG "$user" | tr ' ' '\n' | grep -qx "$GROUP"; then
        return
    fi
    usermod -aG "$GROUP" "$user"
    echo "GrouPN: added $user to the $GROUP group; log out and back in to use groupn and the app."
}

# Restart, not start, so an upgrade runs the new binary. A failed start must not fail the
# install: the agent's own log says why, and `systemctl start` retries once it is fixed.
start_agent() {
    if [ ! -d /run/systemd/system ]; then
        return
    fi
    systemctl daemon-reload
    systemctl enable "$UNIT"
    if ! systemctl restart "$UNIT"; then
        echo "GrouPN: the agent did not start; see: journalctl -u $UNIT" >&2
    fi
}

case "$1" in
    configure | 1 | 2)
        create_group
        add_installing_user
        start_agent
        ;;
esac

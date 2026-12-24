#!/bin/sh
# deb postinst ("configure") and rpm %post (1 on install, 2 on upgrade or reinstall).
set -e

UNIT=groupn-agent.service
GROUP=groupn
RUN=/run/groupn
ROLLBACK=/var/lib/groupn/rollback
# Seconds the new agent has before the old one is put back: until it has a process, without
# finishing a step of its start, and in all. The macOS postinstall and the agent's start_wait.rs
# (Windows) hold the same rule.
START_WAIT=10
STALL_WAIT=20
READY_LIMIT=60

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

# A running agent asked this way leaves its tunnel up for the next one as it stops.
ask_handover() {
    if systemctl is-active --quiet "$UNIT" && [ -d "$RUN" ]; then
        touch "$RUN/handover"
    fi
}

# The mark the new agent must write: `connected` when the agent's automatic update asked that the
# new agent reach the hub too (a device that was connected), else `ready`. The request counts
# once, and only within ten minutes of being made, when the agent gives such an install up.
awaited_mark() {
    if [ -n "$(find "$RUN/need-connected" -mmin -10 2>/dev/null)" ]; then
        echo connected
    else
        echo ready
    fi
    rm -f "$RUN/need-connected"
}

# The agent's process, 0 while it has none, or nothing when systemd does not say.
agent_pid() {
    systemctl show -p MainPID --value "$UNIT" 2>/dev/null || true
}

# Waits for the mark $1 for as long as the agent runs and its `progress` file, written after each
# step of its start, keeps changing. By the clock: each `sleep` call costs more than its own
# length.
wait_ready() {
    began=$(date +%s)
    moved=$began
    pid=""
    steps=""
    while [ ! -e "$RUN/$1" ]; do
        now=$(date +%s)
        current=$(agent_pid)
        progress=$(cat "$RUN/progress" 2>/dev/null || true)
        if [ -n "$pid" ] && [ -n "$current" ] && [ "$current" != "$pid" ]; then
            echo "GrouPN: the new agent exited" >&2
            return 1
        fi
        if [ -z "$pid" ] && [ "${current:-0}" != 0 ]; then
            pid=$current
            moved=$now
        fi
        if [ "$progress" != "$steps" ]; then
            steps=$progress
            moved=$now
        fi
        if [ -z "$pid" ] && [ "$current" = 0 ] && [ $((now - began)) -ge "$START_WAIT" ]; then
            echo "GrouPN: the new agent did not start" >&2
            return 1
        fi
        if [ $((now - moved)) -ge "$STALL_WAIT" ] || [ $((now - began)) -ge "$READY_LIMIT" ]; then
            echo "GrouPN: no '$1' mark from the new agent after $((now - began)) s" >&2
            return 1
        fi
        sleep 0.5
    done
}

# The kept binary goes back; an older agent never marks itself ready, so only its start is
# checked.
roll_back() {
    echo "GrouPN: the new agent did not come up; putting the previous one back" >&2
    cp -p "$ROLLBACK/groupn-agent" /usr/bin/groupn-agent.rollback
    mv -f /usr/bin/groupn-agent.rollback /usr/bin/groupn-agent
    ask_handover
    rm -f "$RUN/ready" "$RUN/connected" "$RUN/progress"
    systemctl reset-failed "$UNIT" 2>/dev/null || true
    if systemctl restart "$UNIT"; then
        echo "GrouPN: the previous agent runs again; see: journalctl -u $UNIT" >&2
    else
        echo "GrouPN: the previous agent did not start either; see: journalctl -u $UNIT" >&2
    fi
}

# Restart, not stop then start, so an upgrade runs the new binary and systemd keeps the router's
# TUN. reset-failed first: a crash loop's start limit would refuse a fixed package's start.
# An upgrade whose agent does not mark itself ready puts the old agent back and fails the
# install; a first install's failed start does not: the agent's own log says why, and
# `systemctl start` retries once it is fixed.
start_agent() {
    if [ ! -d /run/systemd/system ]; then
        return 0
    fi
    systemctl daemon-reload
    systemctl enable "$UNIT"
    ask_handover
    awaited=$(awaited_mark)
    rm -f "$RUN/ready" "$RUN/connected" "$RUN/progress"
    systemctl reset-failed "$UNIT" 2>/dev/null || true
    if systemctl restart "$UNIT" && wait_ready "$awaited"; then
        rm -f "$ROLLBACK/groupn-agent"
        rmdir "$ROLLBACK" 2>/dev/null || true
        return 0
    fi
    if [ -x "$ROLLBACK/groupn-agent" ]; then
        roll_back
        return 1
    fi
    rm -f "$RUN/handover"
    echo "GrouPN: the agent did not start; see: journalctl -u $UNIT" >&2
}

case "$1" in
    configure | 1 | 2)
        create_group
        add_installing_user
        start_agent || exit 1
        ;;
esac

#!/bin/sh
# Starts the lab hub in the hub namespace, as root: a local TLS 1.3 target for REALITY to borrow
# (target.py, self-signed; Chrome's hello offers both key shares it can pick, so no
# HelloRetryRequest) and groupn-hub on 10.99.3.2:443.
# Usage: hub.sh DIR, with groupn-hub and hub.json (from `desync-dial keys`) in DIR.
set -eu

DIR=$1
NAME=${NAME:-www.lab-target.test}

if [ ! -f "$DIR/target.pem" ]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 \
        -subj "/CN=$NAME" -addext "subjectAltName=DNS:$NAME" \
        -keyout "$DIR/target.key" -out "$DIR/target.pem" 2>/dev/null
    chmod 600 "$DIR/target.key"
fi

# setsid and no stdin, so the programs outlive the shell that started them (an ssh session) and
# $! is the program itself.
ip netns exec hub setsid python3 "$DIR/target.py" 127.0.0.1 4443 "$DIR/target.pem" \
    "$DIR/target.key" </dev/null >>"$DIR/target.log" 2>&1 &
echo $! >/run/m6-target.pid
ip netns exec hub setsid "$DIR/groupn-hub" run --config "$DIR/hub.json" \
    </dev/null >>"$DIR/hub.log" 2>&1 &
echo $! >/run/m6-hub.pid
echo "hub: target 127.0.0.1:4443 ($NAME), groupn-hub on 10.99.3.2:443"

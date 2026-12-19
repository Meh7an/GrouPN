#!/bin/sh
# Runs M6.0's plain-dial matrix from royalmac: for every cell, sets the NAT, the censor and the
# added RTT in the lab VM, captures the dpi namespace's client side, and times REALITY dials
# with desync-dial. The decoy methods are not part of it.
# Usage: matrix.sh OUT_DIR  (with lab/client.json in OUT_DIR, and a route to 10.99.3.2)
set -u

OUT=$1
VM=${VM:-mehran@10.211.55.5}
DIAL=${DIAL:-target/release/desync-dial}
HUB_NAME=www.lab-target.test
OTHER_NAME=www.allowed.test
DIALS=${DIALS:-20}
BLOCKED_DIALS=${BLOCKED_DIALS:-5}

vm() { ssh -o BatchMode=yes "$VM" "$@" </dev/null; }

# name|desync-tools dpi flags, without --allow
POLICIES="naive|--action rst
naive-drop|--action drop
nameless-pass|--action rst --pass-without-name
reasm|--action rst --reasm
seq|--action rst --reasm --seq
ttl|--action rst --reasm --seq --ttl
every|--action rst --reasm --every"

# POSIX sh has no local variables, so the cell's own names start with c_ to leave the caller's
# loop variables alone.
cell() {
    c_rtt=$1 c_nat=$2 c_policy=$3 c_allow=$4 c_flags=$5 c_count=$6
    label="rtt${c_rtt}-${c_nat}-${c_policy}-${c_allow}"
    echo "== $label"
    if [ "$c_policy" = off ]; then
        censor="sudo sh dpi.sh stop"
    else
        censor="sudo LOG=\$HOME/m6/log/$label.log sh dpi.sh start ~/m6 $c_flags"
    fi
    vm "cd ~/m6 && sudo sh nat.sh $c_nat ~/m6 >/dev/null && sudo sh rtt.sh $c_rtt >/dev/null \
        && $censor >/dev/null || exit 1; sudo ip netns exec dpi setsid tcpdump -i dpi-nat -s 256 -U \
        -w ~/m6/cap/$label.pcap tcp port 443 </dev/null >/dev/null 2>&1 & \
        echo \$! | sudo tee /run/m6-tcpdump.pid >/dev/null"
    sleep 1
    "$DIAL" run --lab "$OUT/lab/client.json" --label "$label" --count "$c_count" --gap-ms 200 \
        --csv "$OUT/dials.csv" | tail -1
    sleep 1
    vm 'sudo kill $(cat /run/m6-tcpdump.pid) 2>/dev/null; sudo rm -f /run/m6-tcpdump.pid'
}

# ONLY=blocked runs just the blocked cells, for a rerun of those.
ONLY=${ONLY:-all}
vm "mkdir -p ~/m6/cap ~/m6/log"
for rtt in 10 150; do
    for nat in none forward terminate; do
        if [ "$ONLY" = all ]; then
            cell "$rtt" "$nat" off any "" "$DIALS"
        fi
        echo "$POLICIES" | while IFS='|' read -r policy flags; do
            if [ "$ONLY" = all ]; then
                cell "$rtt" "$nat" "$policy" allowed "--allow $HUB_NAME $flags" "$DIALS"
            fi
            if [ "$rtt" = 10 ]; then
                cell "$rtt" "$nat" "$policy" blocked "--allow $OTHER_NAME $flags" \
                    "$BLOCKED_DIALS"
            fi
        done
    done
done
vm "cd ~/m6 && sudo sh dpi.sh stop >/dev/null; sudo sh nat.sh none ~/m6 >/dev/null; \
    sudo sh rtt.sh 0 >/dev/null; sudo chown -R mehran: cap log"
scp -q "$VM:m6/cap/*.pcap" "$OUT/captures/"
scp -q "$VM:m6/log/*.log" "$OUT/captures/"
echo "matrix done"

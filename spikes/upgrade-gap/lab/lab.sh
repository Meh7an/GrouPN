#!/usr/bin/env bash
# M0.1 lab on royalmac: throwaway keys, the lab hub's files and one bundle per test device.
#   lab.sh setup                 make keys (0600, never printed), server.json, hub.conf, bundles
#   lab.sh push <vm-ip>          copy the hub's files to <vm-ip>:groupn-m0.1/hub (SSH master)
#   lab.sh forward add <vm-name> forward royalmac's TCP 443 to that VM's 443 (Parallels NAT)
#   lab.sh forward add-rdp <vm>  forward royalmac's TCP 13389 to that VM's 3389 (the RDP check)
#   lab.sh forward remove        remove both forwards
# The devices dial royalmac's LAN address: a hub on a device's own subnet is unreachable
# (v0.1 M6.1), and both Linux VMs share Parallels' 10.211.55.0/24.
set -euo pipefail

LAB="$HOME/Files/groupn-m0.1"
REPO="$HOME/Projects/GrouPN"
SING_BOX=/opt/homebrew/bin/sing-box
# The address the bundles dial; HUB_ADDRESS_<device> overrides it for one device (the bridged
# Windows VM reaches royalmac on its Ethernet LAN, the Linux VMs through Parallels' gateway).
HUB_ADDRESS=${HUB_ADDRESS:?set HUB_ADDRESS to royalmac LAN address}
HUB_DNS=${HUB_DNS:-10.211.55.1}
SNI=www.microsoft.com
KEYS="$LAB/keys/lab.env"
RUN="$LAB/run"
# An SSH master's ControlPath, so one key approval covers every copy; "none" opens new ones.
SSH_MASTER=${SSH_CONTROL_PATH:-none}
FORWARD_RULE=m01-lab-443
# name:host pairs; a device's overlay address is 10.66.0.<host>.
DEVICES="win:201 ubuntu:202 fedora:203"

umask 077
mkdir -p "$LAB/keys" "$RUN"

field() {
    awk -v name="$1" '$1 == name ":" { print $2 }'
}

keypair() {
    local pair
    pair=$("$SING_BOX" generate "$1")
    printf '%s_PRIVATE=%s\n' "$2" "$(printf '%s\n' "$pair" | field PrivateKey)"
    printf '%s_PUBLIC=%s\n' "$2" "$(printf '%s\n' "$pair" | field PublicKey)"
}

make_keys() {
    [ -f "$KEYS" ] && return
    {
        keypair reality-keypair REALITY
        keypair wg-keypair HUB
        for device in $DEVICES; do
            keypair wg-keypair "DEV_${device%%:*}"
        done
        printf 'VLESS_UUID=%s\n' "$("$SING_BOX" generate uuid)"
        printf 'SHORT_ID=%s\n' "$("$SING_BOX" generate rand --hex 8)"
    } >"$KEYS"
}

# sing-box's default resolver timed out in the Fedora VM while getent worked; the hub asks the
# Parallels gateway instead.
server_json() {
    jq --arg priv "$REALITY_PRIVATE" --arg uuid "$VLESS_UUID" --arg sid "$SHORT_ID" \
        --arg dns "$HUB_DNS" '
        (.. | strings) |= (gsub("@REALITY_PRIVATE_KEY@"; $priv) | gsub("@VLESS_UUID@"; $uuid)
                           | gsub("@SHORT_ID@"; $sid))
        | .log.level = "info"
        | .dns = { servers: [{ type: "udp", tag: "lab-dns", server: $dns }] }
        | .route.default_domain_resolver = "lab-dns"
        | .inbounds[0].listen = "0.0.0.0" | .inbounds[0].listen_port = 443' \
        "$REPO/spikes/transport/configs/server.json" >"$RUN/server.json"
    "$SING_BOX" check -c "$RUN/server.json"
}

hub_conf() {
    local device name host public
    {
        printf '[Interface]\nPrivateKey = %s\nListenPort = 51820\n' "$HUB_PRIVATE"
        for device in $DEVICES; do
            name=${device%%:*}
            host=${device##*:}
            public=$(eval "printf '%s' \"\$DEV_${name}_PUBLIC\"")
            printf '\n[Peer]\nPublicKey = %s\nAllowedIPs = 10.66.0.%s/32\n' "$public" "$host"
        done
    } >"$RUN/hub.conf"
}

bundles() {
    local device name host private address
    for device in $DEVICES; do
        name=${device%%:*}
        host=${device##*:}
        private=$(eval "printf '%s' \"\$DEV_${name}_PRIVATE\"")
        address=$(eval "printf '%s' \"\${HUB_ADDRESS_${name}:-$HUB_ADDRESS}\"")
        jq -n --arg wg "$private" --arg uuid "$VLESS_UUID" --arg pub "$REALITY_PUBLIC" \
            --arg sid "$SHORT_ID" --arg hub "$HUB_PUBLIC" --arg address "$address" \
            --arg sni "$SNI" --arg name "lab-$name" --argjson host "$host" '{
            format: "groupn-bundle/1",
            profile: {
                peer: { name: $name, kind: "node", host: $host, subnets: [] },
                wg_private_key: $wg,
                vless_uuid: $uuid,
                server: { address: $address, reality_sni: $sni, reality_public_key: $pub,
                          short_id: $sid, wg_public_key: $hub },
                cdn: null,
                lan_routes: ["10.66.0.0/24"],
                app_hosts: [],
                node_mtu: 60000,
                app_mtu: 9000
            }
        }' >"$RUN/lab-$name.groupn"
    done
}

setup() {
    make_keys
    # shellcheck disable=SC1090
    . "$KEYS"
    server_json
    hub_conf
    bundles
    echo "setup done: $RUN (server.json, hub.conf, lab-*.groupn)"
}

push() {
    local target="mehran@$1"
    local ssh=(ssh -o ControlPath="$SSH_MASTER")
    "${ssh[@]}" "$target" 'mkdir -p groupn-m0.1/hub/incoming && chmod 700 groupn-m0.1/hub'
    scp -o ControlPath="$SSH_MASTER" -q "$RUN/server.json" "$RUN/hub.conf" \
        "$REPO/spikes/upgrade-gap/lab/hub.sh" "$LAB/bin/wgframe" "$LAB/bin/upgrade-probe" \
        "$LAB/dl/sing-box/sing-box-1.14.4-linux-arm64/sing-box" "$target:groupn-m0.1/hub/incoming/"
    # Moved into place, so a running wgframe or sing-box keeps its old file.
    "${ssh[@]}" "$target" 'cd groupn-m0.1/hub && chmod 700 incoming/* && mv incoming/* . && rmdir incoming'
    echo "pushed to $1"
}

forward() {
    case "${1:-}" in
    add) prlsrvctl net set Shared --nat-tcp-add "$FORWARD_RULE,443,${2:?vm name},443" ;;
    add-rdp) prlsrvctl net set Shared --nat-tcp-add "$FORWARD_RULE-rdp,13389,${2:?vm name},3389" ;;
    remove)
        prlsrvctl net set Shared --nat-tcp-del "$FORWARD_RULE"
        prlsrvctl net set Shared --nat-tcp-del "$FORWARD_RULE-rdp" 2>/dev/null || true
        ;;
    *) sed -n 2,9p "$0" ;;
    esac
}

case "${1:-}" in
setup) setup ;;
push) push "${2:?vm ip}" ;;
forward) shift && forward "$@" ;;
*) sed -n 2,9p "$0" ;;
esac

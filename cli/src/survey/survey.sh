#!/bin/sh
# GrouPN's host survey (v0.3 M1.1). It reads only and needs no root; anything a tool might write
# goes to a temp dir it removes. It prints line records that `groupn hub survey` parses:
# `<tag> <fields>` lines, and `begin <name>` ... `end <name>` blocks whose lines start with "| ".
# Argument 1: the REALITY target to try from this host.

set -u
LC_ALL=C
export LC_ALL
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:${PATH:-}
export PATH
umask 077

target=${1:-www.microsoft.com}
real_home=${HOME:-}

# Tools such as docker create files under $HOME; they get the temp dir instead.
tmp=$(mktemp -d 2>/dev/null) || tmp=
if [ -n "$tmp" ]; then
    trap 'rm -rf "$tmp"' EXIT
    trap 'rm -rf "$tmp"; exit 130' HUP INT TERM
    HOME=$tmp
else
    HOME=/nonexistent-groupn-survey
fi
export HOME
unset XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME XDG_STATE_HOME

if command -v timeout >/dev/null 2>&1; then
    run() { timeout 10 "$@"; }
else
    run() { "$@"; }
fi

has() { command -v "$1" >/dev/null 2>&1; }

trim='{ sub(/[ \t]+$/, "") }'

rec() { printf '%s\n' "$*" | tr '\t\r' '  ' | head -n 1 | awk "$trim { print }"; }

quote() { awk "$trim"' { if ($0 == "") print "|"; else print "| " $0 }'; }

block() {
    name=$1
    shift
    echo "begin $name"
    "$@" 2>/dev/null | tr -d '\r' | quote
    echo "end $name"
}

# Greps each existing file for a pattern, noting files it cannot read.
conf() {
    kind=$1
    pattern=$2
    shift 2
    echo "begin conf $kind"
    for file in "$@"; do
        [ -e "$file" ] || continue
        if [ -f "$file" ] && [ -r "$file" ]; then
            grep -HnE "$pattern" "$file" 2>/dev/null | tr -d '\r' | quote
        elif [ -f "$file" ]; then
            echo "| !unreadable $file"
        fi
    done
    echo "end conf $kind"
}

interesting='nginx|caddy|apache|httpd|haproxy|traefik|xray|sing-box|v2ray|x-ui|marzban|hysteria'
interesting="$interesting|wireguard|wg-quick|openvpn|groupn|docker|containerd|podman|ufw"
interesting="$interesting|firewalld|nftables|netfilter-persistent|iptables|chrony|ntp|timesyncd"
interesting="$interesting|tailscale|vpnserver|softether|strongswan|charon|ipsec|pluto|xl2tpd"

rec "survey 1"
rec "user $(id -un 2>/dev/null) $(id -u 2>/dev/null)"
rec "groups $(id -Gn 2>/dev/null)"
rec "now $(date -u +%s)"
rec "target $target"

rec "kernel $(uname -sr 2>/dev/null)"
rec "arch $(uname -m 2>/dev/null)"
block os-release cat /etc/os-release
rec "init $(cat /proc/1/comm 2>/dev/null)"
has systemd-detect-virt && rec "virt $(systemd-detect-virt 2>/dev/null)"
block meminfo grep -E '^(MemTotal|MemAvailable):' /proc/meminfo
block df df -Pk / /var /opt
# Not timedatectl: it starts systemd-timedated, whose private tmp dir lands in /var/tmp.
[ -e /run/systemd/timesync/synchronized ] && rec "timesync synchronized"
has chronyc && block chrony run chronyc -n tracking
for field in sys_vendor product_name chassis_asset_tag bios_vendor; do
    value=$(cat "/sys/class/dmi/id/$field" 2>/dev/null) && rec "dmi $field $value"
done
has cloud-id && rec "cloud $(run cloud-id 2>/dev/null)"

# Listening sockets for every user, from the kernel's tables (no root needed, unlike ss -p).
block tcp awk 'FNR > 1 && $4 == "0A" { $1 = $1; print }' /proc/net/tcp /proc/net/tcp6
block udp awk 'FNR > 1 && $4 == "07" { $1 = $1; print }' /proc/net/udp /proc/net/udp6
for uid in $(awk 'FNR > 1 && ($4 == "0A" || $4 == "07") { print $8 }' \
    /proc/net/tcp /proc/net/tcp6 /proc/net/udp /proc/net/udp6 2>/dev/null | sort -u); do
    name=$(getent passwd "$uid" 2>/dev/null | cut -d: -f1)
    rec "uid $uid ${name:-?}"
done
# Socket owners are readable only for this user's own processes.
for dir in /proc/[0-9]*; do
    pid=${dir#/proc/}
    ls -l "$dir/fd" 2>/dev/null | awk -v pid="$pid" '
        /socket:\[/ { sub(/.*socket:\[/, ""); sub(/\].*/, ""); print "sock " $0 " " pid }'
done
block ps sh -c "ps -eo pid=,user=,comm=,args= | awk '\$3 ~ /$interesting|sshd/'"

if has systemctl; then
    block units sh -c "systemctl list-units --all --type=service,socket --no-legend --plain \
        --no-pager | awk '\$1 ~ /$interesting/'"
    block unit-files sh -c "systemctl list-unit-files --type=service,socket --no-legend \
        --no-pager | awk '\$1 ~ /$interesting/'"
fi

if has dpkg-query; then
    block packages sh -c "dpkg-query -W -f '\${Package} \${Version} \${db:Status-Abbrev}\n' \
        | awk '\$1 ~ /$interesting/ && \$3 ~ /^ii/ { print \$1, \$2 }'"
elif has rpm; then
    block packages sh -c "rpm -qa --qf '%{NAME} %{VERSION}-%{RELEASE}\n' \
        | awk '\$1 ~ /$interesting/'"
fi

for name in nginx caddy apache2 httpd haproxy traefik xray sing-box v2ray openvpn wg wg-quick \
    docker podman nft iptables ufw firewall-cmd groupn-server groupn-hub groupn sudo curl \
    openssl journalctl tailscale ipsec; do
    path=$(command -v "$name" 2>/dev/null) && rec "bin $name $path"
done
for path in /usr/local/x-ui/x-ui /etc/x-ui /opt/marzban /var/lib/marzban /opt/outline \
    /opt/groupn-hub /etc/groupn /etc/groupn/hub.json /etc/groupn/interface /var/lib/groupn \
    /var/lib/groupn/server.db /etc/wireguard /etc/wireguard/wg0.conf \
    /etc/wireguard/groupn0.conf /etc/openvpn /usr/local/etc/xray /etc/xray \
    /etc/sing-box /usr/local/vpnserver /opt/vpnserver /usr/libexec/softether; do
    [ -e "$path" ] || continue
    kind=f
    [ -d "$path" ] && kind=d
    readable=n
    [ -r "$path" ] && readable=y
    rec "path $path $kind $readable"
done

version() { name=$1; shift; has "$1" && rec "version $name $(run "$@" 2>&1 | head -n 1)"; }
version nginx nginx -v
version caddy caddy version
version apache2 apache2ctl -v
version httpd httpd -v
version haproxy haproxy -v
version xray xray version
version sing-box sing-box version
version openvpn openvpn --version
version wireguard-tools wg --version
version docker docker --version
version podman podman --version
version groupn-hub groupn-hub --version
version tailscale tailscale version

if has nginx; then
    rec "nginx-stream $(run nginx -V 2>&1 | tr ' ' '\n' \
        | grep -E '^--with-stream(=dynamic|_ssl_preread_module)?$' | tr '\n' ' ')"
fi
for path in /usr/lib/nginx/modules/ngx_stream_module.so \
    /usr/lib64/nginx/modules/ngx_stream_module.so /usr/share/nginx/modules/ngx_stream_module.so \
    /etc/nginx/modules/ngx_stream_module.so; do
    [ -e "$path" ] && rec "nginx-stream-module $path"
done
conf nginx '^[[:space:]]*(listen|server_name|stream|proxy_pass|ssl_preread|real_ip_header|set_real_ip_from)[[:space:];{]' \
    /etc/nginx/nginx.conf /etc/nginx/sites-enabled/* /etc/nginx/conf.d/*.conf \
    /etc/nginx/streams-enabled/*
conf caddy '^[^[:space:]#].*[{]' /etc/caddy/Caddyfile /etc/caddy/conf.d/*
conf apache '^[[:space:]]*(<VirtualHost|ServerName|ServerAlias|Listen)' \
    /etc/apache2/ports.conf /etc/apache2/sites-enabled/* /etc/httpd/conf/httpd.conf \
    /etc/httpd/conf.d/*.conf
conf haproxy '^[[:space:]]*(frontend|backend|listen|bind|mode)[[:space:]]' \
    /etc/haproxy/haproxy.cfg
conf proxy '"(port|listen|listen_port|dest|server_name|serverNames)"' \
    /usr/local/etc/xray/config.json /etc/xray/config.json /etc/sing-box/config.json \
    /usr/local/etc/sing-box/config.json

has ip && block wg-links ip -o link show type wireguard

if [ -S /var/run/docker.sock ]; then
    if [ -r /var/run/docker.sock ] && [ -w /var/run/docker.sock ] && has docker; then
        block docker run docker ps --format '{{.Names}}|{{.Image}}|{{.Ports}}'
    else
        rec "docker-socket closed"
    fi
fi
containers=${real_home:-/nonexistent}/.local/share/containers/storage/overlay-containers
if [ -r "$containers/containers.json" ]; then
    block podman-user tr ',' '\n' <"$containers/containers.json"
fi

conf ufw '^ENABLED=' /etc/ufw/ufw.conf
conf iptables-saved '^(:|-A (INPUT|FORWARD) )' /etc/iptables/rules.v4 \
    /etc/iptables/iptables.rules /etc/sysconfig/iptables /etc/iptables/rules.v6 \
    /etc/iptables/ip6tables.rules /etc/sysconfig/ip6tables
conf nftables-saved '(policy|reject|drop|dport|chain)' /etc/nftables.conf
conf firewalld '^(DefaultZone|FirewallBackend)=' /etc/firewalld/firewalld.conf
conf firewalld-zones '<(service|port|forward|masquerade)' /etc/firewalld/zones/*.xml

conf cloud-sudo '(NOPASSWD|^[[:space:]]*name:)' /etc/cloud/cloud.cfg /etc/cloud/cloud.cfg.d/*
conf sudoers "^[^#]*NOPASSWD" /etc/sudoers /etc/sudoers.d/*

rec "ip-forward $(cat /proc/sys/net/ipv4/ip_forward 2>/dev/null)"
conf sysctl '^[[:space:]]*net[./]ipv4[./]ip_forward' /etc/sysctl.conf /etc/sysctl.d/*.conf \
    /run/sysctl.d/*.conf /usr/lib/sysctl.d/*.conf /lib/sysctl.d/*.conf
conf groupn-setup '^[{]' /etc/groupn/setup.json
rec "apparmor $(cat /sys/module/apparmor/parameters/enabled 2>/dev/null)"
for file in /etc/apparmor.d/*; do
    [ -f "$file" ] && grep -qE '^[[:space:]]*profile[[:space:]]+wg-quick' "$file" 2>/dev/null &&
        rec "apparmor-profile wg-quick $file"
done
denials() { grep -E 'apparmor="DENIED".*ip_forward' | tail -n 3 | quote; }
if has journalctl && [ -n "$(run journalctl -k -q -n 1 --no-pager -o cat 2>/dev/null)" ]; then
    echo "begin denials journal"
    run journalctl -k -q --no-pager -o cat 2>/dev/null | denials
    echo "end denials journal"
elif [ -r /var/log/kern.log ]; then
    echo "begin denials kern.log"
    denials </var/log/kern.log
    echo "end denials kern.log"
else
    rec "denials-unreadable"
fi

addresses=$(getent ahostsv4 "$target" 2>/dev/null | awk '{ print $1 }' | sort -u | tr '\n' ' ')
rec "reality-addresses $addresses"
if has curl; then
    format='%{http_version} %{ssl_verify_result} %{time_connect} %{time_appconnect}'
    result=$(run curl -sS -o /dev/null --max-time 8 --tlsv1.3 -w "$format" \
        "https://$target/" 2>/dev/null)
    rec "reality-curl $? $result"
elif has openssl; then
    echo "begin reality-openssl"
    run openssl s_client -connect "$target:443" -servername "$target" -tls1_3 -alpn h2 \
        </dev/null 2>&1 | grep -E '^(New, |Protocol|ALPN|Verify return)' | quote
    echo "end reality-openssl"
fi

rec "done"

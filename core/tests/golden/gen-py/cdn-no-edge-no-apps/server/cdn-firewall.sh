#!/bin/sh
# usage: cdn-firewall.sh up|down
down() {
  iptables -D INPUT -p tcp --dport 8443 -j STEALTH_CDN 2>/dev/null
  iptables -F STEALTH_CDN 2>/dev/null; iptables -X STEALTH_CDN 2>/dev/null
  ip6tables -D INPUT -p tcp --dport 8443 -j DROP 2>/dev/null
  true
}
up() {
  down
  iptables -N STEALTH_CDN
  iptables -A STEALTH_CDN -s 173.245.48.0/20 -j ACCEPT
  iptables -A STEALTH_CDN -s 103.21.244.0/22 -j ACCEPT
  iptables -A STEALTH_CDN -s 103.22.200.0/22 -j ACCEPT
  iptables -A STEALTH_CDN -s 103.31.4.0/22 -j ACCEPT
  iptables -A STEALTH_CDN -s 141.101.64.0/18 -j ACCEPT
  iptables -A STEALTH_CDN -s 108.162.192.0/18 -j ACCEPT
  iptables -A STEALTH_CDN -s 190.93.240.0/20 -j ACCEPT
  iptables -A STEALTH_CDN -s 188.114.96.0/20 -j ACCEPT
  iptables -A STEALTH_CDN -s 197.234.240.0/22 -j ACCEPT
  iptables -A STEALTH_CDN -s 198.41.128.0/17 -j ACCEPT
  iptables -A STEALTH_CDN -s 162.158.0.0/15 -j ACCEPT
  iptables -A STEALTH_CDN -s 104.16.0.0/13 -j ACCEPT
  iptables -A STEALTH_CDN -s 104.24.0.0/14 -j ACCEPT
  iptables -A STEALTH_CDN -s 172.64.0.0/13 -j ACCEPT
  iptables -A STEALTH_CDN -s 131.0.72.0/22 -j ACCEPT
  iptables -A STEALTH_CDN -j DROP
  iptables -I INPUT -p tcp --dport 8443 -j STEALTH_CDN
  ip6tables -I INPUT -p tcp --dport 8443 -j DROP 2>/dev/null
  true
}
case "$1" in up) up ;; down) down ;; *) echo "usage: $0 up|down"; exit 1 ;; esac

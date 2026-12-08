#!/bin/bash
# GrouPN: run sing-box + wgframe at boot on macOS (launchd daemons).
#   sudo ./install.sh lan|internet|full      install or switch profile
#   sudo ./install.sh full-cdn                same, via the CDN fallback
#   sudo ./install.sh uninstall
# Looks for binaries in this order: ./sing-box, PATH;  ./wgframe, ../wgframe-darwin-<arch>, PATH.
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "run with sudo"; exit 1; }
cd "$(dirname "$0")"
D=/Library/LaunchDaemons
stop() { for l in groupn.sing-box groupn.wgframe; do
  launchctl bootout system/$l 2>/dev/null || true; done; }

if [ "${1:-}" = uninstall ]; then
  stop; rm -f $D/groupn.*.plist; echo "removed"; exit 0
fi
P="${1:-}"
[ -f "../sing-box-$P.json" ] || { echo "usage: sudo $0 lan|internet|full[-cdn]|uninstall"; exit 1; }

ARCH=$(uname -m); [ "$ARCH" = x86_64 ] && ARCH=amd64
pick() { for f in "$@"; do [ -n "$f" ] && [ -f "$f" ] && { echo "$f"; return 0; }; done; return 0; }
SB=$(pick ./sing-box "$(command -v sing-box || true)")
WF=$(pick ./wgframe ../wgframe-darwin-$ARCH ./wgframe-darwin-$ARCH "$(command -v wgframe || true)")
[ -n "$SB" ] || { echo "sing-box binary not found (put it next to install.sh)"; exit 1; }
[ -n "$WF" ] || { echo "wgframe binary not found (put wgframe-darwin-$ARCH next to install.sh)"; exit 1; }

stop
mkdir -p /usr/local/bin /usr/local/etc/groupn
[ "$SB" -ef /usr/local/bin/sing-box ] || install -m755 "$SB" /usr/local/bin/sing-box
[ "$WF" -ef /usr/local/bin/wgframe ]  || install -m755 "$WF" /usr/local/bin/wgframe
xattr -d com.apple.quarantine /usr/local/bin/sing-box /usr/local/bin/wgframe 2>/dev/null || true
install -m600 "../sing-box-$P.json" /usr/local/etc/groupn/sing-box.json

cat > $D/groupn.sing-box.plist <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>groupn.sing-box</string>
  <key>ProgramArguments</key><array><string>/usr/local/bin/sing-box</string><string>run</string><string>-c</string><string>/usr/local/etc/groupn/sing-box.json</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>2</integer>
  <key>StandardErrorPath</key><string>/var/log/groupn.sing-box.log</string>
  <key>StandardOutPath</key><string>/var/log/groupn.sing-box.log</string>
</dict></plist>
EOF
cat > $D/groupn.wgframe.plist <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>groupn.wgframe</string>
  <key>ProgramArguments</key><array><string>/usr/local/bin/wgframe</string><string>client</string><string>-udp</string><string>127.0.0.1:51821</string><string>-tcp</string><string>127.0.0.1:7000</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>2</integer>
  <key>StandardErrorPath</key><string>/var/log/groupn.wgframe.log</string>
  <key>StandardOutPath</key><string>/var/log/groupn.wgframe.log</string>
</dict></plist>
EOF
chown root:wheel $D/groupn.*.plist; chmod 644 $D/groupn.*.plist
launchctl bootstrap system $D/groupn.sing-box.plist
launchctl bootstrap system $D/groupn.wgframe.plist
sleep 1
launchctl print system/groupn.sing-box | grep -m1 'state ='
launchctl print system/groupn.wgframe  | grep -m1 'state ='
echo "profile '$P' installed; starts at boot. Logs: /var/log/groupn.*.log"

//! gen.py's text files other than configs: systemd units, the CDN firewall and the macOS
//! installer for nodes.

use shared::{
    CdnPort,
    method::{FRAME_PORT, LOCAL_FRAME_UDP_PORT, LOCAL_SING_BOX_TCP_PORT, WG_PORT},
};

/// Cloudflare's IPv4 ranges (https://www.cloudflare.com/ips-v4), as gen.py lists them.
const CLOUDFLARE_V4: [&str; 15] = [
    "173.245.48.0/20",
    "103.21.244.0/22",
    "103.22.200.0/22",
    "103.31.4.0/22",
    "141.101.64.0/18",
    "108.162.192.0/18",
    "190.93.240.0/20",
    "188.114.96.0/20",
    "197.234.240.0/22",
    "198.41.128.0/17",
    "162.158.0.0/15",
    "104.16.0.0/13",
    "104.24.0.0/14",
    "172.64.0.0/13",
    "131.0.72.0/22",
];

/// A unit that keeps one command running from boot (gen.py's `unit`).
pub(crate) fn unit(description: &str, command: &str) -> String {
    format!(
        "[Unit]\nDescription={description}\nAfter=network-online.target\n\
         Wants=network-online.target\n\n[Service]\nExecStart={command}\nRestart=always\n\
         RestartSec=2\nLimitNOFILE=65535\n\n[Install]\nWantedBy=multi-user.target\n"
    )
}

pub(crate) fn server_wgframe_unit() -> String {
    unit(
        "wgframe server (TCP stream -> WireGuard)",
        &format!(
            "/usr/local/bin/wgframe server -tcp 127.0.0.1:{FRAME_PORT} -udp 127.0.0.1:{WG_PORT}"
        ),
    )
}

pub(crate) fn server_sing_box_unit() -> String {
    unit(
        "sing-box REALITY",
        "/usr/local/bin/sing-box run -c /etc/groupn/sing-box.json",
    )
}

pub(crate) fn client_wgframe_unit() -> String {
    unit(
        "wgframe client (WireGuard -> TCP stream)",
        &format!(
            "/usr/local/bin/wgframe client -udp 127.0.0.1:{LOCAL_FRAME_UDP_PORT} \
             -tcp 127.0.0.1:{LOCAL_SING_BOX_TCP_PORT}"
        ),
    )
}

pub(crate) fn client_sing_box_unit() -> String {
    unit(
        "sing-box REALITY client (profile: /etc/groupn/sing-box.json -> lan|internet|full)",
        "/usr/local/bin/sing-box run -c /etc/groupn/sing-box.json",
    )
}

/// Lets only Cloudflare open the CDN origin port, so probes of the server's address cannot
/// see it.
pub(crate) fn cdn_firewall(port: CdnPort) -> String {
    let port = port.get();
    let allow: String = CLOUDFLARE_V4
        .iter()
        .map(|range| format!("  iptables -A GROUPN_CDN -s {range} -j ACCEPT\n"))
        .collect();
    format!(
        "#!/bin/sh\n# usage: cdn-firewall.sh up|down\ndown() {{\n\
         \x20 iptables -D INPUT -p tcp --dport {port} -j GROUPN_CDN 2>/dev/null\n\
         \x20 iptables -F GROUPN_CDN 2>/dev/null; iptables -X GROUPN_CDN 2>/dev/null\n\
         \x20 ip6tables -D INPUT -p tcp --dport {port} -j DROP 2>/dev/null\n\
         \x20 true\n}}\nup() {{\n  down\n  iptables -N GROUPN_CDN\n{allow}\
         \x20 iptables -A GROUPN_CDN -j DROP\n\
         \x20 iptables -I INPUT -p tcp --dport {port} -j GROUPN_CDN\n\
         \x20 ip6tables -I INPUT -p tcp --dport {port} -j DROP 2>/dev/null\n\
         \x20 true\n}}\n\
         case \"$1\" in up) up ;; down) down ;; *) echo \"usage: $0 up|down\"; exit 1 ;; esac\n"
    )
}

pub(crate) const CDN_FIREWALL_UNIT: &str = "[Unit]\n\
    Description=Allow only Cloudflare to reach the CDN origin port\n\
    Before=sing-box.service\n\n\
    [Service]\nType=oneshot\nRemainAfterExit=yes\n\
    ExecStart=/etc/groupn/cdn-firewall.sh up\n\
    ExecStop=/etc/groupn/cdn-firewall.sh down\n\n\
    [Install]\nWantedBy=multi-user.target\n";

/// gen.py's firewall unit ordered before the hub server instead of sing-box.
pub(crate) fn hub_cdn_firewall_unit() -> String {
    CDN_FIREWALL_UNIT.replace("Before=sing-box.service", "Before=groupn-hub.service")
}

/// A launchd daemon that keeps one command running from boot.
fn plist(label: &str, arguments: &[&str]) -> String {
    let arguments: String = arguments
        .iter()
        .map(|argument| format!("<string>{argument}</string>"))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         \x20 <key>Label</key><string>{label}</string>\n\
         \x20 <key>ProgramArguments</key><array>{arguments}</array>\n\
         \x20 <key>RunAtLoad</key><true/>\n\
         \x20 <key>KeepAlive</key><true/>\n\
         \x20 <key>ThrottleInterval</key><integer>2</integer>\n\
         \x20 <key>StandardErrorPath</key><string>/var/log/{label}.log</string>\n\
         \x20 <key>StandardOutPath</key><string>/var/log/{label}.log</string>\n\
         </dict></plist>\n"
    )
}

const MACOS_INSTALL_HEAD: &str = r##"#!/bin/bash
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
"##;

const MACOS_INSTALL_TAIL: &str = r##"EOF
chown root:wheel $D/groupn.*.plist; chmod 644 $D/groupn.*.plist
launchctl bootstrap system $D/groupn.sing-box.plist
launchctl bootstrap system $D/groupn.wgframe.plist
sleep 1
launchctl print system/groupn.sing-box | grep -m1 'state ='
launchctl print system/groupn.wgframe  | grep -m1 'state ='
echo "profile '$P' installed; starts at boot. Logs: /var/log/groupn.*.log"
"##;

/// The installer for macOS nodes: sing-box and wgframe as launchd daemons.
pub(crate) fn macos_install() -> String {
    let sing_box = plist(
        "groupn.sing-box",
        &[
            "/usr/local/bin/sing-box",
            "run",
            "-c",
            "/usr/local/etc/groupn/sing-box.json",
        ],
    );
    let udp = format!("127.0.0.1:{LOCAL_FRAME_UDP_PORT}");
    let tcp = format!("127.0.0.1:{LOCAL_SING_BOX_TCP_PORT}");
    let wgframe = plist(
        "groupn.wgframe",
        &[
            "/usr/local/bin/wgframe",
            "client",
            "-udp",
            &udp,
            "-tcp",
            &tcp,
        ],
    );
    format!(
        "{MACOS_INSTALL_HEAD}{sing_box}EOF\ncat > $D/groupn.wgframe.plist <<'EOF'\n\
         {wgframe}{MACOS_INSTALL_TAIL}"
    )
}

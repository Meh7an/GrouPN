//! The host survey's report (v0.3 M1.1): what `groupn hub survey` finds on a VPS before anything
//! is installed, read without root. M1.2's planner decides from it.
//!
//! Every field the survey could not read is `None` or empty, never a guess; an inferred value
//! says so (see [`OwnerEvidence`]).

use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::{
    api::SERVER_PORT,
    method::{FRAME_PORT, REALITY_PORT, WG_PORT},
    setup::SetupRecord,
    time::Timestamp,
};

/// The report's format; it changes with any field's meaning.
pub const SURVEY_FORMAT: u32 = 1;

/// The REALITY target the survey tries when none is given, `groupn-server init`'s default.
pub const DEFAULT_REALITY_TARGET: &str = "www.microsoft.com";

/// The plain HTTP port, which ACME and redirects need.
pub const HTTP_PORT: u16 = 80;

/// The ports a hub needs, with the protocol of each: REALITY and HTTP, the companion, and the
/// hub's loopback wgframe and WireGuard ports.
pub const HUB_PORTS: [(Transport, u16); 5] = [
    (Transport::Tcp, REALITY_PORT),
    (Transport::Tcp, HTTP_PORT),
    (Transport::Tcp, SERVER_PORT),
    (Transport::Tcp, FRAME_PORT),
    (Transport::Udp, WG_PORT),
];

/// Everything one survey found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurveyReport {
    /// [`SURVEY_FORMAT`] when written.
    pub format: u32,
    /// The SSH destination as the operator gave it, such as `oracle`.
    pub host: String,
    /// When the survey ran, by the operator's clock.
    pub surveyed_at: Timestamp,
    pub system: System,
    pub provider: Provider,
    /// Every listening TCP socket and bound UDP socket, loopback included.
    pub listeners: Vec<Listener>,
    pub web_servers: Vec<WebServer>,
    pub containers: Containers,
    pub vpn_stacks: Vec<VpnStack>,
    /// An existing GrouPN hub or companion; `None` when nothing of it is installed.
    pub groupn: Option<GroupnInstall>,
    pub firewall: Firewall,
    pub sudo: Sudo,
    pub forwarding: Forwarding,
    pub reality: RealityProbe,
    /// The systemd units the survey looks at (web, VPN, container, firewall, clock, GrouPN).
    pub units: Vec<Unit>,
    /// The installed packages among those the survey looks at.
    pub packages: Vec<Package>,
    /// What the survey could not read, and other caveats, one sentence each.
    pub notes: Vec<String>,
}

impl SurveyReport {
    /// Returns the listeners on `port` for `transport`.
    pub fn listeners_on(&self, transport: Transport, port: u16) -> Vec<&Listener> {
        self.listeners
            .iter()
            .filter(|listener| listener.transport == transport && listener.port == port)
            .collect()
    }
}

/// The operating system and the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct System {
    /// `uname -sr`.
    pub kernel: Option<String>,
    /// os-release's `ID`, such as `ubuntu` or `fedora`.
    pub os_id: Option<String>,
    /// os-release's `VERSION_ID`.
    pub os_version: Option<String>,
    /// os-release's `PRETTY_NAME`.
    pub os_name: Option<String>,
    /// `uname -m`, such as `x86_64` or `aarch64`.
    pub arch: Option<String>,
    /// PID 1's name, such as `systemd`.
    pub init: Option<String>,
    /// `systemd-detect-virt`, such as `kvm`; `none` on bare metal.
    pub virtualization: Option<String>,
    pub memory_total_mib: Option<u64>,
    pub memory_available_mib: Option<u64>,
    /// `/`, and `/var` and `/opt` when they are separate mounts.
    pub disks: Vec<Disk>,
    pub clock: Clock,
    /// The account the survey ran as.
    pub user: Option<String>,
    pub uid: Option<u32>,
    pub groups: Vec<String>,
}

/// One mounted filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub mount: String,
    pub size_mib: u64,
    pub available_mib: u64,
}

/// Clock synchronization, which REALITY's timestamp check needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    /// timedatectl's `NTPSynchronized`.
    pub synchronized: Option<bool>,
    /// timedatectl's `NTP` (a time service is enabled).
    pub ntp_enabled: Option<bool>,
    /// How far the host's clock is from the operator's, in seconds; 0 when the difference fits
    /// within the SSH round trip.
    pub offset_seconds: Option<i64>,
}

/// The cloud provider, from DMI and cloud-init.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub kind: Option<ProviderKind>,
    /// DMI's `sys_vendor`.
    pub vendor: Option<String>,
    /// DMI's `product_name`.
    pub product: Option<String>,
    /// `cloud-id`, such as `oracle` or `aws`.
    pub cloud_id: Option<String>,
}

/// Providers whose defaults the planner knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Oracle,
    Aws,
    Google,
    Azure,
    Hetzner,
    DigitalOcean,
    Other,
}

/// A transport protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Tcp,
    Udp,
}

/// One listening socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listener {
    pub transport: Transport,
    pub address: IpAddr,
    pub port: u16,
    /// The socket's owning account, from the kernel's socket table.
    pub user: Option<String>,
    /// The owning process, when the survey could see or infer it.
    pub owner: Option<PortOwner>,
}

/// The process that owns a socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortOwner {
    /// The process name, such as `nginx` or `groupn-hub`.
    pub process: String,
    pub pid: Option<u32>,
    pub evidence: OwnerEvidence,
    /// What the owner was taken from, in a few words.
    pub basis: String,
}

/// How sure the survey is of an owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerEvidence {
    /// The socket is one of the process's open files (only the survey account's own processes).
    Seen,
    /// From the socket's account and the processes, units and configs readable without root.
    Inferred,
}

/// A web server or TCP proxy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebServer {
    pub kind: WebServerKind,
    pub version: Option<String>,
    /// A process or an active unit of it.
    pub running: bool,
    /// The sites and listeners its readable config files declare.
    pub sites: Vec<Site>,
    /// Config files it has that the survey account cannot read.
    pub unreadable: Vec<String>,
    /// What a stream front needs to know about nginx (v0.3 M1.3); nginx only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nginx: Option<NginxFacts>,
}

/// What nginx's build and readable config say about putting a stream front on its port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NginxFacts {
    /// How nginx has its stream module with `ssl_preread`, from `nginx -V`; `None` when it
    /// could not be read.
    pub stream: Option<StreamModule>,
    /// Readable files with a `stream` block.
    pub stream_blocks: Vec<String>,
    /// Readable files that set the client's address themselves (`real_ip_header`,
    /// `set_real_ip_from`).
    pub real_ip: Vec<String>,
}

/// nginx's stream module with `ssl_preread`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StreamModule {
    /// Compiled into the binary.
    BuiltIn,
    /// A module file nginx loads; `file` is where the survey found it, `None` when the
    /// distribution's package for it is not installed.
    Dynamic { file: Option<String> },
    /// Not built.
    Absent,
}

/// The web servers and proxies the survey knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebServerKind {
    Nginx,
    Caddy,
    Apache,
    Haproxy,
    Traefik,
}

/// One config file's sites: an nginx or Apache file's names and listen lines, a Caddyfile's
/// site addresses, HAProxy's frontends and binds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub file: String,
    pub names: Vec<String>,
    pub listens: Vec<String>,
}

/// Container engines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Containers {
    pub docker: Option<ContainerEngine>,
    pub podman: Option<ContainerEngine>,
}

/// One container engine.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerEngine {
    pub version: Option<String>,
    pub running: bool,
    /// Whether the survey account could list the containers (docker: the socket's group).
    pub listed: bool,
    pub containers: Vec<Container>,
    /// Host ports a docker-proxy process publishes, readable even when the socket is not.
    pub published_ports: Vec<u16>,
}

/// One container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    pub name: String,
    pub image: Option<String>,
    /// The engine's port column, such as `0.0.0.0:443->443/tcp`.
    pub ports: Option<String>,
}

/// Another VPN or proxy stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VpnStack {
    pub kind: VpnKind,
    pub version: Option<String>,
    pub running: bool,
    pub units: Vec<String>,
    /// WireGuard's interfaces.
    pub interfaces: Vec<String>,
    /// Ports and REALITY targets its readable config declares, as the config lines read.
    pub config: Vec<String>,
    /// GrouPN's own hub uses it (the hub's `wg0`), so it is no other stack.
    pub part_of_groupn: bool,
}

/// The VPN stacks and panels the survey knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VpnKind {
    Xray,
    SingBox,
    V2ray,
    Hysteria,
    WireGuard,
    OpenVpn,
    /// The x-ui or 3x-ui panel.
    XUi,
    Marzban,
    Outline,
    /// Tailscale, whose routes and firewall rules sit beside a hub's.
    Tailscale,
    /// SoftEther VPN Server, which listens on 443, 992, 1194 and 5555 by default.
    SoftEther,
    /// strongSwan or Libreswan (IPsec, UDP 500 and 4500), with xl2tpd for L2TP.
    Ipsec,
}

/// An existing GrouPN install.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupnInstall {
    /// The `groupn-server` package's version.
    pub server_version: Option<String>,
    /// `groupn-hub --version`.
    pub hub_version: Option<String>,
    /// Its units (`groupn-server`, `groupn-hub`, `wg-quick@wg0`).
    pub units: Vec<Unit>,
    /// Its data and config paths that exist.
    pub paths: Vec<PathEntry>,
    /// What the last `groupn hub setup` left, when one ran (v0.3 M1.2).
    #[serde(default)]
    pub setup: Option<SetupRecord>,
}

/// A path that exists on the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathEntry {
    pub path: String,
    pub directory: bool,
    /// Readable by the survey account.
    pub readable: bool,
}

/// A systemd unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub name: String,
    /// `active`, `inactive`, `failed`, ...; `None` for a unit file that is not loaded.
    pub active: Option<String>,
    /// The sub-state, such as `running` or `exited`.
    pub sub: Option<String>,
    /// The unit file's state, such as `enabled` or `disabled`.
    pub enabled: Option<String>,
}

impl Unit {
    /// Whether the unit is active.
    pub fn is_active(&self) -> bool {
        self.active.as_deref() == Some("active")
    }
}

/// An installed package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub name: String,
    pub version: String,
}

/// Host firewalls, as far as they can be seen without root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Firewall {
    pub tools: Vec<FirewallTool>,
    /// The saved iptables rules (`/etc/iptables/rules.v4`, `/etc/sysconfig/iptables`), which
    /// load at boot; the live rules need root.
    pub saved_rules: Option<SavedRules>,
}

/// One firewall tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirewallTool {
    pub kind: FirewallKind,
    /// Its unit is active, or (ufw) its config says `ENABLED=yes`; `None` when unknown.
    pub active: Option<bool>,
    /// Firewalld's zone settings or ufw's switch, as read.
    pub details: Vec<String>,
}

/// The firewall tools the survey knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallKind {
    Nftables,
    Iptables,
    Ufw,
    Firewalld,
}

/// What a saved iptables file does to inbound and forwarded traffic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedRules {
    pub file: String,
    /// The INPUT chain's final REJECT or DROP for everything, such as Oracle's
    /// `-A INPUT -j REJECT --reject-with icmp-host-prohibited`.
    pub input_catch_all: Option<String>,
    /// The FORWARD chain's REJECT or DROP for everything, which stops device-to-device traffic
    /// through a hub.
    pub forward_catch_all: Option<String>,
    /// TCP ports the INPUT chain accepts before its catch-all.
    pub input_open_tcp: Vec<u16>,
    /// UDP ports the INPUT chain accepts before its catch-all.
    pub input_open_udp: Vec<u16>,
}

/// Whether the survey account could run `sudo -n true`, judged without running sudo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sudo {
    pub verdict: SudoVerdict,
    pub installed: bool,
    /// The facts behind the verdict, one sentence each.
    pub evidence: Vec<String>,
}

/// The sudo verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SudoVerdict {
    /// The survey ran as root.
    Root,
    /// A readable rule or cloud-init's default user gives this account NOPASSWD.
    Likely,
    /// The account is in an admin group, but a password may be asked.
    Possible,
    /// No admin group and no readable rule. A per-user rule such as cloud-init's
    /// `/etc/sudoers.d/90-cloud-init-users` is readable only by root, so this is not a no.
    Unknown,
    /// sudo is not installed.
    NotInstalled,
}

/// IPv4 forwarding, which a hub needs for device-to-device traffic.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forwarding {
    /// The effective `net.ipv4.ip_forward`.
    pub ipv4: Option<bool>,
    /// sysctl.d and sysctl.conf lines that set it, as `file: line`.
    pub persisted: Vec<String>,
    pub apparmor: AppArmor,
}

/// AppArmor, whose `wg-quick//sysctl` profile on Ubuntu 26.04 denies wg-quick's
/// `sysctl -w net.ipv4.ip_forward=1` (v0.3 M0.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppArmor {
    pub enabled: Option<bool>,
    /// Profile files that define a `wg-quick` profile.
    pub wg_quick_profiles: Vec<String>,
    /// Where the kernel log was read (`journal` or `kern.log`); `None` when it was unreadable.
    pub log_source: Option<String>,
    /// The latest denials of `ip_forward` in this boot's kernel log, at most three.
    pub ip_forward_denials: Vec<String>,
}

/// Whether the REALITY target answers from the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RealityProbe {
    pub target: String,
    /// Its IPv4 addresses as the host resolves them.
    pub addresses: Vec<Ipv4Addr>,
    /// `curl` or `openssl`; `None` when the host has neither.
    pub tool: Option<String>,
    /// A TLS 1.3 handshake completed.
    pub tls13: Option<bool>,
    /// The target spoke HTTP/2 (ALPN h2).
    pub http2: Option<bool>,
    /// The certificate verified against the host's trust store.
    pub certificate_valid: Option<bool>,
    pub connect_ms: Option<u32>,
    /// From the start to the end of the TLS handshake.
    pub handshake_ms: Option<u32>,
    /// What failed, in a few words.
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hub_ports_when_listed_are_distinct() {
        let mut ports = HUB_PORTS.to_vec();
        ports.sort_unstable();
        ports.dedup();
        assert_eq!(ports.len(), HUB_PORTS.len());
    }
}

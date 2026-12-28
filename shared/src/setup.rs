//! A hub setup over SSH (v0.3 M1.2): the plan `groupn hub setup` makes from a survey and shows,
//! which `groupn-server setup` then applies as root on the host, and what it reports back.
//!
//! The plan names everything that changes, so the operator approves exactly what runs: the
//! release and how it is installed, the hub to set up or keep, forwarding and the host firewall.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddrV4},
};

use serde::{Deserialize, Serialize};

use crate::{
    keys::{RealityPublicKey, ShortId, VlessUuid},
    net::{DomainName, Overlay},
};

/// The plan's and the outcome's format; it changes with any field's meaning. 2: the nginx
/// front (v0.3 M1.3).
pub const SETUP_FORMAT: u32 = 2;

/// Where `groupn-server setup` keeps each run's backup, one folder per run.
pub const BACKUP_ROOT: &str = "/var/backups/groupn";

/// The line before the outcome's JSON on the setup's standard output.
pub const OUTCOME_MARKER: &str = "GROUPN-SETUP-OUTCOME";

/// Where a finished setup records what it left, readable without root.
pub const SETUP_RECORD: &str = "/etc/groupn/setup.json";

/// What a finished setup left on the host, written as one line of JSON to [`SETUP_RECORD`] so
/// that the next survey sees what root alone could read, such as the firewall's rules. It
/// holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupRecord {
    /// The release installed.
    pub version: String,
    pub interface: String,
    pub overlay: Overlay,
    pub reality_port: u16,
    /// Every firewall opening a setup made, the earlier runs' too.
    pub firewall: Vec<FirewallOpening>,
    /// The forwarding file is in place.
    pub forwarding: bool,
    /// The nginx front a setup put before the hub, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<NginxFront>,
}

/// What one setup run does to a host, in the order it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupPlan {
    /// [`SETUP_FORMAT`] when written.
    pub format: u32,
    /// The SSH destination as the operator gave it.
    pub host: String,
    /// The release to install; its files are staged and checked before anything runs.
    pub release: Release,
    /// How the release is installed; `None` when the host runs it already.
    pub install: Option<Install>,
    /// A new hub to set up, or the hub that is there kept as it is.
    pub hub: HubChange,
    /// Writes and loads the forwarding `sysctl.d` file.
    pub forwarding: bool,
    /// Host firewall openings for the REALITY port.
    pub firewall: Vec<FirewallOpening>,
    /// nginx's stream module put on the public port before the new hub, which then listens on
    /// a loopback port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<NginxFront>,
    /// Steps only the operator can take, such as a cloud provider's security list; shown, and
    /// the final dial waits for the operator to say they are done.
    pub operator_steps: Vec<String>,
    /// What the operator should know but changes nothing, one sentence each.
    pub notes: Vec<String>,
}

impl SetupPlan {
    /// Whether the plan changes nothing on the host: the second run of a finished setup.
    pub fn changes_nothing(&self) -> bool {
        self.install.is_none()
            && self.hub == HubChange::Keep
            && !self.forwarding
            && self.firewall.is_empty()
            && self.front.is_none()
    }
}

/// nginx's stream module in front of the hub, when nginx already serves HTTPS sites on the
/// public port: TLS connections whose server name is the hub's REALITY name go to the hub, the
/// rest to the sites, which move to a loopback port and get the client's address through the
/// PROXY protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NginxFront {
    /// The name REALITY borrows, which devices send.
    pub sni: DomainName,
    /// The public port nginx keeps, 443.
    pub public_port: u16,
    /// Where the sites listen on `127.0.0.1` behind the front.
    pub sites_port: u16,
    /// A stream listener on `127.0.0.1` that takes the PROXY header off before the hub, which
    /// does not read it.
    pub hop_port: u16,
    /// Where the hub listens on `127.0.0.1`.
    pub hub_port: u16,
    /// The stream module's file, loaded at the top of `nginx.conf` unless nginx loads it
    /// already; `None` when nginx has it built in.
    pub module: Option<String>,
}

impl NginxFront {
    /// The hub's own listening address.
    pub const fn hub_listen(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.hub_port)
    }
}

impl fmt::Display for NginxFront {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "nginx's stream module takes TCP {public} and sends {sni} to the hub on \
             127.0.0.1:{hub} (through 127.0.0.1:{hop}, which drops the PROXY header); every \
             other name goes to the sites, whose `listen {public}` lines move to \
             127.0.0.1:{sites} with proxy_protocol, so they still see the client's address",
            public = self.public_port,
            sni = self.sni,
            hub = self.hub_port,
            hop = self.hop_port,
            sites = self.sites_port,
        )
    }
}

/// The listen parameters a front carries over to the sites' loopback port. Anything else, such
/// as `reuseport` or `quic`, binds per address and port, so it is refused rather than guessed.
const FRONT_KEPT_PARAMETERS: [&str; 4] = ["ssl", "http2", "default_server", "default"];

/// How a stream front treats one nginx `listen`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontListen {
    /// Another port, or a Unix socket: left as it is.
    Other,
    /// On the public port, in a form the front moves, with the parameters it keeps.
    Movable { ipv6: bool, parameters: Vec<String> },
    /// On the public port, in a form the front does not move: another address, or another
    /// parameter.
    Refused,
}

/// The host part and the port of a `listen` directive's arguments, such as `[::]:443 ssl`;
/// `None` for a Unix socket or an address without a port.
fn listen_address(arguments: &str) -> Option<(&str, u16)> {
    let address = arguments.split_whitespace().next().unwrap_or_default();
    let (host, port) = match address.rsplit_once(':') {
        _ if address.starts_with("unix:") => return None,
        Some(split) => split,
        None if address.bytes().all(|byte| byte.is_ascii_digit()) => ("", address),
        None => return None,
    };
    Some((host, port.parse().ok()?))
}

/// The TCP port a `listen` directive's arguments name, if any.
pub fn listen_port(arguments: &str) -> Option<u16> {
    listen_address(arguments).map(|(_, port)| port)
}

/// Reads a `listen` directive's arguments, such as `[::]:443 ssl`, against the public `port`.
pub fn front_listen(arguments: &str, port: u16) -> FrontListen {
    let Some((host, listen_port)) = listen_address(arguments) else {
        return FrontListen::Other;
    };
    if listen_port != port {
        return FrontListen::Other;
    }
    let words = arguments.split_whitespace().skip(1);
    let ipv6 = match host {
        "" | "*" | "0.0.0.0" => false,
        "[::]" => true,
        _ => return FrontListen::Refused,
    };
    let mut parameters = Vec::new();
    for word in words {
        if FRONT_KEPT_PARAMETERS.contains(&word) {
            parameters.push(word.to_owned());
        } else if !(ipv6 && word.starts_with("ipv6only=")) {
            return FrontListen::Refused;
        }
    }
    FrontListen::Movable { ipv6, parameters }
}

/// A release's files the setup needs, with the SHA-256 the signed `SHA256SUMS` gives each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    /// Such as `0.2.7`.
    pub version: String,
    pub files: Vec<ReleaseFile>,
}

/// One release file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseFile {
    /// The asset's name, such as `groupn-server_0.2.7-1_arm64.deb`.
    pub name: String,
    /// Lowercase hex.
    pub sha256: String,
}

/// How the release is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Install {
    /// The `.deb` through apt, which brings its dependencies.
    Deb { file: String },
    /// The `.rpm` through dnf, which brings its dependencies.
    Rpm { file: String },
    /// The static binaries from the two tarballs into `/usr/local/bin`, the companion's unit
    /// written by the setup, and the dependencies through the distribution's manager.
    Tarball {
        server: String,
        hub: String,
        dependencies: Dependencies,
    },
}

impl Install {
    /// The release files this install uses.
    pub fn files(&self) -> Vec<&str> {
        match self {
            Self::Deb { file } | Self::Rpm { file } => vec![file],
            Self::Tarball { server, hub, .. } => vec![server, hub],
        }
    }
}

/// Packages a tarball install needs, installed only where missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependencies {
    pub manager: PackageManager,
    pub packages: Vec<String>,
}

/// The distribution's package manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Apt,
    Dnf,
    Pacman,
}

impl PackageManager {
    /// The command line that installs `packages` without asking, skipping those installed.
    pub fn install_command(self, packages: &[String]) -> Vec<String> {
        let head: &[&str] = match self {
            Self::Apt => &[
                "apt-get",
                "-o",
                "DPkg::Lock::Timeout=300",
                "install",
                "-y",
                "--no-install-recommends",
            ],
            Self::Dnf => &["dnf", "install", "-y"],
            Self::Pacman => &["pacman", "-S", "--needed", "--noconfirm"],
        };
        head.iter()
            .map(|word| (*word).to_owned())
            .chain(packages.iter().cloned())
            .collect()
    }
}

impl fmt::Display for PackageManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Pacman => "pacman",
        })
    }
}

/// The hub the setup leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HubChange {
    /// `groupn-server init` sets up a new hub.
    Fresh(Box<FreshHub>),
    /// The hub that is there stays, with its database, keys, overlay and interface.
    Keep,
}

/// What `groupn-server init` is given for a new hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreshHub {
    /// The public IPv4 address devices dial.
    pub address: Ipv4Addr,
    pub sni: DomainName,
    pub overlay: Overlay,
    /// The WireGuard interface's name: `wg0`, or `groupn0` where `wg0` is taken.
    pub interface: String,
    pub reality_port: u16,
    /// `NAME:node|app|android:HOST`, as `init --peer` takes them in every release.
    pub peers: Vec<String>,
    /// OpenSSH public key lines.
    pub admin_keys: Vec<String>,
}

/// One host firewall opening for TCP `port`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FirewallOpening {
    /// `ufw allow PORT/tcp`.
    Ufw { port: u16 },
    /// `firewall-cmd --permanent --add-port=PORT/tcp`, then a reload.
    Firewalld { port: u16 },
    /// An ACCEPT for `port` inserted before the INPUT catch-all of a saved iptables file and
    /// into the live rules, and with `forward`, an ACCEPT between the hub's devices before the
    /// FORWARD catch-all.
    Iptables {
        file: String,
        port: u16,
        forward: bool,
    },
}

impl fmt::Display for FirewallOpening {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ufw { port } => write!(f, "ufw allow {port}/tcp"),
            Self::Firewalld { port } => write!(
                f,
                "firewall-cmd --permanent --add-port={port}/tcp, then firewall-cmd --reload"
            ),
            Self::Iptables {
                file,
                port,
                forward,
            } => {
                write!(
                    f,
                    "accept TCP {port} before the INPUT catch-all, in {file} and live"
                )?;
                if *forward {
                    f.write_str("; accept forwarding between the hub's devices the same way")?;
                }
                Ok(())
            }
        }
    }
}

/// What a setup run did, which `groupn-server setup` prints after [`OUTCOME_MARKER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupOutcome {
    /// [`SETUP_FORMAT`] when written.
    pub format: u32,
    /// The folder the run's backup is in.
    pub backup: String,
    /// What ran, one line per step.
    pub done: Vec<String>,
    /// The hub as it now runs.
    pub hub: HubFacts,
    /// A new hub's device bundles, for the operator to carry to the devices.
    pub bundles: Vec<IssuedBundle>,
}

/// The facts the final checks need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubFacts {
    /// `groupn-server --version` after the run.
    pub version: String,
    pub overlay: Overlay,
    pub interface: String,
    /// The effective `net.ipv4.ip_forward`.
    pub forwarding: bool,
    /// What a REALITY dial from the operator's machine needs.
    pub dial: DialFacts,
}

/// A REALITY dial's parameters, with one active peer's VLESS id so the hub answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialFacts {
    pub address: Ipv4Addr,
    pub port: u16,
    pub sni: DomainName,
    pub public_key: RealityPublicKey,
    pub short_id: ShortId,
    pub uuid: VlessUuid,
}

/// One bundle file a fresh setup wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssuedBundle {
    pub peer: String,
    /// The file's name, such as `lab-01.groupn`.
    pub file_name: String,
    /// The file as written; it holds the device's private keys.
    pub contents: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> SetupPlan {
        SetupPlan {
            format: SETUP_FORMAT,
            host: "lab".to_owned(),
            release: Release {
                version: "0.2.7".to_owned(),
                files: vec![ReleaseFile {
                    name: "groupn-server_0.2.7-1_amd64.deb".to_owned(),
                    sha256: "ab".repeat(32),
                }],
            },
            install: Some(Install::Deb {
                file: "groupn-server_0.2.7-1_amd64.deb".to_owned(),
            }),
            hub: HubChange::Keep,
            forwarding: true,
            firewall: vec![FirewallOpening::Iptables {
                file: "/etc/iptables/rules.v4".to_owned(),
                port: 443,
                forward: true,
            }],
            front: None,
            operator_steps: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn front() -> NginxFront {
        NginxFront {
            sni: "www.microsoft.com".parse().unwrap(),
            public_port: 443,
            sites_port: 4443,
            hop_port: 8444,
            hub_port: 8443,
            module: Some("/usr/lib/nginx/modules/ngx_stream_module.so".to_owned()),
        }
    }

    #[test]
    fn test_a_front_round_trips_and_a_plan_without_one_leaves_it_out() {
        let mut plan = plan();
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains("front"), "{json}");
        plan.front = Some(front());
        let json = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<SetupPlan>(&json).unwrap(), plan);
        assert_eq!(front().hub_listen().to_string(), "127.0.0.1:8443");
    }

    #[test]
    fn test_plan_round_trips_and_names_its_kinds() {
        let plan = plan();
        let json = serde_json::to_string(&plan).unwrap();
        assert!(json.contains(r#""kind":"deb""#), "{json}");
        assert!(json.contains(r#""kind":"iptables""#), "{json}");
        assert!(json.contains(r#""hub":{"kind":"keep"}"#), "{json}");
        assert_eq!(serde_json::from_str::<SetupPlan>(&json).unwrap(), plan);
    }

    #[test]
    fn test_plan_changes_nothing_only_without_any_step() {
        let mut plan = plan();
        assert!(!plan.changes_nothing());
        plan.install = None;
        plan.forwarding = false;
        plan.firewall.clear();
        assert!(plan.changes_nothing());
        plan.front = Some(front());
        assert!(!plan.changes_nothing());
        plan.front = None;
        plan.notes.push("a note changes nothing".to_owned());
        assert!(plan.changes_nothing());
    }

    #[test]
    fn test_front_moves_plain_listens_on_its_port_and_refuses_the_rest() {
        let movable = |ipv6, parameters: &[&str]| FrontListen::Movable {
            ipv6,
            parameters: parameters.iter().map(|word| (*word).to_owned()).collect(),
        };
        for (arguments, expected) in [
            ("443 ssl", movable(false, &["ssl"])),
            (
                "*:443 ssl http2 default_server",
                movable(false, &["ssl", "http2", "default_server"]),
            ),
            ("0.0.0.0:443", movable(false, &[])),
            ("[::]:443 ssl ipv6only=on", movable(true, &["ssl"])),
            ("443 ssl reuseport", FrontListen::Refused),
            ("443 quic", FrontListen::Refused),
            ("203.0.113.10:443 ssl", FrontListen::Refused),
            ("443 ipv6only=on", FrontListen::Refused),
            ("80", FrontListen::Other),
            ("[::]:80", FrontListen::Other),
            ("127.0.0.1:4443 ssl", FrontListen::Other),
            ("unix:/run/nginx.sock", FrontListen::Other),
            ("localhost", FrontListen::Other),
        ] {
            assert_eq!(front_listen(arguments, 443), expected, "{arguments}");
        }
    }

    #[test]
    fn test_package_managers_install_only_what_is_missing() {
        let packages = vec!["wireguard-tools".to_owned(), "iptables".to_owned()];
        assert_eq!(
            PackageManager::Pacman.install_command(&packages).join(" "),
            "pacman -S --needed --noconfirm wireguard-tools iptables"
        );
        assert_eq!(
            PackageManager::Apt.install_command(&packages)[..5],
            ["apt-get", "-o", "DPkg::Lock::Timeout=300", "install", "-y"]
        );
    }
}

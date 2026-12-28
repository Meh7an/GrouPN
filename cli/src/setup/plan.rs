//! The planner: from a survey and what the operator asked, the plan `groupn-server setup`
//! applies, or the reason there is none. It reads the report only, so it runs the same on
//! every survey fixture.

use std::{collections::BTreeMap, fmt, net::Ipv4Addr};

use shared::{
    DomainName, Ipv4Network, Overlay,
    method::REALITY_PORT,
    setup::{
        Dependencies, FirewallOpening, FreshHub, FrontListen, HubChange, Install, NginxFront,
        PackageManager, Release, ReleaseFile, SETUP_FORMAT, SetupPlan, SetupRecord, front_listen,
        listen_port,
    },
    survey::{
        FirewallKind, ProviderKind, StreamModule, SudoVerdict, SurveyReport, Transport, VpnKind,
        WebServerKind,
    },
};

/// The least free space on `/` a setup starts with: the release, its unpacked binaries, the
/// backup and the package manager's work.
const MIN_FREE_MIB: u64 = 300;

/// Below this, the plan says the disk is tight.
const TIGHT_FREE_MIB: u64 = 2048;

/// The ports REALITY moves to, in this order, when 443 is taken by something other than an
/// nginx the front can go before, or `--port` asks.
const OTHER_PORTS: [u16; 6] = [8443, 2053, 2083, 2087, 2096, 9443];

/// Behind nginx's front, the loopback ports the sites, the hub and the PROXY hop take: the
/// first free of each, each different.
const FRONT_SITES_PORTS: [u16; 3] = [4443, 10443, 14443];
const FRONT_HUB_PORTS: [u16; 3] = [8443, 9443, 18443];
const FRONT_HOP_PORTS: [u16; 3] = [8444, 9444, 18444];

/// The overlays a new hub takes, the first that nothing on the host uses: never 10.66.0.0/24,
/// which every 0.2.x hub has, so that one device can join both.
const OVERLAYS: [[u8; 3]; 8] = [
    [10, 67, 0],
    [10, 68, 0],
    [10, 69, 0],
    [10, 70, 0],
    [10, 71, 0],
    [10, 72, 0],
    [10, 73, 0],
    [10, 74, 0],
];

/// A new hub's interface when `wg0` is someone else's.
const ALTERNATE_INTERFACE: &str = "groupn0";

/// What a tarball install needs from the distribution.
const TARBALL_PACKAGES: [&str; 3] = ["wireguard-tools", "iproute2", "iptables"];

/// What the operator asked for, besides the host.
#[derive(Debug, Clone)]
pub struct Wanted {
    /// The release, as its verified `SHA256SUMS` lists it.
    pub release: ReleaseIndex,
    /// The hub's public address; `None` when the SSH destination gives none.
    pub address: Option<Ipv4Addr>,
    pub sni: DomainName,
    /// `--port`, for a new hub.
    pub port: Option<u16>,
    /// `--overlay`, for a new hub.
    pub overlay: Option<Overlay>,
    /// `--peer NAME:node|app|phone:HOST`, for a new hub.
    pub peers: Vec<String>,
    /// OpenSSH public key lines, for a new hub.
    pub admin_keys: Vec<String>,
}

/// A release's version and the SHA-256 of each of its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseIndex {
    pub version: String,
    pub files: BTreeMap<String, String>,
}

impl ReleaseIndex {
    /// Reads a `SHA256SUMS` file: `HASH  NAME` per line.
    pub fn parse(version: &str, sums: &str) -> Self {
        let files = sums
            .lines()
            .filter_map(|line| line.split_once(char::is_whitespace))
            .map(|(hash, name)| {
                (
                    name.trim().trim_start_matches('*').to_owned(),
                    hash.to_ascii_lowercase(),
                )
            })
            .collect();
        Self {
            version: version.to_owned(),
            files,
        }
    }
}

/// Why no plan can be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NoSystemd(String),
    Architecture(String),
    NoSudo,
    Disk {
        available: u64,
    },
    Distribution(String),
    MissingFile {
        version: String,
        file: String,
    },
    /// The hub runs a newer release than the one to install.
    Older {
        installed: String,
        wanted: String,
    },
    NoAddress,
    NoPeer,
    PortTaken(u16),
    NoPort,
    NoInterface,
    OverlayTaken(Overlay),
    NoOverlay,
    /// nginx holds 443 without a loadable stream module; the package that brings it.
    NoStreamModule {
        package: &'static str,
    },
    /// nginx's `-V` could not be read, so the front cannot tell what nginx has.
    UnknownNginx,
    NginxStream(Vec<String>),
    NginxRealIp(Vec<String>),
    NginxListen {
        file: String,
        listen: String,
    },
    NoFrontPort,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSystemd(init) => write!(
                f,
                "the host does not run systemd (PID 1 is {init}); GrouPN's hub needs it"
            ),
            Self::Architecture(arch) => write!(
                f,
                "the host is {arch}; the release has hubs for x86_64 and aarch64 only"
            ),
            Self::NoSudo => f.write_str("sudo is not installed and the survey did not run as root"),
            Self::Disk { available } => write!(
                f,
                "{available} MiB is free on /; a setup needs at least {MIN_FREE_MIB} MiB"
            ),
            Self::Distribution(id) => write!(
                f,
                "{id} is not a distribution the setup installs on (Debian, Ubuntu, Fedora, \
                 RHEL-like or Arch); install the release by hand, then run `groupn-server init` \
                 there"
            ),
            Self::MissingFile { version, file } => {
                write!(f, "the release {version} has no {file}")
            }
            Self::Older { installed, wanted } => write!(
                f,
                "the hub runs GrouPN {installed}, and {wanted} is older: it may not read what \
                 {installed} saved. Update GrouPN on this computer, or name a newer release with \
                 --release. To go back to what the hub ran before, use --rollback, which puts the \
                 database of that time back too"
            ),
            Self::NoAddress => f.write_str(
                "the SSH destination gives no IPv4 address for the hub; give its public address \
                 with --address",
            ),
            Self::NoPeer => {
                f.write_str("a new hub needs at least one --peer NAME:node|app|phone:HOST")
            }
            Self::PortTaken(port) => write!(
                f,
                "TCP port {port} is taken on the host; give another with --port"
            ),
            Self::NoPort => {
                let tried: Vec<String> = OTHER_PORTS.iter().map(u16::to_string).collect();
                write!(
                    f,
                    "TCP 443 and every port the setup tries ({}) are taken; give a free one with \
                     --port",
                    tried.join(", ")
                )
            }
            Self::NoInterface => write!(
                f,
                "both wg0 and {ALTERNATE_INTERFACE} are taken by other WireGuard setups"
            ),
            Self::OverlayTaken(overlay) => write!(
                f,
                "the overlay {overlay} overlaps a network the host uses; give another with \
                 --overlay"
            ),
            Self::NoOverlay => f.write_str(
                "no overlay from 10.67.0.0/24 to 10.74.0.0/24 is free on the host; give one with \
                 --overlay",
            ),
            Self::NoStreamModule { package } => write!(
                f,
                "nginx holds TCP 443 and has no loadable stream module with ssl_preread, which \
                 the hub's front on 443 needs: install the distribution's {package} (its \
                 version must match nginx's) and restart nginx, or give --port to leave nginx \
                 alone and put the hub on another port"
            ),
            Self::UnknownNginx => f.write_str(
                "nginx holds TCP 443, but `nginx -V` could not be read to see whether it has the \
                 stream module; give --port to leave nginx alone and put the hub on another port",
            ),
            Self::NginxStream(files) => write!(
                f,
                "nginx has a stream block already ({}); the hub's front would need to share it. \
                 Give --port to leave nginx alone",
                files.join(", ")
            ),
            Self::NginxRealIp(files) => write!(
                f,
                "nginx sets the client's address itself ({}), which the front's PROXY protocol \
                 would replace; give --port to leave nginx alone",
                files.join(", ")
            ),
            Self::NginxListen { file, listen } => write!(
                f,
                "{file}: `listen {listen}` is on TCP 443 in a way the front does not move \
                 (another address, or a parameter other than ssl, http2 and default_server); \
                 change it by hand or give --port to leave nginx alone"
            ),
            Self::NoFrontPort => f.write_str(
                "the loopback ports nginx's front would use behind 443 are all taken; give --port \
                 to leave nginx alone",
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// Makes the plan for `report`'s host.
///
/// # Errors
/// [`Refusal`] when the host cannot take a hub, or when a new hub lacks what it needs.
pub fn plan(report: &SurveyReport, wanted: &Wanted) -> Result<SetupPlan, Refusal> {
    check_host(report)?;
    let arch = arch(report)?;
    let installed = report.groupn.as_ref();
    let record = installed.and_then(|groupn| groupn.setup.as_ref());
    if let Some(newer) = newer_installed(report, &wanted.release.version) {
        return Err(Refusal::Older {
            installed: newer,
            wanted: wanted.release.version.clone(),
        });
    }
    let mut notes = Vec::new();
    let method = method(report)?;
    let install = if needs_install(report, &wanted.release.version) {
        Some(install(method, arch, &wanted.release.version))
    } else {
        None
    };
    let (hub, port, front) = match installed {
        Some(_) => {
            let (port, interface) = kept_hub(report, record);
            notes.push(format!(
                "GrouPN is installed: its database, keys, overlay and interface ({interface}) \
                 stay; REALITY stays on TCP {port}"
            ));
            (HubChange::Keep, port, None)
        }
        None => {
            let (fresh, front) = fresh_hub(report, wanted, &mut notes)?;
            let port = fresh.reality_port;
            (HubChange::Fresh(Box::new(fresh)), port, front)
        }
    };
    let forwarding = match hub {
        HubChange::Fresh(_) => false,
        HubChange::Keep => !record.is_some_and(|record| record.forwarding),
    };
    let behind_front = front.is_some() || record.is_some_and(|record| record.front.is_some());
    let (firewall, operator_steps) = if behind_front {
        (Vec::new(), Vec::new())
    } else {
        (firewall(report, record, port), provider_steps(report, port))
    };
    let kept_front = record.and_then(|record| record.front.as_ref());
    notes.extend(host_notes(report, front.as_ref(), kept_front));
    if installed.is_some() && (install.is_some() || forwarding || !firewall.is_empty()) {
        let (_, interface) = kept_hub(report, record);
        notes.push(format!(
            "the setup restarts {interface}, so every device's connection to the hub drops for a \
             moment"
        ));
    }
    let mut files = vec![server_tarball(arch, &wanted.release.version)];
    if let Some(install) = &install {
        for file in install.files() {
            if !files.iter().any(|name| name == file) {
                files.push(file.to_owned());
            }
        }
    }
    let files =
        files
            .into_iter()
            .map(|name| {
                let sha256 = wanted.release.files.get(&name).cloned().ok_or_else(|| {
                    Refusal::MissingFile {
                        version: wanted.release.version.clone(),
                        file: name.clone(),
                    }
                })?;
                Ok(ReleaseFile { name, sha256 })
            })
            .collect::<Result<Vec<_>, Refusal>>()?;
    Ok(SetupPlan {
        format: SETUP_FORMAT,
        host: report.host.clone(),
        release: Release {
            version: wanted.release.version.clone(),
            files,
        },
        install,
        hub,
        forwarding,
        firewall,
        front,
        operator_steps,
        notes,
    })
}

fn check_host(report: &SurveyReport) -> Result<(), Refusal> {
    let system = &report.system;
    match system.init.as_deref() {
        Some("systemd") => {}
        other => return Err(Refusal::NoSystemd(other.unwrap_or("unknown").to_owned())),
    }
    if report.sudo.verdict == SudoVerdict::NotInstalled {
        return Err(Refusal::NoSudo);
    }
    let root = system.disks.iter().find(|disk| disk.mount == "/");
    if let Some(root) = root
        && root.available_mib < MIN_FREE_MIB
    {
        return Err(Refusal::Disk {
            available: root.available_mib,
        });
    }
    Ok(())
}

/// The release's name for the host's architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    const fn uname(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    const fn debian(self) -> &'static str {
        match self {
            Self::X86_64 => "amd64",
            Self::Aarch64 => "arm64",
        }
    }
}

fn arch(report: &SurveyReport) -> Result<Arch, Refusal> {
    match report.system.arch.as_deref() {
        Some("x86_64") => Ok(Arch::X86_64),
        Some("aarch64" | "arm64") => Ok(Arch::Aarch64),
        other => Err(Refusal::Architecture(other.unwrap_or("unknown").to_owned())),
    }
}

/// How the release goes onto this distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Deb,
    Rpm,
    Tarball(PackageManager),
}

fn method(report: &SurveyReport) -> Result<Method, Refusal> {
    let id = report.system.os_id.as_deref().unwrap_or("unknown");
    match id {
        "ubuntu" | "debian" | "linuxmint" | "pop" => Ok(Method::Deb),
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" | "ol" => Ok(Method::Rpm),
        "arch" | "archarm" | "manjaro" | "endeavouros" => {
            Ok(Method::Tarball(PackageManager::Pacman))
        }
        other => Err(Refusal::Distribution(other.to_owned())),
    }
}

fn server_tarball(arch: Arch, version: &str) -> String {
    format!("groupn-server-{version}-{}-linux-musl.tar.gz", arch.uname())
}

fn install(method: Method, arch: Arch, version: &str) -> Install {
    match method {
        Method::Deb => Install::Deb {
            file: format!("groupn-server_{version}-1_{}.deb", arch.debian()),
        },
        Method::Rpm => Install::Rpm {
            file: format!("groupn-server-{version}-1.{}.rpm", arch.uname()),
        },
        Method::Tarball(manager) => Install::Tarball {
            server: server_tarball(arch, version),
            hub: format!("groupn-hub-{version}-{}-linux-musl.tar.gz", arch.uname()),
            dependencies: Dependencies {
                manager,
                packages: TARBALL_PACKAGES
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
            },
        },
    }
}

/// Whether the host runs another release than `version`, or none: the setup's record says
/// which it installed, else the package's version and the hub binary's own. A rolled back
/// upgrade leaves the package manager naming the new version over the old files.
fn needs_install(report: &SurveyReport, version: &str) -> bool {
    let Some(groupn) = &report.groupn else {
        return true;
    };
    if let Some(record) = &groupn.setup {
        return record.version != version;
    }
    let installed = groupn
        .server_version
        .as_deref()
        .map(|found| found.split('-').next().unwrap_or(found));
    let binary_differs = groupn
        .hub_version
        .as_deref()
        .is_some_and(|found| found != version);
    installed != Some(version) || binary_differs
}

/// The release the host runs when it is newer than `version`: the newest of the setup's record
/// and the hub binary's own, since either may be behind. The package's version counts only
/// without them, for the reason [`needs_install`] gives.
fn newer_installed(report: &SurveyReport, version: &str) -> Option<String> {
    let groupn = report.groupn.as_ref()?;
    let wanted = numbers(version)?;
    let record = groupn.setup.as_ref().map(|record| record.version.as_str());
    let known = record
        .into_iter()
        .chain(groupn.hub_version.as_deref())
        .filter_map(numbers)
        .max();
    let running = known.or_else(|| groupn.server_version.as_deref().and_then(numbers))?;
    (running > wanted).then(|| running.map(|number| number.to_string()).join("."))
}

/// `X.Y.Z`, or a package's `X.Y.Z-1`, as numbers that compare.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let release = version.split('-').next()?;
    let parts: Vec<u32> = release
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// A kept hub's REALITY port and interface: the setup's record, else what the survey saw.
fn kept_hub(report: &SurveyReport, record: Option<&SetupRecord>) -> (u16, String) {
    if let Some(record) = record {
        return (record.reality_port, record.interface.clone());
    }
    let port = report
        .listeners
        .iter()
        .find(|listener| {
            listener.transport == Transport::Tcp
                && listener
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.process == "groupn-hub")
        })
        .map_or(REALITY_PORT, |listener| listener.port);
    let interface = if path_exists(report, "/etc/wireguard/groupn0.conf")
        || path_exists(report, "/etc/groupn/interface")
    {
        ALTERNATE_INTERFACE
    } else {
        "wg0"
    };
    (port, interface.to_owned())
}

fn path_exists(report: &SurveyReport, path: &str) -> bool {
    report
        .groupn
        .iter()
        .flat_map(|groupn| &groupn.paths)
        .any(|entry| entry.path == path)
}

fn fresh_hub(
    report: &SurveyReport,
    wanted: &Wanted,
    notes: &mut Vec<String>,
) -> Result<(FreshHub, Option<NginxFront>), Refusal> {
    if wanted.peers.is_empty() {
        return Err(Refusal::NoPeer);
    }
    let address = wanted.address.ok_or(Refusal::NoAddress)?;
    let front = nginx_front(report, wanted)?;
    let reality_port = match &front {
        Some(_) => REALITY_PORT,
        None => reality_port(report, wanted.port)?,
    };
    if let Some(front) = &front {
        notes.push(format!(
            "nginx keeps TCP 443 for its sites and the hub: devices dial 443, and the hub \
             listens on 127.0.0.1:{}",
            front.hub_port
        ));
    } else if reality_port != REALITY_PORT {
        let holder = port_holder(report, REALITY_PORT).unwrap_or_else(|| "a program".to_owned());
        notes.push(format!(
            "{holder} holds TCP 443 and keeps it; REALITY listens on TCP {reality_port}, which \
             the device bundles carry"
        ));
    }
    let interface = interface(report)?;
    if interface != "wg0" {
        notes.push(format!(
            "wg0 belongs to another WireGuard setup and stays; the hub's interface is {interface}"
        ));
    }
    let overlay = overlay(report, wanted.overlay)?;
    notes.push(format!(
        "the new hub's overlay is {overlay}, apart from every 0.2.x hub's 10.66.0.0/24"
    ));
    notes.push("groupn-server init turns forwarding on through a sysctl.d file".to_owned());
    let fresh = FreshHub {
        address,
        sni: wanted.sni.clone(),
        overlay,
        interface,
        reality_port,
        peers: wanted.peers.iter().map(|peer| for_any_hub(peer)).collect(),
        admin_keys: wanted.admin_keys.clone(),
    };
    Ok((fresh, front))
}

/// A `--peer` as every release of the hub reads it: those before 0.3.6 know a phone with GrouPN
/// only as `android`.
fn for_any_hub(peer: &str) -> String {
    match peer.split(':').collect::<Vec<_>>()[..] {
        [name, "phone", host] => format!("{name}:android:{host}"),
        _ => peer.to_owned(),
    }
}

/// The front on 443 when nginx holds it and no `--port` was asked: nginx's stream module
/// sends the hub's REALITY name to the hub and the rest to the sites. Refused when nginx cannot
/// take it as the survey saw it; `--port` is the way around.
fn nginx_front(report: &SurveyReport, wanted: &Wanted) -> Result<Option<NginxFront>, Refusal> {
    if wanted.port.is_some() || port_holder(report, REALITY_PORT).as_deref() != Some("nginx") {
        return Ok(None);
    }
    let Some(nginx) = report
        .web_servers
        .iter()
        .find(|server| server.kind == WebServerKind::Nginx)
    else {
        return Ok(None);
    };
    let facts = nginx.nginx.clone().unwrap_or_default();
    let module = match facts.stream {
        Some(StreamModule::BuiltIn) => None,
        Some(StreamModule::Dynamic { file: Some(file) }) => Some(file),
        Some(StreamModule::Dynamic { file: None } | StreamModule::Absent) => {
            return Err(Refusal::NoStreamModule {
                package: stream_package(report),
            });
        }
        None => return Err(Refusal::UnknownNginx),
    };
    if !facts.stream_blocks.is_empty() {
        return Err(Refusal::NginxStream(facts.stream_blocks));
    }
    if !facts.real_ip.is_empty() {
        return Err(Refusal::NginxRealIp(facts.real_ip));
    }
    for site in &nginx.sites {
        for listen in &site.listens {
            if front_listen(listen, REALITY_PORT) == FrontListen::Refused {
                return Err(Refusal::NginxListen {
                    file: site.file.clone(),
                    listen: listen.clone(),
                });
            }
        }
    }
    let named: Vec<u16> = nginx
        .sites
        .iter()
        .flat_map(|site| &site.listens)
        .filter_map(|listen| listen_port(listen))
        .collect();
    let sites_port = first_free(report, &FRONT_SITES_PORTS, &named)?;
    let hub_port = first_free(
        report,
        &FRONT_HUB_PORTS,
        &[&named[..], &[sites_port]].concat(),
    )?;
    let hop_port = first_free(
        report,
        &FRONT_HOP_PORTS,
        &[&named[..], &[sites_port, hub_port]].concat(),
    )?;
    Ok(Some(NginxFront {
        sni: wanted.sni.clone(),
        public_port: REALITY_PORT,
        sites_port,
        hop_port,
        hub_port,
        module,
    }))
}

/// The distribution's package with nginx's stream module.
fn stream_package(report: &SurveyReport) -> &'static str {
    match method(report) {
        Ok(Method::Deb) => "libnginx-mod-stream",
        _ => "nginx-mod-stream",
    }
}

fn first_free(report: &SurveyReport, ports: &[u16], taken: &[u16]) -> Result<u16, Refusal> {
    ports
        .iter()
        .copied()
        .find(|port| !taken.contains(port) && port_free(report, *port))
        .ok_or(Refusal::NoFrontPort)
}

/// Who listens on TCP `port`, as the survey named it.
fn port_holder(report: &SurveyReport, port: u16) -> Option<String> {
    report
        .listeners_on(Transport::Tcp, port)
        .first()
        .map(|listener| {
            listener
                .owner
                .as_ref()
                .map_or_else(|| "a program".to_owned(), |owner| owner.process.clone())
        })
}

fn port_free(report: &SurveyReport, port: u16) -> bool {
    report.listeners_on(Transport::Tcp, port).is_empty()
}

fn reality_port(report: &SurveyReport, asked: Option<u16>) -> Result<u16, Refusal> {
    if let Some(port) = asked {
        return if port_free(report, port) {
            Ok(port)
        } else {
            Err(Refusal::PortTaken(port))
        };
    }
    std::iter::once(REALITY_PORT)
        .chain(OTHER_PORTS)
        .find(|port| port_free(report, *port))
        .ok_or(Refusal::NoPort)
}

fn interface(report: &SurveyReport) -> Result<String, Refusal> {
    let taken: Vec<&String> = report
        .vpn_stacks
        .iter()
        .filter(|stack| stack.kind == VpnKind::WireGuard && !stack.part_of_groupn)
        .flat_map(|stack| &stack.interfaces)
        .collect();
    let wg0_config = report
        .vpn_stacks
        .iter()
        .flat_map(|stack| &stack.units)
        .any(|unit| unit == "wg-quick@wg0.service");
    if !wg0_config && !taken.iter().any(|name| name.as_str() == "wg0") {
        Ok("wg0".to_owned())
    } else if taken
        .iter()
        .any(|name| name.as_str() == ALTERNATE_INTERFACE)
    {
        Err(Refusal::NoInterface)
    } else {
        Ok(ALTERNATE_INTERFACE.to_owned())
    }
}

/// The IPv4 networks the host's other VPN stacks name in their readable configs.
fn used_networks(report: &SurveyReport) -> Vec<Ipv4Network> {
    report
        .vpn_stacks
        .iter()
        .flat_map(|stack| &stack.config)
        .flat_map(|line| line.split([' ', ',', '=']))
        .filter_map(|word| {
            let (address, prefix) = word.trim().split_once('/')?;
            let address: Ipv4Addr = address.parse().ok()?;
            let prefix: u8 = prefix.parse().ok()?;
            let bits = u32::from(address) & u32::MAX.checked_shl(32 - u32::from(prefix))?;
            Ipv4Network::new(Ipv4Addr::from(bits), prefix).ok()
        })
        .collect()
}

fn overlay(report: &SurveyReport, asked: Option<Overlay>) -> Result<Overlay, Refusal> {
    let used = used_networks(report);
    let free = |overlay: &Overlay| {
        !used
            .iter()
            .any(|network| network.overlaps(&overlay.network()))
    };
    if let Some(overlay) = asked {
        return if free(&overlay) {
            Ok(overlay)
        } else {
            Err(Refusal::OverlayTaken(overlay))
        };
    }
    OVERLAYS
        .iter()
        .map(|[a, b, c]| Overlay::containing(Ipv4Addr::new(*a, *b, *c, 0)))
        .find(free)
        .ok_or(Refusal::NoOverlay)
}

/// The host firewall openings the REALITY port still needs: those a setup's record does not
/// list as made.
fn firewall(
    report: &SurveyReport,
    record: Option<&SetupRecord>,
    port: u16,
) -> Vec<FirewallOpening> {
    let active = |kind| {
        report
            .firewall
            .tools
            .iter()
            .any(|tool| tool.kind == kind && tool.active == Some(true))
    };
    let mut openings = Vec::new();
    if active(FirewallKind::Ufw) {
        openings.push(FirewallOpening::Ufw { port });
    }
    if active(FirewallKind::Firewalld) {
        openings.push(FirewallOpening::Firewalld { port });
    }
    if let Some(saved) = &report.firewall.saved_rules
        && saved.input_catch_all.is_some()
        && !saved.input_open_tcp.contains(&port)
    {
        openings.push(FirewallOpening::Iptables {
            file: saved.file.clone(),
            port,
            forward: saved.forward_catch_all.is_some(),
        });
    }
    openings.retain(|opening| !record.is_some_and(|record| record.firewall.contains(opening)));
    openings
}

/// The provider's own firewall, outside the host, which only the operator can open.
fn provider_steps(report: &SurveyReport, port: u16) -> Vec<String> {
    let step = match report.provider.kind {
        Some(ProviderKind::Oracle) => format!(
            "Oracle Cloud: in the console, open the instance's subnet security list (or its \
             network security group) and add an ingress rule: source 0.0.0.0/0, TCP, \
             destination port {port}"
        ),
        Some(ProviderKind::Aws) => format!(
            "AWS: add an inbound rule to the instance's security group: TCP {port} from \
             0.0.0.0/0"
        ),
        Some(ProviderKind::Google) => {
            format!("Google Cloud: add a VPC firewall rule that allows TCP {port} to the instance")
        }
        Some(ProviderKind::Azure) => {
            format!("Azure: add an inbound rule to the network security group: TCP {port}")
        }
        Some(ProviderKind::Hetzner | ProviderKind::DigitalOcean) => format!(
            "If a cloud firewall is attached to this server in the provider's console, allow \
             inbound TCP {port} there"
        ),
        Some(ProviderKind::Other) | None => format!(
            "If the provider filters traffic before it reaches this server, allow inbound TCP \
             {port} there"
        ),
    };
    vec![step]
}

/// What the operator should know about the host itself.
fn host_notes(
    report: &SurveyReport,
    front: Option<&NginxFront>,
    kept_front: Option<&NginxFront>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(root) = report.system.disks.iter().find(|disk| disk.mount == "/")
        && root.available_mib < TIGHT_FREE_MIB
    {
        notes.push(format!(
            "only {} MiB is free on /; the release and the backup need about 100 MiB",
            root.available_mib
        ));
    }
    if matches!(
        report.sudo.verdict,
        SudoVerdict::Possible | SudoVerdict::Unknown
    ) {
        notes.push("sudo may ask for your password once, when the plan is applied".to_owned());
    }
    if let Some(front) = front {
        notes.push(format!(
            "nginx's sites keep TCP 443 through its stream front: their 443 listens move to \
             127.0.0.1:{} with the client's address carried; nginx's files are backed up, \
             checked with `nginx -t` and reloaded once, and the hub then depends on nginx \
             running",
            front.sites_port
        ));
    } else if let Some(front) = kept_front {
        notes.push(format!(
            "nginx's stream front stays as set up: TCP {} for the sites and the hub, the sites on \
             127.0.0.1:{}",
            front.public_port, front.sites_port
        ));
    } else if report
        .web_servers
        .iter()
        .any(|server| server.kind == WebServerKind::Nginx && server.running)
    {
        notes.push("nginx keeps running as it is; the setup does not touch it".to_owned());
    }
    if report
        .containers
        .docker
        .as_ref()
        .is_some_and(|docker| docker.running)
        && report.firewall.saved_rules.is_some()
    {
        notes.push(
            "docker manages its own iptables chains; the setup only inserts its own rules"
                .to_owned(),
        );
    }
    if !report.forwarding.apparmor.ip_forward_denials.is_empty() {
        notes.push(
            "AppArmor denied wg-quick's ip_forward before; the sysctl.d file turns it on instead"
                .to_owned(),
        );
    }
    notes
}

#[cfg(test)]
mod tests {
    use shared::{
        setup::SetupRecord,
        survey::{FirewallTool, NginxFacts, SavedRules, VpnStack},
    };

    use super::*;
    use crate::survey::fixture;

    const VERSION: &str = "0.2.7";

    fn ubuntu_fresh() -> SurveyReport {
        fixture(
            "ubuntu-fresh",
            include_str!("../survey/fixtures/ubuntu-fresh.txt"),
        )
    }

    fn fedora_fresh() -> SurveyReport {
        fixture(
            "fedora-fresh",
            include_str!("../survey/fixtures/fedora-fresh.txt"),
        )
    }

    fn ubuntu_nginx() -> SurveyReport {
        fixture(
            "ubuntu-nginx",
            include_str!("../survey/fixtures/ubuntu-nginx.txt"),
        )
    }

    fn hub_026() -> SurveyReport {
        fixture(
            "groupn-0.2.6",
            include_str!("../survey/fixtures/groupn-0.2.6.txt"),
        )
    }

    /// The Oracle host M1.1 surveyed, as far as planning goes, made from a fixture: Arch Linux
    /// ARM on aarch64, nginx on 443, another WireGuard on wg0 (10.66.66.0/24), iptables with a
    /// saved file and no catch-all, 1.5 GiB free, sudo with a password.
    fn oracle_like() -> SurveyReport {
        let mut report = ubuntu_nginx();
        report.host = "oracle".to_owned();
        report.system.os_id = Some("archarm".to_owned());
        report.system.arch = Some("aarch64".to_owned());
        report.system.disks[0].available_mib = 1579;
        report.provider.kind = Some(ProviderKind::Oracle);
        report.sudo.verdict = SudoVerdict::Possible;
        report.vpn_stacks.push(VpnStack {
            kind: VpnKind::WireGuard,
            version: None,
            running: true,
            units: vec!["wg-quick@wg0.service".to_owned()],
            interfaces: vec!["wg0".to_owned()],
            config: vec![
                "/etc/wireguard/wg0.conf: Address = 10.66.66.1/24,fd42:42:42::1/64".to_owned(),
            ],
            part_of_groupn: false,
        });
        report.firewall.tools.push(FirewallTool {
            kind: FirewallKind::Iptables,
            active: Some(true),
            details: Vec::new(),
        });
        report.firewall.saved_rules = Some(SavedRules {
            file: "/etc/iptables/iptables.rules".to_owned(),
            input_catch_all: None,
            forward_catch_all: None,
            input_open_tcp: Vec::new(),
            input_open_udp: Vec::new(),
        });
        nginx_facts(&mut report).stream = Some(StreamModule::Dynamic {
            file: Some(STREAM_MODULE.to_owned()),
        });
        report
    }

    const STREAM_MODULE: &str = "/usr/lib/nginx/modules/ngx_stream_module.so";

    fn nginx_facts(report: &mut SurveyReport) -> &mut NginxFacts {
        report
            .web_servers
            .iter_mut()
            .find(|server| server.kind == WebServerKind::Nginx)
            .unwrap()
            .nginx
            .get_or_insert_with(NginxFacts::default)
    }

    fn release() -> ReleaseIndex {
        let mut sums = String::new();
        for (arch, debian) in [("x86_64", "amd64"), ("aarch64", "arm64")] {
            for name in [
                format!("groupn-server-{VERSION}-{arch}-linux-musl.tar.gz"),
                format!("groupn-hub-{VERSION}-{arch}-linux-musl.tar.gz"),
                format!("groupn-server_{VERSION}-1_{debian}.deb"),
                format!("groupn-server-{VERSION}-1.{arch}.rpm"),
            ] {
                sums.push_str(&format!("{}  {name}\n", "ab".repeat(32)));
            }
        }
        ReleaseIndex::parse(VERSION, &sums)
    }

    fn wanted() -> Wanted {
        Wanted {
            release: release(),
            address: Some(Ipv4Addr::new(203, 0, 113, 10)),
            sni: "www.microsoft.com".parse().unwrap(),
            port: None,
            overlay: None,
            peers: vec!["laptop:node:2".to_owned()],
            admin_keys: Vec::new(),
        }
    }

    fn fresh(plan: &SetupPlan) -> &FreshHub {
        match &plan.hub {
            HubChange::Fresh(fresh) => fresh,
            HubChange::Keep => panic!("expected a new hub"),
        }
    }

    #[test]
    fn test_fresh_ubuntu_gets_the_deb_on_443_wg0_and_10_67() {
        let plan = plan(&ubuntu_fresh(), &wanted()).unwrap();
        assert_eq!(
            plan.install,
            Some(Install::Deb {
                file: "groupn-server_0.2.7-1_amd64.deb".to_owned()
            })
        );
        let hub = fresh(&plan);
        assert_eq!(hub.reality_port, 443);
        assert_eq!(hub.interface, "wg0");
        assert_eq!(hub.overlay.to_string(), "10.67.0.0/24");
        assert!(plan.firewall.is_empty(), "ufw is off");
        assert!(!plan.forwarding, "init turns it on");
        let names: Vec<&str> = plan
            .release
            .files
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "groupn-server-0.2.7-x86_64-linux-musl.tar.gz",
                "groupn-server_0.2.7-1_amd64.deb"
            ]
        );
        assert!(!plan.changes_nothing());
        assert_eq!(plan.operator_steps.len(), 1);
    }

    #[test]
    fn test_fresh_fedora_gets_the_rpm() {
        let plan = plan(&fedora_fresh(), &wanted()).unwrap();
        assert_eq!(
            plan.install,
            Some(Install::Rpm {
                file: "groupn-server-0.2.7-1.x86_64.rpm".to_owned()
            })
        );
    }

    #[test]
    fn test_nginx_on_443_with_a_port_asked_moves_reality_there_and_leaves_nginx() {
        assert_eq!(
            plan_err(&ubuntu_nginx(), &wanted()),
            Refusal::UnknownNginx,
            "the lab fixture predates nginx -V"
        );
        let mut on_8443 = wanted();
        on_8443.port = Some(8443);
        let plan = plan(&ubuntu_nginx(), &on_8443).unwrap();
        assert_eq!(fresh(&plan).reality_port, 8443);
        assert_eq!(plan.front, None);
        assert!(
            plan.notes
                .iter()
                .any(|note| note.starts_with("nginx holds TCP 443 and keeps it")),
            "{:?}",
            plan.notes
        );
        assert!(
            plan.notes
                .iter()
                .any(|note| note.contains("does not touch it"))
        );
        let mut asked = wanted();
        asked.port = Some(443);
        assert_eq!(plan_err(&ubuntu_nginx(), &asked), Refusal::PortTaken(443));
    }

    #[test]
    fn test_a_0_2_6_hub_is_kept_upgraded_and_gets_forwarding() {
        let plan = plan(&hub_026(), &wanted()).unwrap();
        assert_eq!(plan.hub, HubChange::Keep);
        assert!(matches!(plan.install, Some(Install::Deb { .. })));
        assert!(plan.forwarding);
        assert!(plan.notes[0].contains("interface (wg0) stay; REALITY stays on TCP 443"));
        assert!(crate::setup::show::plan(&plan).contains("the setup restarts wg0"));
    }

    #[test]
    fn test_a_rolled_back_upgrade_installs_again_though_the_package_names_the_release() {
        let mut report = hub_026();
        let groupn = report.groupn.as_mut().unwrap();
        groupn.server_version = Some(format!("{VERSION}-1"));
        let plan = plan(&report, &wanted()).unwrap();
        assert!(matches!(plan.install, Some(Install::Deb { .. })));
    }

    #[test]
    fn test_a_hub_on_a_newer_release_is_refused_whichever_source_names_it() {
        let older = |installed: &str| Refusal::Older {
            installed: installed.to_owned(),
            wanted: VERSION.to_owned(),
        };
        let mut by_binary = hub_026();
        by_binary.groupn.as_mut().unwrap().hub_version = Some("0.2.10".to_owned());
        assert_eq!(plan_err(&by_binary, &wanted()), older("0.2.10"));

        let mut by_record = hub_026();
        by_record.groupn.as_mut().unwrap().setup = Some(SetupRecord {
            version: "0.3.0".to_owned(),
            interface: "wg0".to_owned(),
            overlay: Overlay::DEFAULT,
            reality_port: 443,
            firewall: Vec::new(),
            forwarding: true,
            front: None,
        });
        assert_eq!(plan_err(&by_record, &wanted()), older("0.3.0"));

        let mut by_package = hub_026();
        let groupn = by_package.groupn.as_mut().unwrap();
        groupn.hub_version = None;
        groupn.server_version = Some("0.2.8-1".to_owned());
        assert_eq!(plan_err(&by_package, &wanted()), older("0.2.8"));
        let said = older("0.2.8").to_string();
        assert!(
            said.contains("0.2.8") && said.contains("--rollback"),
            "{said}"
        );
    }

    #[test]
    fn test_a_package_newer_than_its_rolled_back_files_is_not_a_newer_hub() {
        let mut report = hub_026();
        report.groupn.as_mut().unwrap().server_version = Some("0.3.0-1".to_owned());
        let plan = plan(&report, &wanted()).unwrap();
        assert!(matches!(plan.install, Some(Install::Deb { .. })));
    }

    #[test]
    fn test_a_second_run_after_a_setup_changes_nothing() {
        let mut report = hub_026();
        let groupn = report.groupn.as_mut().unwrap();
        groupn.setup = Some(SetupRecord {
            version: VERSION.to_owned(),
            interface: "wg0".to_owned(),
            overlay: Overlay::DEFAULT,
            reality_port: 443,
            firewall: Vec::new(),
            forwarding: true,
            front: None,
        });
        let plan = plan(&report, &wanted()).unwrap();
        assert!(plan.changes_nothing(), "{plan:?}");
        assert!(!plan.notes.iter().any(|note| note.contains("restarts")));
        let mut newer = wanted();
        newer.release = ReleaseIndex::parse("0.2.8", "");
        assert_eq!(
            plan_err(&report, &newer),
            Refusal::MissingFile {
                version: "0.2.8".to_owned(),
                file: "groupn-server-0.2.8-x86_64-linux-musl.tar.gz".to_owned()
            }
        );
    }

    #[test]
    fn test_oracle_like_arch_gets_the_tarballs_groupn0_and_nginx_front_on_443() {
        let plan = plan(&oracle_like(), &wanted()).unwrap();
        assert!(matches!(plan.install, Some(Install::Tarball { .. })));
        let fresh = fresh(&plan);
        assert_eq!(fresh.interface, "groupn0");
        assert_eq!(fresh.reality_port, 443);
        assert_eq!(
            plan.front,
            Some(NginxFront {
                sni: "www.microsoft.com".parse().unwrap(),
                public_port: 443,
                sites_port: 4443,
                hop_port: 8444,
                hub_port: 8443,
                module: Some(STREAM_MODULE.to_owned()),
            })
        );
        assert!(plan.firewall.is_empty());
        assert!(plan.operator_steps.is_empty(), "nginx serves 443 already");
        assert!(
            plan.notes
                .iter()
                .any(|note| note.starts_with("nginx's sites keep TCP 443")),
            "{:?}",
            plan.notes
        );
        assert!(
            !plan
                .notes
                .iter()
                .any(|note| note.contains("does not touch it"))
        );
    }

    #[test]
    fn test_nginx_without_a_loadable_stream_module_is_refused_unless_a_port_is_asked() {
        let mut report = oracle_like();
        nginx_facts(&mut report).stream = Some(StreamModule::Dynamic { file: None });
        assert_eq!(
            plan_err(&report, &wanted()),
            Refusal::NoStreamModule {
                package: "nginx-mod-stream"
            }
        );
        nginx_facts(&mut report).stream = Some(StreamModule::Absent);
        assert!(matches!(
            plan_err(&report, &wanted()),
            Refusal::NoStreamModule { .. }
        ));
        nginx_facts(&mut report).stream = Some(StreamModule::BuiltIn);
        assert_eq!(
            plan(&report, &wanted()).unwrap().front.unwrap().module,
            None
        );
    }

    #[test]
    fn test_nginx_settings_the_front_would_override_are_refused() {
        let mut report = oracle_like();
        nginx_facts(&mut report).real_ip = vec!["/etc/nginx/sites-enabled/cf.conf".to_owned()];
        assert!(matches!(
            plan_err(&report, &wanted()),
            Refusal::NginxRealIp(_)
        ));
        let mut report = oracle_like();
        nginx_facts(&mut report).stream_blocks = vec!["/etc/nginx/nginx.conf".to_owned()];
        assert!(matches!(
            plan_err(&report, &wanted()),
            Refusal::NginxStream(_)
        ));
        let mut report = oracle_like();
        let nginx = report
            .web_servers
            .iter_mut()
            .find(|server| server.kind == WebServerKind::Nginx)
            .unwrap();
        nginx.sites[0].listens.push("443 ssl reuseport".to_owned());
        assert!(matches!(
            plan_err(&report, &wanted()),
            Refusal::NginxListen { listen, .. } if listen == "443 ssl reuseport"
        ));
    }

    #[test]
    fn test_a_second_run_behind_the_front_opens_nothing() {
        let mut report = oracle_like();
        report.firewall.tools.push(FirewallTool {
            kind: FirewallKind::Ufw,
            active: Some(true),
            details: Vec::new(),
        });
        let first = plan(&report, &wanted()).unwrap();
        report.groupn = hub_026().groupn;
        let groupn = report.groupn.as_mut().unwrap();
        groupn.setup = Some(SetupRecord {
            version: VERSION.to_owned(),
            interface: "groupn0".to_owned(),
            overlay: "10.67.0.0/24".parse().unwrap(),
            reality_port: 443,
            firewall: Vec::new(),
            forwarding: true,
            front: first.front,
        });
        let again = plan(&report, &wanted()).unwrap();
        assert!(again.changes_nothing(), "{again:?}");
        assert!(again.operator_steps.is_empty());
        assert!(
            again
                .notes
                .iter()
                .any(|note| note.starts_with("nginx's stream front stays"))
        );
        assert!(
            !again
                .notes
                .iter()
                .any(|note| note.contains("does not touch it"))
        );
    }

    #[test]
    fn test_front_ports_skip_those_nginx_names_though_nothing_listens_yet() {
        let mut report = oracle_like();
        let nginx = report
            .web_servers
            .iter_mut()
            .find(|server| server.kind == WebServerKind::Nginx)
            .unwrap();
        nginx.sites[0].listens.push("127.0.0.1:4443 ssl".to_owned());
        nginx.sites[0].listens.push("8443".to_owned());
        let front = plan(&report, &wanted()).unwrap().front.unwrap();
        assert_eq!(
            (front.sites_port, front.hub_port, front.hop_port),
            (10443, 9443, 8444)
        );
    }

    #[test]
    fn test_oracle_like_arch_with_a_port_asked_gets_the_tarballs_groupn0_and_8443() {
        let mut on_8443 = wanted();
        on_8443.port = Some(8443);
        let plan = plan(&oracle_like(), &on_8443).unwrap();
        let Some(Install::Tarball {
            server,
            hub,
            dependencies,
        }) = &plan.install
        else {
            panic!("expected the tarballs, got {:?}", plan.install);
        };
        assert_eq!(server, "groupn-server-0.2.7-aarch64-linux-musl.tar.gz");
        assert_eq!(hub, "groupn-hub-0.2.7-aarch64-linux-musl.tar.gz");
        assert_eq!(dependencies.manager, PackageManager::Pacman);
        let fresh = fresh(&plan);
        assert_eq!(fresh.interface, "groupn0");
        assert_eq!(fresh.reality_port, 8443);
        assert_eq!(fresh.overlay.to_string(), "10.67.0.0/24");
        assert!(plan.firewall.is_empty(), "no catch-all to open before");
        assert!(plan.operator_steps[0].starts_with("Oracle Cloud:"));
        assert!(plan.operator_steps[0].contains("destination port 8443"));
        assert!(
            plan.notes
                .iter()
                .any(|note| note.starts_with("only 1579 MiB is free"))
        );
        assert!(plan.notes.iter().any(|note| note.contains("password once")));
    }

    #[test]
    fn test_an_overlay_the_host_uses_is_skipped_or_refused() {
        let mut report = oracle_like();
        report.vpn_stacks[0].config =
            vec!["/etc/wireguard/wg0.conf: Address = 10.67.0.9/24".to_owned()];
        let plan = plan(&report, &wanted()).unwrap();
        assert_eq!(fresh(&plan).overlay.to_string(), "10.68.0.0/24");
        let mut asked = wanted();
        asked.overlay = Some("10.67.0.0/24".parse().unwrap());
        assert!(matches!(
            plan_err(&report, &asked),
            Refusal::OverlayTaken(_)
        ));
    }

    #[test]
    fn test_a_saved_catch_all_gets_an_iptables_opening_once() {
        let mut report = ubuntu_fresh();
        report.firewall.saved_rules = Some(SavedRules {
            file: "/etc/iptables/rules.v4".to_owned(),
            input_catch_all: Some(
                "-A INPUT -j REJECT --reject-with icmp-host-prohibited".to_owned(),
            ),
            forward_catch_all: Some(
                "-A FORWARD -j REJECT --reject-with icmp-host-prohibited".to_owned(),
            ),
            input_open_tcp: vec![22],
            input_open_udp: Vec::new(),
        });
        let opening = FirewallOpening::Iptables {
            file: "/etc/iptables/rules.v4".to_owned(),
            port: 443,
            forward: true,
        };
        let plan = plan(&report, &wanted()).unwrap();
        assert_eq!(plan.firewall, std::slice::from_ref(&opening));
        let record = SetupRecord {
            version: VERSION.to_owned(),
            interface: "wg0".to_owned(),
            overlay: Overlay::DEFAULT,
            reality_port: 443,
            firewall: vec![opening],
            forwarding: true,
            front: None,
        };
        assert!(firewall(&report, Some(&record), 443).is_empty());
    }

    #[test]
    fn test_a_phone_with_groupn_is_named_as_older_hubs_know_it() {
        assert_eq!(for_any_hub("pixel:phone:3"), "pixel:android:3");
        for same in ["phone:node:2", "pixel:android:3", "old:app:4", "phone"] {
            assert_eq!(for_any_hub(same), same);
        }
    }

    #[test]
    fn test_hosts_and_requests_that_cannot_take_a_hub_are_refused() {
        let mut no_peer = wanted();
        no_peer.peers.clear();
        assert_eq!(plan_err(&ubuntu_fresh(), &no_peer), Refusal::NoPeer);
        let mut no_address = wanted();
        no_address.address = None;
        assert_eq!(plan_err(&ubuntu_fresh(), &no_address), Refusal::NoAddress);
        let mut full = ubuntu_fresh();
        full.system.disks[0].available_mib = 100;
        assert_eq!(plan_err(&full, &wanted()), Refusal::Disk { available: 100 });
        let mut alpine = ubuntu_fresh();
        alpine.system.os_id = Some("alpine".to_owned());
        assert_eq!(
            plan_err(&alpine, &wanted()),
            Refusal::Distribution("alpine".to_owned())
        );
        let mut openrc = ubuntu_fresh();
        openrc.system.init = Some("openrc".to_owned());
        assert!(matches!(
            plan_err(&openrc, &wanted()),
            Refusal::NoSystemd(_)
        ));
    }

    fn plan_err(report: &SurveyReport, wanted: &Wanted) -> Refusal {
        plan(report, wanted).unwrap_err()
    }
}

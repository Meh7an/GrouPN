//! Turns the survey script's records into the shared [`SurveyReport`].

use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use anyhow::Result;
use shared::{
    Timestamp,
    api::SERVER_PORT,
    method::{FRAME_PORT, REALITY_PORT, WG_PORT},
    survey::{
        AppArmor, Clock, Container, ContainerEngine, Containers, Disk, Firewall, FirewallKind,
        FirewallTool, Forwarding, GroupnInstall, HTTP_PORT, Listener, NginxFacts, OwnerEvidence,
        Package, PathEntry, PortOwner, Provider, ProviderKind, RealityProbe, SURVEY_FORMAT,
        SavedRules, Site, StreamModule, Sudo, SudoVerdict, SurveyReport, System, Transport, Unit,
        VpnKind, VpnStack, WebServer, WebServerKind,
    },
};

use super::raw::{ConfLine, Raw, conf_lines, fields};

/// When the survey ran by the operator's clock, to judge the host's clock.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub started: Timestamp,
    pub finished: Timestamp,
}

/// Parses the script's output from `host`.
///
/// # Errors
///
/// When the output is not a complete survey of [`SURVEY_FORMAT`].
pub fn parse(output: &str, host: &str, window: Window) -> Result<SurveyReport> {
    let raw = Raw::read(output, SURVEY_FORMAT)?;
    let facts = Facts::read(&raw);
    let mut notes = Vec::new();
    let web_servers = web_servers(&raw, &facts, &mut notes);
    let listeners = listeners(&raw, &facts, &web_servers);
    let groupn = groupn(&raw, &facts);
    let report = SurveyReport {
        format: SURVEY_FORMAT,
        host: host.to_owned(),
        surveyed_at: window.started,
        system: system(&raw, &facts, window),
        provider: provider(&raw),
        listeners,
        web_servers,
        containers: containers(&raw, &facts, &mut notes),
        vpn_stacks: vpn_stacks(&raw, &facts, groupn.is_some()),
        groupn,
        firewall: firewall(&raw, &facts, &mut notes),
        sudo: sudo(&raw, &facts),
        forwarding: forwarding(&raw, &mut notes),
        reality: reality(&raw),
        units: facts.units.clone(),
        packages: facts.packages.clone(),
        notes,
    };
    Ok(report)
}

/// A process from the script's filtered `ps`.
#[derive(Debug, Clone)]
struct Process<'a> {
    pid: u32,
    user: &'a str,
    name: &'a str,
    args: &'a str,
}

/// Facts several sections read.
#[derive(Debug)]
struct Facts<'a> {
    processes: Vec<Process<'a>>,
    units: Vec<Unit>,
    packages: Vec<Package>,
    bins: HashMap<&'a str, &'a str>,
    versions: HashMap<&'a str, &'a str>,
    paths: Vec<PathEntry>,
}

impl<'a> Facts<'a> {
    fn read(raw: &Raw<'a>) -> Self {
        let processes = raw
            .lines("ps")
            .iter()
            .filter_map(|&line| {
                let (found, args) = fields(line, 3)?;
                Some(Process {
                    pid: found[0].parse().ok()?,
                    user: found[1],
                    name: found[2],
                    args,
                })
            })
            .collect();
        let packages = raw
            .lines("packages")
            .iter()
            .filter_map(|line| {
                let (found, _) = fields(line, 2)?;
                Some(Package {
                    name: found[0].to_owned(),
                    version: found[1].to_owned(),
                })
            })
            .collect();
        let bins = raw
            .all("bin")
            .filter_map(|rest| rest.split_once(' '))
            .collect();
        let versions = raw
            .all("version")
            .filter_map(|rest| rest.split_once(' '))
            .collect();
        let paths = raw
            .all("path")
            .filter_map(|rest| {
                let (found, _) = fields(rest, 3)?;
                Some(PathEntry {
                    path: found[0].to_owned(),
                    directory: found[1] == "d",
                    readable: found[2] == "y",
                })
            })
            .collect();
        Self {
            processes,
            units: units(raw),
            packages,
            bins,
            versions,
            paths,
        }
    }

    fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name == name)
    }

    fn has_package(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.package(name).is_some())
    }

    fn has_bin(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.bins.contains_key(name))
    }

    fn has_path(&self, prefixes: &[&str]) -> bool {
        self.paths
            .iter()
            .any(|entry| prefixes.iter().any(|prefix| entry.path.starts_with(prefix)))
    }

    fn running(&self, names: &[&str]) -> bool {
        self.processes
            .iter()
            .any(|process| names.contains(&process.name))
    }

    /// Returns the loaded units whose name (before `.service` or `@`) is one of `names`.
    fn units_named(&self, names: &[&str]) -> Vec<&Unit> {
        self.units
            .iter()
            .filter(|unit| names.contains(&unit_base(&unit.name)))
            .collect()
    }

    fn unit_active(&self, names: &[&str]) -> bool {
        self.units_named(names).iter().any(|unit| unit.is_active())
    }

    fn version(&self, name: &str) -> Option<String> {
        self.versions.get(name).and_then(|line| version_of(line))
    }
}

/// Returns a unit's name without its instance and type: `wg-quick@wg0.service` is `wg-quick`.
fn unit_base(name: &str) -> &str {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.split_once('@').map_or(stem, |(base, _)| base)
}

fn units(raw: &Raw) -> Vec<Unit> {
    let enabled: HashMap<&str, &str> = raw
        .lines("unit-files")
        .iter()
        .filter_map(|line| fields(line, 2).map(|(found, _)| (found[0], found[1])))
        .collect();
    let mut units: Vec<Unit> = raw
        .lines("units")
        .iter()
        .filter_map(|line| {
            let (found, _) = fields(line, 4)?;
            (found[1] != "not-found").then(|| Unit {
                name: found[0].to_owned(),
                active: Some(found[2].to_owned()),
                sub: Some(found[3].to_owned()),
                enabled: enabled
                    .get(found[0])
                    .or_else(|| template_of(found[0]).and_then(|name| enabled.get(name.as_str())))
                    .map(|state| (*state).to_owned()),
            })
        })
        .collect();
    for (name, state) in &enabled {
        let template = name.contains("@.");
        if !template && !units.iter().any(|unit| unit.name == *name) {
            units.push(Unit {
                name: (*name).to_owned(),
                active: None,
                sub: None,
                enabled: Some((*state).to_owned()),
            });
        }
    }
    units.sort_by(|a, b| a.name.cmp(&b.name));
    units
}

/// Returns the template unit of an instance: `wg-quick@wg0.service` is `wg-quick@.service`.
fn template_of(name: &str) -> Option<String> {
    let (base, rest) = name.split_once('@')?;
    let (_, kind) = rest.rsplit_once('.')?;
    Some(format!("{base}@.{kind}"))
}

/// Returns the version number in a tool's version line, such as `1.24.0` in
/// `nginx version: nginx/1.24.0 (Ubuntu)`.
fn version_of(line: &str) -> Option<String> {
    line.split(|c: char| c.is_whitespace() || c == '/')
        .map(|word| word.strip_prefix('v').unwrap_or(word))
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))
        .map(|word| word.trim_end_matches([',', ';', ')']).to_owned())
}

fn system(raw: &Raw, facts: &Facts, window: Window) -> System {
    let os = os_release(raw.lines("os-release"));
    let (user, uid) = account(raw);
    let memory = |key: &str| {
        raw.lines("meminfo").iter().find_map(|line| {
            let value = line.strip_prefix(key)?.trim().strip_suffix("kB")?;
            value.trim().parse::<u64>().ok().map(|kib| kib / 1024)
        })
    };
    let mut disks: Vec<Disk> = Vec::new();
    for line in raw.lines("df").iter().skip(1) {
        let Some((found, _)) = fields(line, 6) else {
            continue;
        };
        let (Ok(size), Ok(available)) = (found[1].parse::<u64>(), found[3].parse::<u64>()) else {
            continue;
        };
        if !disks.iter().any(|disk| disk.mount == found[5]) {
            disks.push(Disk {
                mount: found[5].to_owned(),
                size_mib: size / 1024,
                available_mib: available / 1024,
            });
        }
    }
    System {
        kernel: raw.first("kernel").map(str::to_owned),
        os_id: os.get("ID").cloned(),
        os_version: os.get("VERSION_ID").cloned(),
        os_name: os.get("PRETTY_NAME").cloned(),
        arch: non_empty(raw.first("arch")),
        init: non_empty(raw.first("init")),
        virtualization: non_empty(raw.first("virt")),
        memory_total_mib: memory("MemTotal:"),
        memory_available_mib: memory("MemAvailable:"),
        disks,
        clock: clock(raw, facts, window),
        user,
        uid,
        groups: raw
            .first("groups")
            .map(|groups| groups.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn account(raw: &Raw) -> (Option<String>, Option<u32>) {
    let mut words = raw.first("user").unwrap_or_default().split_whitespace();
    let user = words.next().map(str::to_owned);
    let uid = words.next().and_then(|uid| uid.parse().ok());
    (user, uid)
}

fn os_release(lines: &[&str]) -> HashMap<String, String> {
    lines
        .iter()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| {
            let value = value.trim().trim_matches('"').trim_matches('\'');
            (key.to_owned(), value.to_owned())
        })
        .collect()
}

const TIME_SERVICES: [&str; 6] = [
    "chrony",
    "chronyd",
    "systemd-timesyncd",
    "ntp",
    "ntpd",
    "ntpsec",
];

fn clock(raw: &Raw, facts: &Facts, window: Window) -> Clock {
    let time_units = facts.units_named(&TIME_SERVICES);
    let ntp_enabled =
        (!time_units.is_empty()).then(|| time_units.iter().any(|unit| unit.is_active()));
    let synchronized = if let Some(chrony) = raw.block("chrony") {
        chrony.iter().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "Leap status").then(|| value.trim() == "Normal")
        })
    } else if raw.has("timesync") {
        Some(true)
    } else if facts.unit_active(&["systemd-timesyncd"]) {
        Some(false)
    } else {
        None
    };
    let offset_seconds = raw
        .first("now")
        .and_then(|now| now.trim().parse::<i64>().ok())
        .map(|now| {
            let started = window.started.unix_seconds() - 1;
            let finished = window.finished.unix_seconds() + 1;
            if now < started {
                now - started
            } else if now > finished {
                now - finished
            } else {
                0
            }
        });
    Clock {
        synchronized,
        ntp_enabled,
        offset_seconds,
    }
}

fn provider(raw: &Raw) -> Provider {
    let dmi = |key: &str| {
        raw.all("dmi").find_map(|rest| {
            let value = rest
                .strip_prefix(key)?
                .strip_prefix(' ')
                .unwrap_or_default();
            non_empty(Some(value))
        })
    };
    let vendor = dmi("sys_vendor");
    let product = dmi("product_name");
    let asset = dmi("chassis_asset_tag").unwrap_or_default();
    let cloud_id = non_empty(raw.first("cloud"));
    let cloud = cloud_id.as_deref().unwrap_or_default();
    let maker = vendor.as_deref().unwrap_or_default();
    let kind = if cloud == "oracle" || asset == "OracleCloud.com" {
        Some(ProviderKind::Oracle)
    } else if cloud.starts_with("aws") || maker == "Amazon EC2" {
        Some(ProviderKind::Aws)
    } else if cloud == "gce" || maker == "Google" {
        Some(ProviderKind::Google)
    } else if cloud.starts_with("azure") || asset == "7783-7084-3265-9085-8269-3286-77" {
        Some(ProviderKind::Azure)
    } else if cloud == "hetzner" || maker == "Hetzner" {
        Some(ProviderKind::Hetzner)
    } else if cloud == "digitalocean" || maker == "DigitalOcean" {
        Some(ProviderKind::DigitalOcean)
    } else if !matches!(
        cloud,
        "" | "nocloud" | "none" | "unknown" | "lxd" | "disabled"
    ) {
        Some(ProviderKind::Other)
    } else {
        None
    };
    Provider {
        kind,
        vendor,
        product,
        cloud_id,
    }
}

/// A socket from `/proc/net/{tcp,udp}{,6}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Socket {
    transport: Transport,
    address: IpAddr,
    port: u16,
    uid: u32,
    inode: u64,
}

fn sockets(raw: &Raw) -> Vec<Socket> {
    let mut sockets = Vec::new();
    for (block, transport) in [("tcp", Transport::Tcp), ("udp", Transport::Udp)] {
        for line in raw.lines(block) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (Some(local), Some(uid), Some(inode)) = (words.get(1), words.get(7), words.get(9))
            else {
                continue;
            };
            let Some((address, port)) = local.split_once(':') else {
                continue;
            };
            let (Some(address), Ok(port), Ok(uid), Ok(inode)) = (
                kernel_address(address),
                u16::from_str_radix(port, 16),
                uid.parse(),
                inode.parse(),
            ) else {
                continue;
            };
            let socket = Socket {
                transport,
                address,
                port,
                uid,
                inode,
            };
            if !sockets.iter().any(|known: &Socket| {
                (known.transport, known.address, known.port) == (transport, address, port)
            }) {
                sockets.push(socket);
            }
        }
    }
    sockets
}

/// Decodes the kernel's hex address: 32-bit words in host order (little-endian on the hosts a
/// hub runs on), one word for IPv4 and four for IPv6.
fn kernel_address(hex: &str) -> Option<IpAddr> {
    let word = |index: usize| {
        let text = hex.get(index * 8..index * 8 + 8)?;
        u32::from_str_radix(text, 16).ok().map(u32::swap_bytes)
    };
    match hex.len() {
        8 => Some(IpAddr::V4(Ipv4Addr::from(word(0)?))),
        32 => {
            let mut octets = [0_u8; 16];
            for index in 0..4 {
                octets[index * 4..index * 4 + 4].copy_from_slice(&word(index)?.to_be_bytes());
            }
            let address = Ipv6Addr::from(octets);
            Some(
                address
                    .to_ipv4_mapped()
                    .map_or(IpAddr::V6(address), IpAddr::V4),
            )
        }
        _ => None,
    }
}

/// Processes and the ports they serve by default, to infer an owner.
const DEFAULT_PORTS: [(&str, &[u16]); 12] = [
    ("nginx", &[HTTP_PORT, REALITY_PORT]),
    ("apache2", &[HTTP_PORT, REALITY_PORT]),
    ("httpd", &[HTTP_PORT, REALITY_PORT]),
    ("caddy", &[HTTP_PORT, REALITY_PORT]),
    ("haproxy", &[HTTP_PORT, REALITY_PORT]),
    ("traefik", &[HTTP_PORT, REALITY_PORT]),
    ("xray", &[REALITY_PORT]),
    ("sing-box", &[REALITY_PORT]),
    ("groupn-hub", &[REALITY_PORT, FRAME_PORT]),
    ("groupn-server", &[SERVER_PORT]),
    ("sshd", &[22]),
    ("chronyd", &[123, 323]),
];

fn listeners(raw: &Raw, facts: &Facts, web_servers: &[WebServer]) -> Vec<Listener> {
    let users: HashMap<u32, &str> = raw
        .all("uid")
        .filter_map(|rest| {
            let (uid, name) = rest.split_once(' ')?;
            Some((uid.parse().ok()?, name))
        })
        .filter(|(_, name)| *name != "?")
        .collect();
    let seen: HashMap<u64, u32> = raw
        .all("sock")
        .filter_map(|rest| {
            let (inode, pid) = rest.split_once(' ')?;
            Some((inode.parse().ok()?, pid.trim().parse().ok()?))
        })
        .collect();
    let wireguard_links = !raw.lines("wg-links").is_empty();
    let mut listeners: Vec<Listener> = sockets(raw)
        .into_iter()
        .map(|socket| {
            let user = users.get(&socket.uid).copied();
            let owner = seen
                .get(&socket.inode)
                .and_then(|pid| {
                    let process = facts.processes.iter().find(|process| process.pid == *pid)?;
                    Some(PortOwner {
                        process: process.name.to_owned(),
                        pid: Some(process.pid),
                        evidence: OwnerEvidence::Seen,
                        basis: "the socket is among its open files".to_owned(),
                    })
                })
                .or_else(|| infer_owner(&socket, user, facts, web_servers, wireguard_links));
            Listener {
                transport: socket.transport,
                address: socket.address,
                port: socket.port,
                user: user.map(str::to_owned),
                owner,
            }
        })
        .collect();
    listeners.sort_by_key(|listener| (listener.transport, listener.port, listener.address));
    listeners
}

fn infer_owner(
    socket: &Socket,
    user: Option<&str>,
    facts: &Facts,
    web_servers: &[WebServer],
    wireguard_links: bool,
) -> Option<PortOwner> {
    let inferred = |process: &Process, basis: String| PortOwner {
        process: process.name.to_owned(),
        pid: Some(process.pid),
        evidence: OwnerEvidence::Inferred,
        basis,
    };
    let protocol = match socket.transport {
        Transport::Tcp => "tcp",
        Transport::Udp => "udp",
    };
    let port = socket.port.to_string();
    if let Some(proxy) = facts.processes.iter().find(|process| {
        process.name == "docker-proxy"
            && option_value(process.args, "-proto") == Some(protocol)
            && option_value(process.args, "-host-port") == Some(port.as_str())
    }) {
        return Some(inferred(proxy, "docker-proxy's arguments".to_owned()));
    }
    let wireguard_port = socket.inode == 0 || socket.port == WG_PORT;
    if socket.transport == Transport::Udp && socket.uid == 0 && wireguard_port && wireguard_links {
        return Some(PortOwner {
            process: "kernel WireGuard".to_owned(),
            pid: None,
            evidence: OwnerEvidence::Inferred,
            basis: "a root UDP socket on WireGuard's port, with WireGuard links up".to_owned(),
        });
    }
    let user = user?;
    let candidates: Vec<&Process> = facts
        .processes
        .iter()
        .filter(|process| same_user(process.user, user))
        .filter(|process| DEFAULT_PORTS.iter().any(|(name, _)| *name == process.name))
        .collect();
    let by_config: Vec<&Process> = candidates
        .iter()
        .copied()
        .filter(|process| {
            web_servers.iter().any(|server| {
                server_process_names(server.kind).contains(&process.name)
                    && server.sites.iter().any(|site| {
                        site.listens
                            .iter()
                            .any(|listen| listen_port(listen) == Some(socket.port))
                    })
            })
        })
        .collect();
    if let Some(process) = single_name(&by_config) {
        let basis = format!("its config listens on {}", socket.port);
        return Some(inferred(process, basis));
    }
    let by_default: Vec<&Process> = candidates
        .iter()
        .copied()
        .filter(|process| {
            DEFAULT_PORTS
                .iter()
                .any(|(name, ports)| *name == process.name && ports.contains(&socket.port))
        })
        .collect();
    if let Some(process) = single_name(&by_default) {
        let basis = format!(
            "the only process of {user} that serves {} by default",
            socket.port
        );
        return Some(inferred(process, basis));
    }
    single_name(&candidates)
        .map(|process| inferred(process, format!("the only known service running as {user}")))
}

/// Returns the first process when all of them have one name.
fn single_name<'a, 'b>(processes: &[&'b Process<'a>]) -> Option<&'b Process<'a>> {
    let first = processes.first()?;
    processes
        .iter()
        .all(|process| process.name == first.name)
        .then_some(*first)
}

/// Whether a `ps` user column names `user`; procps cuts long names to 7 characters and a `+`.
fn same_user(column: &str, user: &str) -> bool {
    column == user
        || column
            .strip_suffix('+')
            .is_some_and(|prefix| user.starts_with(prefix))
}

/// Returns the word after `option` in a command line.
fn option_value<'a>(args: &'a str, option: &str) -> Option<&'a str> {
    let mut words = args.split_whitespace();
    words.find(|word| *word == option)?;
    words.next()
}

/// Returns the port of a listen value: `443 ssl`, `[::]:443`, `*:443`, `0.0.0.0:80`, `:443`.
fn listen_port(listen: &str) -> Option<u16> {
    let first = listen.split_whitespace().next()?;
    let port = first.rsplit_once(':').map_or(first, |(_, port)| port);
    port.parse().ok()
}

fn server_process_names(kind: WebServerKind) -> &'static [&'static str] {
    match kind {
        WebServerKind::Nginx => &["nginx"],
        WebServerKind::Caddy => &["caddy"],
        WebServerKind::Apache => &["apache2", "httpd"],
        WebServerKind::Haproxy => &["haproxy"],
        WebServerKind::Traefik => &["traefik"],
    }
}

fn web_servers(raw: &Raw, facts: &Facts, notes: &mut Vec<String>) -> Vec<WebServer> {
    let kinds = [
        (WebServerKind::Nginx, "nginx", "nginx"),
        (WebServerKind::Caddy, "caddy", "caddy"),
        (WebServerKind::Apache, "apache", "apache2"),
        (WebServerKind::Haproxy, "haproxy", "haproxy"),
        (WebServerKind::Traefik, "traefik", "traefik"),
    ];
    let mut servers = Vec::new();
    for (kind, conf, version_name) in kinds {
        let names = server_process_names(kind);
        let packages: Vec<&str> = match kind {
            WebServerKind::Apache => vec!["apache2", "httpd"],
            _ => names.to_vec(),
        };
        let (lines, unreadable) = conf_lines(raw.lines(&format!("conf {conf}")));
        let present = facts.has_bin(names)
            || facts.has_package(&packages)
            || facts.running(names)
            || !facts.units_named(names).is_empty()
            || !lines.is_empty()
            || !unreadable.is_empty();
        if !present {
            continue;
        }
        for path in &unreadable {
            notes.push(format!("{path} cannot be read without root."));
        }
        let version = facts
            .version(version_name)
            .or_else(|| {
                facts
                    .version("httpd")
                    .filter(|_| kind == WebServerKind::Apache)
            })
            .or_else(|| {
                packages
                    .iter()
                    .find_map(|name| facts.package(name))
                    .map(|package| package.version.clone())
            });
        servers.push(WebServer {
            kind,
            version,
            running: facts.running(names) || facts.unit_active(names),
            sites: sites(kind, &lines),
            unreadable: unreadable.iter().map(|path| (*path).to_owned()).collect(),
            nginx: (kind == WebServerKind::Nginx).then(|| nginx_facts(raw, &lines)),
        });
    }
    servers
}

/// The stream module from `nginx -V`'s configure flags and the module files found, and the
/// config lines a stream front must not override.
fn nginx_facts(raw: &Raw, lines: &[ConfLine]) -> NginxFacts {
    let stream = raw.first("nginx-stream").map(|flags| {
        let flags: Vec<&str> = flags.split_whitespace().collect();
        if !flags.contains(&"--with-stream_ssl_preread_module") {
            StreamModule::Absent
        } else if flags.contains(&"--with-stream") {
            StreamModule::BuiltIn
        } else if flags.contains(&"--with-stream=dynamic") {
            StreamModule::Dynamic {
                file: raw.first("nginx-stream-module").map(str::to_owned),
            }
        } else {
            StreamModule::Absent
        }
    });
    let mut facts = NginxFacts {
        stream,
        ..NginxFacts::default()
    };
    for line in lines {
        let code = line.content.split('#').next().unwrap_or_default().trim();
        let keyword = code
            .split(|c: char| c.is_whitespace() || c == '{' || c == ';')
            .next()
            .unwrap_or_default();
        let found = match keyword {
            "stream" if code.contains('{') => &mut facts.stream_blocks,
            "real_ip_header" | "set_real_ip_from" => &mut facts.real_ip,
            _ => continue,
        };
        if !found.iter().any(|file| file == line.file) {
            found.push(line.file.to_owned());
        }
    }
    facts
}

fn sites(kind: WebServerKind, lines: &[ConfLine]) -> Vec<Site> {
    let mut sites: Vec<Site> = Vec::new();
    for line in lines {
        let index = match sites.iter().position(|site| site.file == line.file) {
            Some(index) => index,
            None => {
                sites.push(Site {
                    file: line.file.to_owned(),
                    names: Vec::new(),
                    listens: Vec::new(),
                });
                sites.len() - 1
            }
        };
        let site = &mut sites[index];
        let content = line.content.trim_end_matches([';', '{']).trim();
        let (keyword, value) = content
            .split_once(char::is_whitespace)
            .unwrap_or((content, ""));
        let value = value.trim();
        match kind {
            WebServerKind::Nginx => match keyword {
                "listen" => site.listens.push(value.to_owned()),
                "server_name" => site.names.extend(words(value)),
                "ssl_preread" if value == "on" => {
                    site.listens
                        .push("stream with ssl_preread (SNI routing)".to_owned());
                }
                _ => {}
            },
            WebServerKind::Apache => match keyword.to_ascii_lowercase().as_str() {
                "<virtualhost" => site.listens.push(value.trim_end_matches('>').to_owned()),
                "listen" => site.listens.push(value.to_owned()),
                "servername" | "serveralias" => site.names.extend(words(value)),
                _ => {}
            },
            WebServerKind::Haproxy => match keyword {
                "frontend" | "listen" => site.names.extend(words(value)),
                "bind" => site.listens.push(value.to_owned()),
                _ => {}
            },
            WebServerKind::Caddy | WebServerKind::Traefik => {
                for address in content.split([',', ' ']).map(str::trim) {
                    if address.is_empty() || address.starts_with('(') {
                        continue;
                    }
                    if address.starts_with(':') {
                        site.listens.push(address.to_owned());
                    } else {
                        site.names.push(address.to_owned());
                    }
                }
            }
        }
    }
    sites.retain(|site| !site.names.is_empty() || !site.listens.is_empty());
    sites
}

fn words(value: &str) -> impl Iterator<Item = String> + '_ {
    value.split_whitespace().map(str::to_owned)
}

fn containers(raw: &Raw, facts: &Facts, notes: &mut Vec<String>) -> Containers {
    let published_ports: Vec<u16> = facts
        .processes
        .iter()
        .filter(|process| process.name == "docker-proxy")
        .filter_map(|process| option_value(process.args, "-host-port")?.parse().ok())
        .collect::<BTreeSet<u16>>()
        .into_iter()
        .collect();
    let docker_present = facts.has_bin(&["docker"])
        || facts.has_package(&["docker-ce", "docker.io", "moby-engine"])
        || !facts.units_named(&["docker"]).is_empty()
        || raw.has("docker-socket");
    let docker = docker_present.then(|| {
        let listed = raw.block("docker");
        if raw.has("docker-socket") {
            notes.push(
                "The docker socket is closed to this account, so containers are not listed."
                    .to_owned(),
            );
        }
        ContainerEngine {
            version: facts.version("docker"),
            running: facts.unit_active(&["docker"]) || facts.running(&["dockerd"]),
            listed: listed.is_some(),
            containers: listed
                .unwrap_or_default()
                .iter()
                .filter_map(|line| {
                    let mut parts = line.splitn(3, '|');
                    let name = parts.next().filter(|name| !name.is_empty())?;
                    Some(Container {
                        name: name.to_owned(),
                        image: parts.next().and_then(|image| non_empty(Some(image))),
                        ports: parts.next().and_then(|ports| non_empty(Some(ports))),
                    })
                })
                .collect(),
            published_ports,
        }
    });
    let podman_present = facts.has_bin(&["podman"]) || facts.has_package(&["podman"]);
    let podman = podman_present.then(|| {
        notes.push("Podman's rootful containers need root to list.".to_owned());
        let user_containers = raw.block("podman-user");
        ContainerEngine {
            version: facts.version("podman"),
            running: facts.unit_active(&["podman"]) || facts.running(&["conmon"]),
            listed: user_containers.is_some(),
            containers: user_containers
                .unwrap_or_default()
                .iter()
                .filter_map(|line| line.trim().strip_prefix("\"names\":[\""))
                .map(|rest| Container {
                    name: rest.trim_end_matches([']', '"', '}']).to_owned(),
                    image: None,
                    ports: None,
                })
                .collect(),
            published_ports: Vec::new(),
        }
    });
    Containers { docker, podman }
}

fn vpn_stacks(raw: &Raw, facts: &Facts, groupn_present: bool) -> Vec<VpnStack> {
    let (config, _) = conf_lines(raw.lines("conf proxy"));
    let interfaces: Vec<String> = raw
        .lines("wg-links")
        .iter()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(|name| name.trim_end_matches(':').to_owned())
        .collect();
    let docker_names: Vec<&str> = facts
        .processes
        .iter()
        .filter(|process| process.name == "docker-proxy")
        .map(|process| process.args)
        .collect();
    let containers = raw.lines("docker");
    let container_named = |name: &str| {
        containers.iter().any(|line| line.contains(name))
            || docker_names.iter().any(|args| args.contains(name))
    };
    let kinds: [(VpnKind, &[&str], &[&str]); 12] = [
        (
            VpnKind::Xray,
            &["xray"],
            &["/usr/local/etc/xray", "/etc/xray"],
        ),
        (VpnKind::SingBox, &["sing-box"], &["/etc/sing-box"]),
        (VpnKind::V2ray, &["v2ray"], &[]),
        (VpnKind::Hysteria, &["hysteria", "hysteria-server"], &[]),
        (VpnKind::WireGuard, &["wg-quick"], &[]),
        (
            VpnKind::OpenVpn,
            &["openvpn", "openvpn-server", "openvpn-client"],
            &[],
        ),
        (VpnKind::XUi, &["x-ui"], &["/usr/local/x-ui", "/etc/x-ui"]),
        (
            VpnKind::Marzban,
            &["marzban"],
            &["/opt/marzban", "/var/lib/marzban"],
        ),
        (VpnKind::Outline, &["outline"], &["/opt/outline"]),
        (VpnKind::Tailscale, &["tailscale", "tailscaled"], &[]),
        (
            VpnKind::SoftEther,
            &["vpnserver", "softether-vpnserver"],
            &[
                "/usr/local/vpnserver",
                "/opt/vpnserver",
                "/usr/libexec/softether",
            ],
        ),
        (
            VpnKind::Ipsec,
            &[
                "strongswan",
                "strongswan-starter",
                "charon",
                "charon-systemd",
                "ipsec",
                "pluto",
                "xl2tpd",
            ],
            &[],
        ),
    ];
    let mut stacks = Vec::new();
    for (kind, names, paths) in kinds {
        let units: Vec<String> = facts
            .units_named(names)
            .iter()
            .filter(|unit| kind != VpnKind::WireGuard || unit.name.contains('@'))
            .map(|unit| unit.name.clone())
            .collect();
        let present = match kind {
            VpnKind::WireGuard => !interfaces.is_empty() || !units.is_empty(),
            VpnKind::Marzban => facts.has_path(paths) || container_named("marzban"),
            VpnKind::Outline => facts.has_path(paths) || container_named("shadowbox"),
            _ => {
                facts.has_bin(names)
                    || facts.has_package(names)
                    || facts.running(names)
                    || !units.is_empty()
                    || facts.has_path(paths)
            }
        };
        if !present {
            continue;
        }
        let file_key = match kind {
            VpnKind::Xray => Some("xray"),
            VpnKind::SingBox => Some("sing-box"),
            _ => None,
        };
        let stack_interfaces = match kind {
            VpnKind::WireGuard => interfaces.clone(),
            _ => Vec::new(),
        };
        let part_of_groupn = kind == VpnKind::WireGuard
            && groupn_present
            && stack_interfaces.iter().all(|name| name == "wg0")
            && units.iter().all(|name| name == "wg-quick@wg0.service");
        let version = match kind {
            VpnKind::WireGuard => facts.version("wireguard-tools"),
            _ => names.iter().find_map(|name| facts.version(name)),
        };
        stacks.push(VpnStack {
            kind,
            version,
            running: facts.running(names)
                || facts.unit_active(names)
                || (kind == VpnKind::WireGuard && !stack_interfaces.is_empty()),
            units,
            interfaces: stack_interfaces,
            config: config
                .iter()
                .filter(|line| file_key.is_some_and(|key| line.file.contains(key)))
                .map(|line| format!("{}: {}", line.file, line.content))
                .collect(),
            part_of_groupn,
        });
    }
    stacks
}

fn groupn(raw: &Raw, facts: &Facts) -> Option<GroupnInstall> {
    let ours = |name: &str| {
        name.starts_with("groupn-")
            || name == "wg-quick@wg0.service"
            || name == "wg-quick@groupn0.service"
    };
    let units: Vec<Unit> = facts
        .units
        .iter()
        .filter(|unit| ours(&unit.name))
        .cloned()
        .collect();
    let paths: Vec<PathEntry> = facts
        .paths
        .iter()
        .filter(|entry| entry.path.contains("groupn"))
        .cloned()
        .collect();
    let server_version = facts
        .package("groupn-server")
        .map(|package| package.version.clone());
    let present = server_version.is_some()
        || facts.has_bin(&["groupn-server", "groupn-hub"])
        || units.iter().any(|unit| unit.name.starts_with("groupn-"))
        || !paths.is_empty();
    let (record, _) = conf_lines(raw.lines("conf groupn-setup"));
    let setup = record
        .first()
        .and_then(|line| serde_json::from_str(line.content).ok());
    present.then(|| GroupnInstall {
        server_version,
        hub_version: facts.version("groupn-hub"),
        units,
        paths,
        setup,
    })
}

fn firewall(raw: &Raw, facts: &Facts, notes: &mut Vec<String>) -> Firewall {
    let mut tools = Vec::new();
    let (ufw, ufw_unreadable) = conf_lines(raw.lines("conf ufw"));
    if facts.has_bin(&["ufw"]) || facts.has_package(&["ufw"]) {
        let enabled = ufw
            .iter()
            .find_map(|line| line.content.strip_prefix("ENABLED="));
        tools.push(FirewallTool {
            kind: FirewallKind::Ufw,
            active: enabled.map(|value| value.trim_matches('"') == "yes"),
            details: enabled
                .map(|value| format!("ENABLED={value}"))
                .into_iter()
                .collect(),
        });
    }
    let (firewalld, _) = conf_lines(raw.lines("conf firewalld"));
    let (zones, _) = conf_lines(raw.lines("conf firewalld-zones"));
    if facts.has_bin(&["firewall-cmd"])
        || facts.has_package(&["firewalld"])
        || !facts.units_named(&["firewalld"]).is_empty()
    {
        let details = firewalld
            .iter()
            .map(|line| line.content.to_owned())
            .chain(zones.iter().map(|line| {
                let zone = line.file.rsplit('/').next().unwrap_or(line.file);
                format!("{zone}: {}", line.content)
            }))
            .collect();
        tools.push(FirewallTool {
            kind: FirewallKind::Firewalld,
            active: unit_state(facts, "firewalld"),
            details,
        });
    }
    let (nftables, _) = conf_lines(raw.lines("conf nftables-saved"));
    if facts.has_bin(&["nft"]) {
        tools.push(FirewallTool {
            kind: FirewallKind::Nftables,
            active: unit_state(facts, "nftables"),
            details: nftables
                .iter()
                .filter(|line| !line.content.starts_with("chain"))
                .map(|line| line.content.to_owned())
                .collect(),
        });
    }
    if facts.has_bin(&["iptables"]) {
        let active = unit_state(facts, "netfilter-persistent").or(unit_state(facts, "iptables"));
        tools.push(FirewallTool {
            kind: FirewallKind::Iptables,
            active,
            details: Vec::new(),
        });
    }
    let (saved, saved_unreadable) = conf_lines(raw.lines("conf iptables-saved"));
    for path in ufw_unreadable.iter().chain(&saved_unreadable) {
        notes.push(format!("{path} cannot be read without root."));
    }
    if !tools.is_empty() {
        notes.push(
            "Live firewall rules need root; the survey read the saved rule files only.".to_owned(),
        );
    }
    notes.push(
        "A cloud security list or network firewall (Oracle's VCN security list, AWS security \
         groups) cannot be seen from the host; check it in the provider's console."
            .to_owned(),
    );
    Firewall {
        tools,
        saved_rules: saved_rules(&saved),
    }
}

fn unit_state(facts: &Facts, name: &str) -> Option<bool> {
    let units = facts.units_named(&[name]);
    (!units.is_empty()).then(|| units.iter().any(|unit| unit.is_active()))
}

/// Reads the first saved IPv4 rules file: its INPUT and FORWARD catch-alls and the ports INPUT
/// accepts before its catch-all.
fn saved_rules(lines: &[ConfLine]) -> Option<SavedRules> {
    let file = lines
        .iter()
        .map(|line| line.file)
        .find(|file| !is_ipv6_rules(file))?;
    let mut rules = SavedRules {
        file: file.to_owned(),
        input_catch_all: None,
        forward_catch_all: None,
        input_open_tcp: Vec::new(),
        input_open_udp: Vec::new(),
    };
    for line in lines.iter().filter(|line| line.file == file) {
        let words: Vec<&str> = line.content.split_whitespace().collect();
        let (chain, rest) = match words.as_slice() {
            ["-A", chain, rest @ ..] => (*chain, rest),
            [policy, target, ..] if policy.starts_with(':') => {
                let catch_all =
                    matches!(*target, "DROP" | "REJECT").then(|| format!("policy {target}"));
                match &policy[1..] {
                    "INPUT" => rules.input_catch_all = rules.input_catch_all.take().or(catch_all),
                    "FORWARD" => {
                        rules.forward_catch_all = rules.forward_catch_all.take().or(catch_all);
                    }
                    _ => {}
                }
                continue;
            }
            _ => continue,
        };
        let catch_all = matches!(rest, ["-j", "REJECT" | "DROP", ..]);
        let open_input = rules.input_catch_all.as_deref().is_none_or(is_policy);
        let open_forward = rules.forward_catch_all.as_deref().is_none_or(is_policy);
        match chain {
            "INPUT" if open_input => {
                if catch_all {
                    rules.input_catch_all = Some(line.content.to_owned());
                } else if option_value(line.content, "-j") == Some("ACCEPT") {
                    let open = match option_value(line.content, "-p") {
                        Some("tcp") => &mut rules.input_open_tcp,
                        Some("udp") => &mut rules.input_open_udp,
                        _ => continue,
                    };
                    let ports = option_value(line.content, "--dport")
                        .or_else(|| option_value(line.content, "--dports"))
                        .unwrap_or_default();
                    open.extend(ports.split(',').filter_map(|port| port.parse::<u16>().ok()));
                }
            }
            "FORWARD" if catch_all && open_forward => {
                rules.forward_catch_all = Some(line.content.to_owned());
            }
            _ => {}
        }
    }
    Some(rules)
}

/// Whether a saved rules file is for IPv6: `rules.v6`, `ip6tables`, `ip6tables.rules`.
fn is_ipv6_rules(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.contains("ip6tables") || name.ends_with(".v6")
}

/// Whether a catch-all came from a chain's policy, which rules after it still precede.
fn is_policy(rule: &str) -> bool {
    rule.starts_with("policy ")
}

const ADMIN_GROUPS: [&str; 3] = ["sudo", "wheel", "admin"];

fn sudo(raw: &Raw, facts: &Facts) -> Sudo {
    let (user, uid) = account(raw);
    let user = user.unwrap_or_default();
    let groups: Vec<&str> = raw
        .first("groups")
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    let installed = facts.has_bin(&["sudo"]);
    let mut evidence = Vec::new();
    if uid == Some(0) {
        evidence.push("The survey ran as root.".to_owned());
        return Sudo {
            verdict: SudoVerdict::Root,
            installed,
            evidence,
        };
    }
    let admin_group = groups.iter().find(|group| ADMIN_GROUPS.contains(group));
    if let Some(group) = admin_group {
        evidence.push(format!("{user} is in the {group} group."));
    }
    let (cloud, _) = conf_lines(raw.lines("conf cloud-sudo"));
    let cloud_default = cloud.iter().find(|line| {
        line.content.strip_prefix("name:").map(str::trim) == Some(user.as_str())
            && cloud
                .iter()
                .any(|other| other.file == line.file && other.content.contains("NOPASSWD"))
    });
    if let Some(line) = cloud_default {
        evidence.push(format!(
            "cloud-init's default user is {user}, with NOPASSWD ({}).",
            line.file
        ));
    }
    let (sudoers, unreadable) = conf_lines(raw.lines("conf sudoers"));
    let rule = sudoers.iter().find(|line| {
        let who = line.content.split_whitespace().next().unwrap_or_default();
        who == user
            || who
                .strip_prefix('%')
                .is_some_and(|group| groups.contains(&group))
    });
    if let Some(line) = rule {
        evidence.push(format!("{}: {}", line.file, line.content));
    }
    if !unreadable.is_empty() {
        evidence.push("The sudoers files cannot be read without root.".to_owned());
    }
    if !installed {
        evidence.push("sudo is not on the PATH.".to_owned());
    }
    let verdict = if !installed {
        SudoVerdict::NotInstalled
    } else if cloud_default.is_some() || rule.is_some() {
        SudoVerdict::Likely
    } else if admin_group.is_some() {
        SudoVerdict::Possible
    } else {
        SudoVerdict::Unknown
    };
    Sudo {
        verdict,
        installed,
        evidence,
    }
}

fn forwarding(raw: &Raw, notes: &mut Vec<String>) -> Forwarding {
    let (persisted, _) = conf_lines(raw.lines("conf sysctl"));
    let (log_source, ip_forward_denials) = match raw.block_with_prefix("denials ") {
        Some((source, lines)) => (
            Some(source.to_owned()),
            lines.iter().map(|line| (*line).to_owned()).collect(),
        ),
        None => {
            let apparmor_on = raw
                .first("apparmor")
                .is_some_and(|value| value.trim() == "Y");
            if raw.has("denials-unreadable") && apparmor_on {
                notes.push(
                    "This account cannot read the kernel log, so AppArmor denials are unknown."
                        .to_owned(),
                );
            }
            (None, Vec::new())
        }
    };
    Forwarding {
        ipv4: raw
            .first("ip-forward")
            .and_then(|value| match value.trim() {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            }),
        persisted: persisted
            .iter()
            .map(|line| format!("{}: {}", line.file, line.content))
            .collect(),
        apparmor: AppArmor {
            enabled: raw.first("apparmor").map(|value| value.trim() == "Y"),
            wg_quick_profiles: raw
                .all("apparmor-profile")
                .filter_map(|rest| rest.strip_prefix("wg-quick "))
                .map(str::to_owned)
                .collect(),
            log_source,
            ip_forward_denials,
        },
    }
}

fn reality(raw: &Raw) -> RealityProbe {
    let mut probe = RealityProbe {
        target: raw.first("target").unwrap_or_default().to_owned(),
        addresses: raw
            .first("reality-addresses")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|address| address.parse().ok())
            .collect(),
        tool: None,
        tls13: None,
        http2: None,
        certificate_valid: None,
        connect_ms: None,
        handshake_ms: None,
        error: None,
    };
    if let Some(curl) = raw.first("reality-curl") {
        probe.tool = Some("curl".to_owned());
        let words: Vec<&str> = curl.split_whitespace().collect();
        let exit = words.first().and_then(|exit| exit.parse::<u32>().ok());
        let millis = |index: usize| {
            words
                .get(index)
                .and_then(|seconds| seconds.parse::<f64>().ok())
                .filter(|seconds| *seconds > 0.0)
                .map(|seconds| (seconds * 1000.0).round() as u32)
        };
        match exit {
            Some(0) | Some(60) => {
                probe.tls13 = Some(true);
                probe.http2 = words.get(1).map(|version| *version == "2");
                probe.certificate_valid = words.get(2).map(|result| *result == "0");
                probe.connect_ms = millis(3);
                probe.handshake_ms = millis(4);
                if exit == Some(60) {
                    probe.error = Some("the certificate is not trusted (curl 60)".to_owned());
                }
            }
            Some(35) => {
                probe.tls13 = Some(false);
                probe.error = Some("no TLS 1.3 handshake (curl 35)".to_owned());
            }
            Some(code) => {
                let reason = match code {
                    6 => "the name does not resolve",
                    7 => "the connection was refused or the target is unreachable",
                    28 => "the connection timed out",
                    _ => "curl failed",
                };
                probe.error = Some(format!("{reason} (curl {code})"));
            }
            None => probe.error = Some("curl gave no result".to_owned()),
        }
    } else if let Some(lines) = raw.block("reality-openssl") {
        probe.tool = Some("openssl".to_owned());
        probe.tls13 =
            Some(lines.iter().any(|line| {
                line.starts_with("New, TLSv1.3") || line.trim() == "Protocol: TLSv1.3"
            }));
        probe.http2 = Some(lines.iter().any(|line| line.trim() == "ALPN protocol: h2"));
        probe.certificate_valid = lines
            .iter()
            .find_map(|line| line.trim().strip_prefix("Verify return code: "))
            .map(|code| code.starts_with("0 "));
        if probe.tls13 == Some(false) {
            probe.error = Some("no TLS 1.3 handshake (openssl)".to_owned());
        }
    } else {
        probe.error = Some("the host has neither curl nor openssl".to_owned());
    }
    probe
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(now: i64) -> Window {
        Window {
            started: Timestamp::from_unix_seconds(now),
            finished: Timestamp::from_unix_seconds(now + 3),
        }
    }

    fn fixture(name: &str, output: &str) -> SurveyReport {
        let now: i64 = output
            .lines()
            .find_map(|line| line.strip_prefix("now "))
            .and_then(|now| now.parse().ok())
            .unwrap();
        parse(output, name, window(now - 1)).unwrap()
    }

    #[test]
    fn test_kernel_address_when_ipv4_and_ipv6_decodes_host_order() {
        assert_eq!(
            kernel_address("3600007F"),
            Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 54)))
        );
        assert_eq!(
            kernel_address("00000000000000000000000001000000"),
            Some(IpAddr::V6(Ipv6Addr::LOCALHOST))
        );
        assert_eq!(
            kernel_address("0000000000000000FFFF00000100007F"),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(kernel_address("7F"), None);
    }

    #[test]
    fn test_version_of_when_tool_lines_finds_number() {
        let cases = [
            ("nginx version: nginx/1.24.0 (Ubuntu)", "1.24.0"),
            ("Server version: Apache/2.4.58 (Ubuntu)", "2.4.58"),
            (
                "wireguard-tools v1.0.20210914 - https://git.zx2c4.com/",
                "1.0.20210914",
            ),
            ("Docker version 27.3.1, build ce12230", "27.3.1"),
            ("groupn-hub 0.2.6", "0.2.6"),
            (
                "Xray 1.8.24 (Xray, Penetrates Everything.) 3f8aa6b (go1.22.0 linux/amd64)",
                "1.8.24",
            ),
        ];
        for (line, version) in cases {
            assert_eq!(version_of(line).as_deref(), Some(version), "{line}");
        }
        assert_eq!(version_of("nginx: command not found"), None);
    }

    #[test]
    fn test_listen_port_when_forms_differ_reads_port() {
        for (listen, port) in [
            ("443 ssl", 443),
            ("[::]:443 ssl", 443),
            ("*:443", 443),
            ("0.0.0.0:80", 80),
            (":8443", 8443),
        ] {
            assert_eq!(listen_port(listen), Some(port), "{listen}");
        }
        assert_eq!(listen_port("unix:/run/a.sock"), None);
    }

    #[test]
    fn test_saved_rules_when_oracle_default_finds_both_catch_alls() {
        let file = "/etc/iptables/rules.v4";
        let contents = [
            ":INPUT ACCEPT [0:0]",
            ":FORWARD ACCEPT [0:0]",
            "-A INPUT -m state --state RELATED,ESTABLISHED -j ACCEPT",
            "-A INPUT -p icmp -j ACCEPT",
            "-A INPUT -p udp --sport 123 -j ACCEPT",
            "-A INPUT -p tcp -m state --state NEW -m tcp --dport 22 -j ACCEPT",
            "-A INPUT -j REJECT --reject-with icmp-host-prohibited",
            "-A INPUT -p tcp --dport 443 -j ACCEPT",
            "-A FORWARD -j REJECT --reject-with icmp-host-prohibited",
        ];
        let lines: Vec<ConfLine> = contents
            .iter()
            .map(|content| ConfLine { file, content })
            .collect();
        let rules = saved_rules(&lines).unwrap();
        assert_eq!(
            rules.input_catch_all.as_deref(),
            Some("-A INPUT -j REJECT --reject-with icmp-host-prohibited")
        );
        assert_eq!(
            rules.forward_catch_all.as_deref(),
            Some("-A FORWARD -j REJECT --reject-with icmp-host-prohibited")
        );
        assert_eq!(rules.input_open_tcp, [22]);
        assert!(rules.input_open_udp.is_empty());
    }

    #[test]
    fn test_nginx_facts_when_arch_dynamic_module_reads_its_file_and_overrides() {
        let output = format!(
            "survey {SURVEY_FORMAT}\n\
             nginx-stream --with-stream=dynamic --with-stream_ssl_preread_module\n\
             nginx-stream-module /usr/lib/nginx/modules/ngx_stream_module.so\n\
             done\n"
        );
        let raw = Raw::read(&output, SURVEY_FORMAT).unwrap();
        let site = "/etc/nginx/sites-enabled/cf.conf";
        let lines = [
            ConfLine {
                file: site,
                content: "    set_real_ip_from 173.245.48.0/20;",
            },
            ConfLine {
                file: site,
                content: "    real_ip_header CF-Connecting-IP;",
            },
            ConfLine {
                file: "/etc/nginx/nginx.conf",
                content: "stream {",
            },
            ConfLine {
                file: "/etc/nginx/nginx.conf",
                content: "# stream {",
            },
        ];
        let facts = nginx_facts(&raw, &lines);
        assert_eq!(
            facts.stream,
            Some(StreamModule::Dynamic {
                file: Some("/usr/lib/nginx/modules/ngx_stream_module.so".to_owned())
            })
        );
        assert_eq!(facts.real_ip, [site]);
        assert_eq!(facts.stream_blocks, ["/etc/nginx/nginx.conf"]);
    }

    #[test]
    fn test_nginx_facts_when_flags_differ_tells_built_in_missing_and_unknown() {
        for (flags, expected) in [
            (
                "--with-stream --with-stream_ssl_preread_module",
                Some(StreamModule::BuiltIn),
            ),
            (
                "--with-stream=dynamic --with-stream_ssl_preread_module",
                Some(StreamModule::Dynamic { file: None }),
            ),
            ("--with-stream", Some(StreamModule::Absent)),
            ("", Some(StreamModule::Absent)),
        ] {
            let output = format!("survey {SURVEY_FORMAT}\nnginx-stream {flags}\ndone\n");
            let raw = Raw::read(&output, SURVEY_FORMAT).unwrap();
            assert_eq!(nginx_facts(&raw, &[]).stream, expected, "{flags}");
        }
        let output = format!("survey {SURVEY_FORMAT}\ndone\n");
        let raw = Raw::read(&output, SURVEY_FORMAT).unwrap();
        assert_eq!(nginx_facts(&raw, &[]).stream, None);
    }

    #[test]
    fn test_saved_rules_when_drop_policy_reports_policy() {
        let file = "/etc/sysconfig/iptables";
        let lines = [
            ConfLine {
                file,
                content: ":INPUT DROP [0:0]",
            },
            ConfLine {
                file,
                content: "-A INPUT -p tcp --dport 443 -j ACCEPT",
            },
        ];
        let rules = saved_rules(&lines).unwrap();
        assert_eq!(rules.input_catch_all.as_deref(), Some("policy DROP"));
        assert_eq!(rules.input_open_tcp, [443]);
        assert_eq!(rules.forward_catch_all, None);
    }

    #[test]
    fn test_saved_rules_when_arch_files_skips_ip6tables_rules() {
        let v6 = "/etc/iptables/ip6tables.rules";
        let v4 = "/etc/iptables/iptables.rules";
        let lines = [
            ConfLine {
                file: v6,
                content: "-A INPUT -j DROP",
            },
            ConfLine {
                file: v4,
                content: "-A INPUT -p udp --dport 51820 -j ACCEPT",
            },
        ];
        let rules = saved_rules(&lines).unwrap();
        assert_eq!(rules.file, v4);
        assert_eq!(rules.input_open_udp, [51820]);
        assert_eq!(rules.input_catch_all, None);
    }

    #[test]
    fn test_vpn_stacks_when_tailscale_and_ipsec_run_finds_both() {
        let output = "survey 1\nbegin ps\n\
            | 812 root tailscaled /usr/sbin/tailscaled --state=/var/lib/tailscale/tailscaled.state\n\
            | 901 root charon /usr/lib/ipsec/charon\n\
            end ps\nversion tailscale 1.92.3\napparmor N\ndenials-unreadable\ndone\n";
        let report = parse(output, "h", window(0)).unwrap();
        let kinds: Vec<VpnKind> = report.vpn_stacks.iter().map(|stack| stack.kind).collect();
        assert_eq!(kinds, [VpnKind::Tailscale, VpnKind::Ipsec]);
        assert_eq!(report.vpn_stacks[0].version.as_deref(), Some("1.92.3"));
        assert!(report.vpn_stacks.iter().all(|stack| stack.running));
        assert!(!report.notes.iter().any(|note| note.contains("kernel log")));
    }

    #[test]
    fn test_same_user_when_procps_cuts_name_matches_prefix() {
        assert!(same_user("systemd+", "systemd-resolve"));
        assert!(same_user("root", "root"));
        assert!(!same_user("www-data", "root"));
    }

    #[test]
    fn test_clock_offset_when_host_ahead_counts_past_window() {
        let output = "survey 1\nnow 1100\ndone\n";
        let report = parse(output, "h", window(1000)).unwrap();
        assert_eq!(report.system.clock.offset_seconds, Some(96));
        let report = parse("survey 1\nnow 1002\ndone\n", "h", window(1000)).unwrap();
        assert_eq!(report.system.clock.offset_seconds, Some(0));
    }

    fn free(report: &SurveyReport, transport: Transport, port: u16) -> bool {
        report.listeners_on(transport, port).is_empty()
    }

    fn owner(report: &SurveyReport, port: u16) -> Option<&PortOwner> {
        report
            .listeners_on(Transport::Tcp, port)
            .first()
            .and_then(|listener| listener.owner.as_ref())
    }

    #[test]
    fn test_fixture_ubuntu_fresh_reads_a_bare_cloud_image() {
        let report = fixture("ubuntu-fresh", include_str!("fixtures/ubuntu-fresh.txt"));
        let system = &report.system;
        assert_eq!(system.os_id.as_deref(), Some("ubuntu"));
        assert_eq!(system.os_version.as_deref(), Some("26.04"));
        assert_eq!(system.arch.as_deref(), Some("x86_64"));
        assert_eq!(system.init.as_deref(), Some("systemd"));
        assert_eq!(system.user.as_deref(), Some("ubuntu"));
        assert!(system.memory_total_mib.is_some_and(|total| total > 512));
        assert_eq!(system.disks.len(), 1);
        assert_eq!(system.clock.synchronized, Some(true));
        assert_eq!(system.clock.ntp_enabled, Some(true));
        for (transport, port) in shared::survey::HUB_PORTS {
            assert!(free(&report, transport, port), "{port}");
        }
        assert_eq!(
            owner(&report, 22).map(|owner| owner.process.as_str()),
            Some("sshd")
        );
        assert!(report.web_servers.is_empty());
        assert!(report.vpn_stacks.is_empty());
        assert!(report.groupn.is_none());
        let ufw = report
            .firewall
            .tools
            .iter()
            .find(|tool| tool.kind == FirewallKind::Ufw)
            .unwrap();
        assert_eq!(ufw.active, Some(false));
        assert_eq!(report.firewall.saved_rules, None);
        assert_eq!(report.sudo.verdict, SudoVerdict::Likely);
        assert_eq!(report.forwarding.ipv4, Some(false));
        let apparmor = &report.forwarding.apparmor;
        assert_eq!(apparmor.enabled, Some(true));
        assert_eq!(apparmor.wg_quick_profiles, ["/etc/apparmor.d/wg-quick"]);
        assert!(apparmor.ip_forward_denials.is_empty());
        assert_eq!(report.reality.target, "www.microsoft.com");
        assert_eq!(report.reality.tool.as_deref(), Some("curl"));
        assert_eq!(report.reality.tls13, Some(true));
        assert_eq!(report.reality.http2, Some(true));
        assert!(!report.reality.addresses.is_empty());
    }

    #[test]
    fn test_fixture_fedora_fresh_reads_chrony_and_podman() {
        let report = fixture("fedora-fresh", include_str!("fixtures/fedora-fresh.txt"));
        assert_eq!(report.system.os_id.as_deref(), Some("fedora"));
        assert_eq!(report.system.os_version.as_deref(), Some("45"));
        assert_eq!(report.system.clock.synchronized, Some(true));
        let podman = report.containers.podman.as_ref().unwrap();
        assert!(podman.version.is_some());
        assert!(report.containers.docker.is_none());
        assert_eq!(report.sudo.verdict, SudoVerdict::Likely);
        assert_eq!(report.forwarding.apparmor.enabled, Some(false));
        assert!(report.groupn.is_none());
        let reality = &report.reality;
        assert!(reality.addresses.is_empty());
        assert_eq!(reality.tls13, None);
        assert_eq!(
            reality.error.as_deref(),
            Some("the name does not resolve (curl 6)")
        );
    }

    #[test]
    fn test_fixture_nginx_on_443_infers_nginx_from_its_config() {
        let report = fixture("ubuntu-nginx", include_str!("fixtures/ubuntu-nginx.txt"));
        let nginx = &report.web_servers[0];
        assert_eq!(nginx.kind, WebServerKind::Nginx);
        assert!(nginx.running);
        assert!(
            nginx
                .version
                .as_deref()
                .is_some_and(|version| version.starts_with("1."))
        );
        let site = nginx
            .sites
            .iter()
            .find(|site| site.file.ends_with("lab-tls"))
            .unwrap();
        assert_eq!(site.names, ["lab.example.test", "www.lab.example.test"]);
        assert_eq!(site.listens, ["443 ssl", "[::]:443 ssl"]);
        for port in [REALITY_PORT, HTTP_PORT] {
            let owner = owner(&report, port).unwrap();
            assert_eq!(owner.process, "nginx");
            assert_eq!(owner.evidence, OwnerEvidence::Inferred);
            assert_eq!(report.listeners_on(Transport::Tcp, port).len(), 2);
        }
        assert!(free(&report, Transport::Tcp, SERVER_PORT));
    }

    #[test]
    fn test_fixture_groupn_026_hub_finds_the_install_and_forwarding_off() {
        let report = fixture("groupn-0.2.6", include_str!("fixtures/groupn-0.2.6.txt"));
        let groupn = report.groupn.as_ref().unwrap();
        assert!(
            groupn
                .server_version
                .as_deref()
                .is_some_and(|v| v.starts_with("0.2.6"))
        );
        assert_eq!(groupn.hub_version.as_deref(), Some("0.2.6"));
        assert!(
            groupn
                .units
                .iter()
                .any(|unit| unit.name == "groupn-server.service")
        );
        assert!(groupn.paths.iter().any(|entry| entry.path == "/etc/groupn"));
        let hub = owner(&report, REALITY_PORT).unwrap();
        assert_eq!(hub.process, "groupn-hub");
        let wireguard = report
            .vpn_stacks
            .iter()
            .find(|stack| stack.kind == VpnKind::WireGuard)
            .unwrap();
        assert!(wireguard.part_of_groupn);
        assert_eq!(wireguard.interfaces, ["wg0"]);
        let companion = owner(&report, SERVER_PORT).unwrap();
        assert_eq!(companion.process, "groupn-server");
        let wg = report.listeners_on(Transport::Udp, WG_PORT);
        assert_eq!(
            wg.first()
                .and_then(|listener| listener.owner.as_ref())
                .map(|o| &o.process[..]),
            Some("kernel WireGuard")
        );
        assert_eq!(report.provider.kind, None);
        assert_eq!(report.sudo.verdict, SudoVerdict::Unknown);
        assert_eq!(report.forwarding.ipv4, Some(false));
        assert_eq!(report.forwarding.apparmor.log_source, None);
        assert!(report.notes.iter().any(|note| note.contains("kernel log")));
    }
}

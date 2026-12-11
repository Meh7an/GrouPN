//! macOS: interfaces from `getifaddrs`, Wi-Fi ports from `networksetup`, default routes from
//! `netstat -rn` (their order is the service order), and the routing socket as the change signal.
//! Everything here only reads, so it runs unprivileged beside the live agent and Tailscale.

use std::{collections::HashSet, io, net::Ipv4Addr, process::Command};

use tokio::sync::mpsc::UnboundedSender;

use super::{Adapter, Kind, unix};

/// Names of interfaces Apple or a hypervisor makes for itself: Parallels' bridges and vmenets,
/// AWDL, low-latency WLAN, the Apple Neural Engine links and the hotspot.
const VIRTUAL_PREFIXES: [&str; 6] = ["bridge", "vmenet", "awdl", "llw", "anpi", "ap"];
const TUNNEL_PREFIXES: [&str; 4] = ["utun", "ipsec", "gif", "stf"];

/// Every interface as an adapter.
///
/// # Errors
/// Returns why the interfaces or the routes could not be read.
pub fn read() -> io::Result<Vec<Adapter>> {
    let wireless = wireless_ports();
    let defaults = default_routes()?;
    let mut adapters: Vec<Adapter> = unix::interfaces()?
        .into_iter()
        .map(|(name, interface)| {
            let default = defaults.iter().find(|route| route.netif == name);
            let kind = if interface.has(libc::IFF_LOOPBACK) {
                Kind::Loopback
            } else if wireless.contains(&name) {
                Kind::Wireless
            } else if interface.has(libc::IFF_POINTOPOINT) || starts(&name, &TUNNEL_PREFIXES) {
                Kind::Tunnel
            } else if starts(&name, &VIRTUAL_PREFIXES) {
                Kind::Virtual
            } else {
                Kind::Wired
            };
            Adapter {
                index: interface.index,
                id: interface.id(&name),
                kind,
                up: interface.up(),
                ipv4: interface.ipv4,
                gateway: default.and_then(|route| route.gateway),
                metric: default.map(|route| route.rank),
                name,
            }
        })
        .collect();
    adapters.sort_by_key(|adapter| adapter.index);
    Ok(adapters)
}

fn starts(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| name.starts_with(prefix))
}

/// The devices `networksetup` lists as Wi-Fi.
fn wireless_ports() -> HashSet<String> {
    let Ok(output) = Command::new("networksetup")
        .arg("-listallhardwareports")
        .output()
    else {
        return HashSet::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut ports = HashSet::new();
    let mut wifi = false;
    for line in text.lines() {
        if let Some(port) = line.strip_prefix("Hardware Port: ") {
            wifi = port == "Wi-Fi";
        } else if let Some(device) = line.strip_prefix("Device: ")
            && wifi
        {
            ports.insert(device.to_owned());
        }
    }
    ports
}

/// A scoped default (flag `I`) serves only sockets bound to its interface; it ranks after every
/// system default.
const SCOPED_RANK: u32 = 100;

#[derive(Debug)]
struct DefaultRoute {
    netif: String,
    /// `None` for a `link#` gateway, as a TUN's default has.
    gateway: Option<Ipv4Addr>,
    /// The system defaults in table order (the service order), then the scoped ones.
    rank: u32,
}

fn default_routes() -> io::Result<Vec<DefaultRoute>> {
    let output = Command::new("netstat")
        .args(["-rn", "-f", "inet"])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut system = 0;
    let mut scoped = SCOPED_RANK;
    Ok(text
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            (fields.first() == Some(&"default")).then_some(())?;
            let rank = if fields.get(2)?.contains('I') {
                &mut scoped
            } else {
                &mut system
            };
            *rank += 1;
            Some(DefaultRoute {
                netif: (*fields.get(3)?).to_owned(),
                gateway: fields.get(1)?.parse().ok(),
                rank: *rank - 1,
            })
        })
        .collect())
}

/// Sends on `changes` after every routing socket message: routes, addresses and links.
///
/// # Errors
/// Returns why the routing socket could not be opened.
pub fn watch(changes: UnboundedSender<()>) -> io::Result<()> {
    // SAFETY: plain socket creation with constant arguments.
    let socket = unsafe { libc::socket(libc::PF_ROUTE, libc::SOCK_RAW, libc::AF_UNSPEC) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    unix::wake_on(socket, changes);
    Ok(())
}

//! Linux: interfaces from `getifaddrs`, their kind from sysfs, default routes from
//! `/proc/net/route`, and rtnetlink's link, address and route groups as the change signal.

use std::{fs, io, mem, net::Ipv4Addr, path::Path};

use tokio::sync::mpsc::UnboundedSender;

use super::{Adapter, Kind, unix};

const ARPHRD_ETHER: &str = "1";
const ARPHRD_LOOPBACK: &str = "772";

/// Every interface as an adapter.
///
/// # Errors
/// Returns why the interfaces or the routes could not be read.
pub fn read() -> io::Result<Vec<Adapter>> {
    let defaults = default_routes()?;
    let mut adapters: Vec<Adapter> = unix::interfaces()?
        .into_iter()
        .map(|(name, interface)| {
            let default = defaults
                .iter()
                .filter(|route| route.interface == name)
                .min_by_key(|route| route.metric);
            Adapter {
                index: interface.index,
                id: interface.id(&name),
                kind: kind(&name),
                up: interface.up(),
                ipv4: interface.ipv4,
                gateway: default.map(|route| route.gateway),
                metric: default.map(|route| route.metric),
                name,
            }
        })
        .collect();
    adapters.sort_by_key(|adapter| adapter.index);
    Ok(adapters)
}

fn kind(name: &str) -> Kind {
    let class = Path::new("/sys/class/net").join(name);
    let link_type = fs::read_to_string(class.join("type")).unwrap_or_default();
    match link_type.trim() {
        ARPHRD_LOOPBACK => Kind::Loopback,
        ARPHRD_ETHER if class.join("wireless").exists() || class.join("phy80211").exists() => {
            Kind::Wireless
        }
        ARPHRD_ETHER if class.join("device").exists() => Kind::Wired,
        // A bridge, a veth or a macvlan: Ethernet framing with no device behind it.
        ARPHRD_ETHER => Kind::Virtual,
        // TUN, WireGuard and every other point-to-point link.
        _ => Kind::Tunnel,
    }
}

#[derive(Debug)]
struct DefaultRoute {
    interface: String,
    gateway: Ipv4Addr,
    metric: u32,
}

/// `/proc/net/route`'s default routes; its addresses are the kernel's bytes printed as a native
/// `u32`.
fn default_routes() -> io::Result<Vec<DefaultRoute>> {
    let table = fs::read_to_string("/proc/net/route")?;
    let hex = |text: &str| u32::from_str_radix(text, 16).ok();
    Ok(table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (interface, destination, gateway, metric, mask) = (
                fields.first()?,
                fields.get(1)?,
                fields.get(2)?,
                fields.get(6)?,
                fields.get(7)?,
            );
            (hex(destination)? == 0 && hex(mask)? == 0).then(|| DefaultRoute {
                interface: (*interface).to_owned(),
                gateway: Ipv4Addr::from(hex(gateway).unwrap_or(0).to_ne_bytes()),
                metric: metric.parse().unwrap_or(0),
            })
        })
        .collect())
}

/// Sends on `changes` after every link, IPv4 address or IPv4 route message from the kernel.
///
/// # Errors
/// Returns why the netlink socket could not be opened.
pub fn watch(changes: UnboundedSender<()>) -> io::Result<()> {
    // SAFETY: plain socket creation with constant arguments.
    let socket = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        )
    };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: an all-zero `sockaddr_nl` is valid; the fields that matter are set below.
    let mut address: libc::sockaddr_nl = unsafe { mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    address.nl_groups =
        (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV4_ROUTE) as u32;
    let length = mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t;
    // SAFETY: `address` is a valid `sockaddr_nl` of `length` bytes.
    let bound = unsafe { libc::bind(socket, (&raw const address).cast(), length) };
    if bound != 0 {
        let error = io::Error::last_os_error();
        // SAFETY: the socket is ours and closed once.
        unsafe { libc::close(socket) };
        return Err(error);
    }
    unix::wake_on(socket, changes);
    Ok(())
}

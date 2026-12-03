//! Linux: a TUN through tun-rs, routes through netlink (route_manager) in the main table, direct
//! sockets bound with `SO_BINDTOIFINDEX`, split DNS through systemd-resolved on the TUN's link.
//! Everything added is removed on drop, and what a crash left is swept at the next start.

use std::{
    fmt, fs, io,
    net::{IpAddr, Ipv4Addr},
    num::NonZeroU32,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
    str::FromStr,
    sync::Arc,
    time::{Duration, Instant},
};

use route_manager::RouteManager;
use socket2::Socket;
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};

use crate::{
    logging::log,
    stack::{PacketIo, Wake},
};

/// Fixed, so the undo line and a sweep know the link; the kernel allows 15 bytes.
const LINK_NAME: &str = "groupn-routing";
/// On a tmpfs, so a reboot clears it together with the routes it lists.
const STATE_DIR: &str = "/run/groupn-routing-spike";
/// `RT_TABLE_MAIN`.
const MAIN_TABLE: u8 = 254;

/// The TUN with its address and the connected route of its /30. It is not persistent: the
/// kernel removes it, its routes and its DNS settings when the process ends.
pub struct Tun {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    name: String,
}

impl fmt::Debug for Tun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tun")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Tun {
    /// `_wintun` is Windows' driver DLL; Linux has its TUN built in.
    ///
    /// # Errors
    ///
    /// Fails without root, or when Linux refuses the name, address or MTU.
    pub fn open(
        os_address: Ipv4Addr,
        _stack_address: Ipv4Addr,
        prefix_len: u8,
        mtu: u16,
        _wintun: Option<&Path>,
    ) -> io::Result<Self> {
        let device = DeviceBuilder::new()
            .name(LINK_NAME)
            .ipv4(os_address, prefix_len, None)
            .mtu(mtu)
            .enable(true)
            .build_sync()?;
        device.set_nonblocking(true)?;
        let name = device.name()?;
        Ok(Self {
            device,
            event: Arc::new(InterruptEvent::new()?),
            name,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(EventWaker(Arc::clone(&self.event)))
    }

    pub fn io(&self) -> TunIo<'_> {
        TunIo {
            device: &self.device,
            event: &self.event,
        }
    }
}

// No Debug: tun-rs's device and event types do not implement it.
pub struct TunIo<'a> {
    device: &'a SyncDevice,
    event: &'a InterruptEvent,
}

impl PacketIo for TunIo<'_> {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match self.device.recv(buf) {
            Ok(len) => Ok(Some(len)),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        match self.device.send(packet) {
            Ok(_) => Ok(()),
            // A full queue drops the packet, as a link would.
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        match self.device.wait_readable_intr_timeout(self.event, timeout) {
            Ok(()) => Ok(()),
            // The event stays set until reset. Resetting before the stack checks its channels
            // keeps any wake that lands after this point.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => self.event.reset(),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(error) => Err(error),
        }
    }
}

// No Debug: tun-rs's event type does not implement it.
struct EventWaker(Arc<InterruptEvent>);

impl Wake for EventWaker {
    fn wake(&self) {
        if let Err(error) = self.0.trigger() {
            log!("waking the stack thread: {error}");
        }
    }
}

/// The physical path: the default route's gateway and interface.
#[derive(Debug, Clone)]
pub struct DefaultRoute {
    pub gateway: Ipv4Addr,
    pub interface: String,
    pub index: u32,
}

/// The IPv4 default route the main table prefers: the lowest metric, not through the TUN.
///
/// # Errors
///
/// When the route table cannot be read or holds no IPv4 default route via a gateway.
pub fn default_route() -> io::Result<DefaultRoute> {
    preferred_default(&RouteManager::new()?.list()?)
        .ok_or_else(|| io::Error::other("no IPv4 default route via a gateway"))
}

fn preferred_default(routes: &[route_manager::Route]) -> Option<DefaultRoute> {
    routes
        .iter()
        .filter(|route| route.table() == MAIN_TABLE && route.prefix() == 0)
        .filter_map(|route| {
            let IpAddr::V4(gateway) = route.gateway()? else {
                return None;
            };
            let interface = route.if_name()?.clone();
            let index = route.if_index()?;
            (interface != LINK_NAME).then_some((
                route.metric().unwrap_or(0),
                DefaultRoute {
                    gateway,
                    interface,
                    index,
                },
            ))
        })
        .min_by_key(|(metric, _)| *metric)
        .map(|(_, route)| route)
}

/// Binds `socket` to one interface (`SO_BINDTOIFINDEX`): the route lookup then skips routes
/// through any other interface, so the physical default wins over a captured range.
///
/// # Errors
///
/// When the kernel refuses the option.
pub fn bind_to_interface(socket: &Socket, index: Option<NonZeroU32>) -> io::Result<()> {
    socket.bind_device_by_index_v4(index)
}

/// One route in the main table, which a reboot clears.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    network: Ipv4Addr,
    prefix_len: u8,
    interface: String,
    /// `None` for an on-link route through the TUN.
    gateway: Option<Ipv4Addr>,
}

impl Route {
    /// Always with the interface's index: a deletion without one matches any route to the prefix.
    fn entry(&self) -> io::Result<route_manager::Route> {
        let entry = route_manager::Route::new(IpAddr::V4(self.network), self.prefix_len)
            .with_table(MAIN_TABLE)
            .with_if_index(interface_index(&self.interface)?);
        Ok(match self.gateway {
            Some(gateway) => entry.with_gateway(IpAddr::V4(gateway)),
            None => entry,
        })
    }

    fn create(&self) -> io::Result<()> {
        RouteManager::new()?.add(&self.entry()?)
    }

    fn delete(&self) -> io::Result<()> {
        RouteManager::new()?.delete(&self.entry()?)
    }

    fn state_line(&self) -> String {
        let gateway = self.gateway.unwrap_or(Ipv4Addr::UNSPECIFIED);
        format!(
            "{}/{} {} {gateway}",
            self.network, self.prefix_len, self.interface
        )
    }

    fn parse_state_line(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let (network, prefix_len) = fields.next()?.split_once('/')?;
        let interface = fields.next()?.to_owned();
        let gateway: Ipv4Addr = fields.next()?.parse().ok()?;
        Some(Self {
            network: network.parse().ok()?,
            prefix_len: prefix_len.parse().ok()?,
            interface,
            gateway: (!gateway.is_unspecified()).then_some(gateway),
        })
    }
}

/// As `ip route` takes it.
impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix_len)?;
        if let Some(gateway) = self.gateway {
            write!(f, " via {gateway}")?;
        }
        write!(f, " dev {}", self.interface)
    }
}

fn interface_index(name: &str) -> io::Result<u32> {
    let path = Path::new("/sys/class/net").join(name).join("ifindex");
    let text = fs::read_to_string(path)
        .map_err(|error| io::Error::new(error.kind(), format!("interface {name}: {error}")))?;
    text.trim().parse().map_err(io::Error::other)
}

/// Routes this spike added, deleted again on drop. Each change is also written to the state
/// file, so the next start can sweep what a crash left.
#[derive(Debug, Default)]
pub struct Routes {
    added: Vec<Route>,
}

impl Routes {
    /// # Errors
    ///
    /// When the link is unknown or Linux refuses the route.
    pub fn via_tun(&mut self, network: Ipv4Addr, prefix_len: u8, tun: &str) -> io::Result<()> {
        self.add(Route {
            network,
            prefix_len,
            interface: tun.to_owned(),
            gateway: None,
        })
    }

    /// # Errors
    ///
    /// When `gateway` is no longer the preferred default route's, or Linux refuses the route.
    pub fn via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
    ) -> io::Result<()> {
        let physical = default_route()?;
        if physical.gateway != gateway {
            return Err(io::Error::other(format!(
                "the default route moved from {gateway} to {}",
                physical.gateway
            )));
        }
        self.add(Route {
            network,
            prefix_len,
            interface: physical.interface,
            gateway: Some(gateway),
        })
    }

    /// Adds nothing: a socket bound to the physical interface keeps finding its default route,
    /// which the captured ranges only outrank.
    ///
    /// # Errors
    ///
    /// Never; the signature matches the macOS one.
    pub fn scoped_via_gateway(
        &mut self,
        network: Ipv4Addr,
        prefix_len: u8,
        gateway: Ipv4Addr,
        interface: &str,
    ) -> io::Result<()> {
        log!("no scoped route needed: {network}/{prefix_len} via {gateway} ({interface}) stays");
        Ok(())
    }

    fn add(&mut self, route: Route) -> io::Result<()> {
        route.create()?;
        log!("route add {route}");
        self.added.push(route);
        self.save();
        Ok(())
    }

    fn save(&self) {
        let lines: String = self
            .added
            .iter()
            .map(|route| route.state_line() + "\n")
            .collect();
        let written = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(STATE_DIR)
            .and_then(|()| fs::write(state_path(), lines));
        if let Err(error) = written {
            log!("state file {}: {error}", state_path().display());
        }
    }

    /// One shell line that removes every route added so far.
    pub fn undo_line(&self) -> String {
        undo_line(&self.added)
    }
}

fn undo_line(routes: &[Route]) -> String {
    routes
        .iter()
        .map(|route| format!("ip route del {route}"))
        .collect::<Vec<_>>()
        .join("; ")
}

impl Drop for Routes {
    fn drop(&mut self) {
        for route in self.added.drain(..).rev() {
            match route.delete() {
                Ok(()) => log!("route delete {route}"),
                // A route through the TUN goes with the TUN, so it may be gone already.
                Err(error) => log!("route delete {route}: {error}"),
            }
        }
        remove_state();
    }
}

/// How the *always* domains' queries are pointed at the agent.
#[derive(Debug, Clone, Copy, Default)]
pub enum ResolverKind {
    #[default]
    Resolvectl,
    Off,
}

impl FromStr for ResolverKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "resolvectl" => Ok(Self::Resolvectl),
            "off" => Ok(Self::Off),
            _ => Err(format!("unknown resolver {value:?}")),
        }
    }
}

/// systemd-resolved's settings on the TUN's link; reverted on drop, and gone with the link.
#[derive(Debug)]
pub struct ScopedDns;

impl ScopedDns {
    /// # Errors
    ///
    /// `resolvectl`'s output when it refuses; settings made part way are reverted.
    pub fn set(
        kind: ResolverKind,
        domains: &[String],
        nameserver: Ipv4Addr,
    ) -> io::Result<Option<Self>> {
        match kind {
            ResolverKind::Resolvectl => {}
            ResolverKind::Off => return Ok(None),
        }
        let started = Instant::now();
        // Dropped on an early return, which reverts what was set so far.
        let dns = Self;
        // FakeIP answers are unsigned and plaintext, and the link has no peers to ask.
        for setting in ["dnssec", "dnsovertls", "llmnr", "mdns", "default-route"] {
            resolvectl(&[setting, LINK_NAME, "no"])?;
        }
        let routing: Vec<String> = domains.iter().map(|name| format!("~{name}")).collect();
        let mut args = vec!["domain", LINK_NAME];
        args.extend(routing.iter().map(String::as_str));
        resolvectl(&args)?;
        // The server comes last, so the link never answers for more than its domains.
        resolvectl(&["dns", LINK_NAME, &nameserver.to_string()])?;
        log!(
            "resolved link {LINK_NAME}: {} -> {nameserver} (set in {:?})",
            routing.join(" "),
            started.elapsed()
        );
        Ok(Some(dns))
    }

    /// One shell line that removes the link's settings.
    pub fn undo_line(&self) -> String {
        format!("resolvectl revert {LINK_NAME}")
    }
}

impl Drop for ScopedDns {
    fn drop(&mut self) {
        match resolvectl(&["revert", LINK_NAME]) {
            Ok(()) => log!("resolved link {LINK_NAME} reverted"),
            Err(error) => log!("resolved link {LINK_NAME}: {error}"),
        }
    }
}

fn resolvectl(args: &[&str]) -> io::Result<()> {
    let output = Command::new("resolvectl").args(args).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "resolvectl {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// Removes what a crashed run left: the gateway routes in the state file. The TUN, the routes
/// through it and its DNS settings went with that process.
///
/// # Errors
///
/// When another run still holds the TUN, or the state file cannot be read.
pub fn sweep_leftovers() -> io::Result<()> {
    if interface_index(LINK_NAME).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{LINK_NAME} exists: another run is still up"),
        ));
    }
    let text = match fs::read_to_string(state_path()) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for route in text.lines().filter_map(Route::parse_state_line) {
        match route.delete() {
            Ok(()) => log!("sweep: route delete {route}"),
            Err(error) => log!("sweep: route delete {route}: {error}"),
        }
    }
    remove_state();
    Ok(())
}

fn state_path() -> PathBuf {
    Path::new(STATE_DIR).join("routes")
}

fn remove_state() {
    match fs::remove_file(state_path()).and_then(|()| fs::remove_dir(STATE_DIR)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => log!("state in {STATE_DIR}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 153, 2, 1);

    fn never_route() -> Route {
        Route {
            network: Ipv4Addr::new(1, 0, 0, 2),
            prefix_len: 32,
            interface: "eno1".to_owned(),
            gateway: Some(GATEWAY),
        }
    }

    fn tun_route() -> Route {
        Route {
            network: Ipv4Addr::new(198, 18, 0, 0),
            prefix_len: 16,
            interface: LINK_NAME.to_owned(),
            gateway: None,
        }
    }

    fn default_via(interface: &str, index: u32, metric: Option<u32>) -> route_manager::Route {
        let route = route_manager::Route::new(Ipv4Addr::UNSPECIFIED.into(), 0)
            .with_table(MAIN_TABLE)
            .with_gateway(GATEWAY.into())
            .with_if_name(interface.to_owned())
            .with_if_index(index);
        match metric {
            Some(metric) => route.with_metric(metric),
            None => route,
        }
    }

    #[test]
    fn test_resolver_kind_options_parse() {
        assert!(matches!("resolvectl".parse(), Ok(ResolverKind::Resolvectl)));
        assert!(matches!("off".parse(), Ok(ResolverKind::Off)));
        assert!("nrpt".parse::<ResolverKind>().is_err());
    }

    #[test]
    fn test_route_state_line_round_trips() {
        for route in [never_route(), tun_route()] {
            assert_eq!(Route::parse_state_line(&route.state_line()), Some(route));
        }
        assert_eq!(Route::parse_state_line("1.0.0.2/32 eno1"), None);
    }

    #[test]
    fn test_undo_line_names_gateway_and_link() {
        assert_eq!(
            undo_line(&[tun_route(), never_route()]),
            "ip route del 198.18.0.0/16 dev groupn-routing; \
             ip route del 1.0.0.2/32 via 10.153.2.1 dev eno1"
        );
    }

    #[test]
    fn test_preferred_default_takes_lowest_metric_outside_the_tun() {
        let routes = [
            default_via("wlan0", 4, Some(600)),
            default_via("eno1", 2, None),
            default_via("eno1", 2, Some(100)),
            default_via(LINK_NAME, 9, None),
        ];
        let best = preferred_default(&routes[..]).expect("a default route");
        assert_eq!(
            (best.interface.as_str(), best.index, best.gateway),
            ("eno1", 2, GATEWAY)
        );
        assert!(preferred_default(&routes[3..]).is_none());
    }

    #[test]
    fn test_preferred_default_ignores_other_tables() {
        let policy = default_via("tailscale0", 3, None).with_table(52);
        assert!(preferred_default(&[policy]).is_none());
    }

    #[test]
    fn test_entry_of_unknown_interface_is_refused() {
        let route = Route {
            interface: "groupn-no-link".to_owned(),
            ..tun_route()
        };
        assert!(route.entry().is_err());
    }
}

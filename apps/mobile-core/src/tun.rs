//! The phone's one TUN, which the router and every hub's WireGuard share. One reader thread sends
//! each overlay's packets to its hub's GotaTun and the rest to the router's stack, so WireGuard
//! keeps working in modes where the router needs no TUN. Android fixes an interface's addresses and
//! routes at `establish()`, so a change of either asks the app for a new interface and swaps its
//! descriptor in under the reader and the writers. On iOS the interface stays and takes new
//! settings; the app gives a descriptor for each request there too.
//!
//! The kernel gives a packet into the interface its first address as the source. With one hub
//! that is the hub's overlay address, as the hub needs. From two hubs up it is the router's fixed
//! address instead, which stays first until the interface closes, so a hub that comes or goes
//! never takes the address another hub's connections use; [`Flows`] gives each packet its hub's.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use agent::parts::Signal;
use gotatun::{
    packet::{Ip, Packet, PacketBufPool},
    tun::{IpRecv, IpSend, MtuWatcher},
};
use router::{Device, Network, PacketIo, TunConfig, Wake};
use shared::{
    lan_packet,
    peer_names::PEER_ZONE,
    tunnel::{LAN_DIRECT_MTU, Slot},
};
use tokio::sync::mpsc;
use tracing::warn;

use crate::{
    Host, TunRequest,
    flows::{Flows, Verdict},
};

/// GotaTun reads into 4096-byte buffers, WireGuard's header and tag included, so a larger
/// datagram is cut and dropped: the phone's interface stays at 4064 whatever the profile says.
pub const WIREGUARD_MTU: u16 = 4064;
/// Packets waiting for the router's stack; more are dropped, as a congested link would.
const ROUTER_QUEUE: usize = 1024;
/// Packets one wake of the reader takes before it looks at its wake pipe again.
const READ_BATCH: usize = 64;
const READ_BUFFER: usize = 65_535;
/// Whose address is the interface's first from two hubs up.
const ANCHOR: TunConfig = router::TUN;
/// What takes the allowed applications' traffic into the router.
const DEFAULT_ROUTE: Network = Network {
    address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    prefix_len: 0,
};

/// The interface's IPv6 address on iOS, from the range for private networks. Nobody is reached by
/// it: the router refuses what comes from it.
const IPV6_ADDRESS: &str = "fd67:726f:7570:6e::1/64";

/// What one hub's WireGuard wants of the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayWants {
    /// This device's address on the hub's overlay, the only source its WireGuard accepts.
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    /// The networks routed into the interface for WireGuard.
    pub routes: Vec<Network>,
    /// The networks whose packets go to WireGuard rather than the router.
    pub split: Vec<Network>,
}

/// What Android's resolver asks the router's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RouterDns {
    /// Nothing.
    #[default]
    Unused,
    /// Every name: a VPN cannot take only some.
    Asked,
    /// Every name, and bare ones in the zone of the peers' names too (v0.3 M5.1).
    Searched,
}

/// What the router wants of the interface. Its address is set only with its routes or its DNS.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RouterWants {
    tun: TunConfig,
    routes: Vec<Network>,
    excluded: Vec<Network>,
    dns: RouterDns,
}

impl RouterWants {
    /// Whether the interface is to have the router's address: it has routes into the router, or
    /// the peers' names are the router's to answer. Rules for names come with routes.
    fn is_wanted(&self) -> bool {
        !self.routes.is_empty() || self.dns == RouterDns::Searched
    }
}

/// The applications the VpnService takes, by package name: VpnService takes one list, so at
/// most one of them is used, `allowed` first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppLists {
    /// Only these applications use the VPN, every route of it: the *always* list's.
    pub allowed: Vec<String>,
    /// Every application but these uses the VPN: the *never* list's.
    pub disallowed: Vec<String>,
}

#[derive(Debug, Default)]
struct Wants {
    /// The connected hubs', by link slot.
    overlays: BTreeMap<Slot, OverlayWants>,
    router: Option<RouterWants>,
    apps: AppLists,
    /// The names the router answers beside the peers', or `None` when it answers every name.
    names: Option<Vec<String>>,
    /// Whether the open interface has the router's address first.
    anchored: bool,
}

impl Wants {
    /// The interface every side wants together, with the router's address first when `anchored`;
    /// `None` when none wants one. While the router runs, the allowed applications' traffic all
    /// enters it, so the router decides it by their rule whatever the routes.
    fn request(&self, anchored: bool) -> Option<TunRequest> {
        let always_apps = !self.apps.allowed.is_empty();
        let router = self
            .router
            .as_ref()
            .filter(|wants| always_apps || wants.is_wanted());
        if self.overlays.is_empty() && router.is_none() {
            return None;
        }
        let mut request = TunRequest {
            addresses: Vec::new(),
            routes: Vec::new(),
            excluded_routes: Vec::new(),
            dns_servers: Vec::new(),
            search_domains: Vec::new(),
            match_domains: Vec::new(),
            mtu: WIREGUARD_MTU,
            allowed_apps: self.apps.allowed.clone(),
            disallowed_apps: if always_apps {
                Vec::new()
            } else {
                self.apps.disallowed.clone()
            },
        };
        if anchored {
            add_address(&mut request.addresses, ANCHOR.address, ANCHOR.prefix_len);
        }
        for overlay in self.overlays.values() {
            add_address(&mut request.addresses, overlay.address, overlay.prefix_len);
            add_networks(&mut request.routes, &overlay.routes);
        }
        if let Some(router) = router {
            let tun = &router.tun;
            add_address(&mut request.addresses, tun.address, tun.prefix_len);
            add_networks(&mut request.routes, &router.routes);
            if always_apps {
                add_networks(&mut request.routes, &[DEFAULT_ROUTE]);
            }
            add_networks(&mut request.excluded_routes, &router.excluded);
            if router.dns != RouterDns::Unused {
                request.dns_servers.push(router.tun.resolver.to_string());
            }
            if router.dns == RouterDns::Searched {
                request.search_domains.push(PEER_ZONE.to_owned());
            }
            request.mtu = request.mtu.min(router.tun.mtu);
        }
        Some(request)
    }
}

/// Makes `request` say what iOS has to be told and Android does by itself.
///
/// iOS routes no network of the interface's own addresses, so the resolver needs a route. It takes
/// IPv6 routes only beside an IPv6 address (`NEIPv6Settings`), and without them IPv6 would leave
/// past the router, which is to refuse it. In return iOS can ask the resolver for some `names`
/// only and leave the others to the network's own.
fn suit_ios(request: &mut TunRequest, names: Option<&[String]>) {
    for server in &request.dns_servers {
        request.routes.push(format!("{server}/32"));
    }
    if request.routes.iter().any(|route| route.contains(':')) {
        request.addresses.push(IPV6_ADDRESS.to_owned());
    }
    if let Some(names) = names {
        request.match_domains = [names, &request.search_domains].concat();
    }
}

fn add_address(texts: &mut Vec<String>, address: Ipv4Addr, prefix_len: u8) {
    let text = format!("{address}/{prefix_len}");
    if !texts.contains(&text) {
        texts.push(text);
    }
}

fn add_networks(texts: &mut Vec<String>, networks: &[Network]) {
    for network in networks {
        let text = network.to_string();
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
}

/// The shared TUN. The app's interface is opened when either side wants it and closed when
/// neither does.
pub struct Tun {
    host: Arc<dyn Host>,
    wants: Mutex<Wants>,
    shared: Arc<Shared>,
    reader: Option<JoinHandle<()>>,
}

/// What the reader thread and the writers see.
struct Shared {
    current: RwLock<Option<Arc<OwnedFd>>>,
    /// The request the current descriptor was established with.
    established: Mutex<Option<TunRequest>>,
    /// Where each connected hub's packets go.
    splits: RwLock<BTreeMap<Slot, Split>>,
    /// The LAN peers whose packets go past their hub. They outlive a hub's WireGuard that is
    /// made anew.
    directs: RwLock<BTreeMap<Slot, DirectSplit>>,
    /// Whether the interface's first address is no hub's, so the hubs' packets are swapped.
    swaps: AtomicBool,
    flows: Mutex<Flows>,
    router: RwLock<Option<Arc<Inbox>>>,
    signals: OnceLock<mpsc::Sender<Signal>>,
    wake: WakePipe,
    stop: AtomicBool,
}

/// Where one hub's packets go.
#[derive(Debug)]
struct Split {
    /// This device's address on the hub's overlay.
    address: Ipv4Addr,
    networks: Vec<(u32, u32)>,
    wireguard: mpsc::Sender<Vec<u8>>,
}

impl Split {
    fn holds(&self, destination: u32) -> bool {
        self.networks
            .iter()
            .any(|&(network, mask)| destination & mask == network)
    }
}

/// Which of a hub's overlay addresses go to its LAN direct link, whose WireGuard takes them.
#[derive(Debug)]
struct DirectSplit {
    addresses: BTreeSet<Ipv4Addr>,
    wireguard: mpsc::Sender<Vec<u8>>,
}

fn destination(packet: &[u8]) -> Option<u32> {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return None;
    }
    Some(u32::from_be_bytes([
        packet[16], packet[17], packet[18], packet[19],
    ]))
}

fn masked(networks: &[Network]) -> Vec<(u32, u32)> {
    networks
        .iter()
        .filter_map(|network| match network.address {
            IpAddr::V4(address) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(network.prefix_len))
                    .unwrap_or(0);
                Some((u32::from(address) & mask, mask))
            }
            IpAddr::V6(_) => None,
        })
        .collect()
}

impl Tun {
    /// Starts the reader, which waits until an interface is open.
    ///
    /// # Errors
    /// Returns why the wake pipe or the thread could not be made.
    pub fn new(host: Arc<dyn Host>) -> io::Result<Arc<Self>> {
        let shared = Arc::new(Shared {
            current: RwLock::default(),
            established: Mutex::default(),
            splits: RwLock::default(),
            directs: RwLock::default(),
            swaps: AtomicBool::new(false),
            flows: Mutex::default(),
            router: RwLock::default(),
            signals: OnceLock::new(),
            wake: WakePipe::new()?,
            stop: AtomicBool::new(false),
        });
        let reading = Arc::clone(&shared);
        let reader = thread::Builder::new()
            .name("groupn-tun".to_owned())
            .spawn(move || read_loop(&reading))?;
        Ok(Arc::new(Self {
            host,
            wants: Mutex::default(),
            shared,
            reader: Some(reader),
        }))
    }

    /// Reports a lost interface to the agent as [`Signal::TunLost`].
    pub fn report_loss_to(&self, signals: mpsc::Sender<Signal>) {
        let _ = self.shared.signals.set(signals);
    }

    /// Sets what the WireGuard of the hub in `slot` wants and where its packets go, or clears
    /// both, then makes the interface match.
    ///
    /// # Errors
    /// Returns why Android refused the interface.
    pub fn set_overlay(
        &self,
        slot: Slot,
        overlay: Option<(OverlayWants, mpsc::Sender<Vec<u8>>)>,
    ) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        let mut splits = self
            .shared
            .splits
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match overlay {
            Some((overlay, wireguard)) => {
                let split = Split {
                    address: overlay.address,
                    networks: masked(&overlay.split),
                    wireguard,
                };
                splits.insert(slot, split);
                wants.overlays.insert(slot, overlay);
            }
            None => {
                splits.remove(&slot);
                wants.overlays.remove(&slot);
            }
        }
        drop(splits);
        self.apply(&mut wants)
    }

    /// Sends the packets for `addresses`, on the overlay of the hub in `slot`, to `wireguard`,
    /// its LAN direct link's, or to the hub's again without any. The interface stays as it is.
    pub fn set_direct(
        &self,
        slot: Slot,
        addresses: BTreeSet<Ipv4Addr>,
        wireguard: &mpsc::Sender<Vec<u8>>,
    ) {
        let mut directs = self
            .shared
            .directs
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if addresses.is_empty() {
            directs.remove(&slot);
        } else {
            let wireguard = wireguard.clone();
            directs.insert(
                slot,
                DirectSplit {
                    addresses,
                    wireguard,
                },
            );
        }
    }

    /// The device's address on the overlay of the hub in `slot`, while its WireGuard is up.
    pub fn overlay_address(&self, slot: Slot) -> Option<Ipv4Addr> {
        lock(&self.wants)
            .overlays
            .get(&slot)
            .map(|overlay| overlay.address)
    }

    /// Whether an interface is open.
    pub fn is_open(&self) -> bool {
        self.shared.is_open()
    }

    /// The open interface's name, which on Android changes each time it is replaced.
    #[cfg(not(target_vendor = "apple"))]
    pub fn interface_name(&self) -> Option<String> {
        self.shared
            .current()
            .and_then(|fd| interface_name(fd.as_raw_fd()))
    }

    /// The open interface's name. The core's descriptor is not the interface itself on iOS, so the
    /// interface is found by its first address.
    #[cfg(target_vendor = "apple")]
    pub fn interface_name(&self) -> Option<String> {
        let established = lock(&self.shared.established);
        let (address, _) = established.as_ref()?.addresses.first()?.split_once('/')?;
        agent::iface::holding(address.parse().ok()?).map(|interface| interface.name)
    }

    /// Gives the router its device. The interface changes only when the router's routes come.
    pub fn attach_router(self: &Arc<Self>, tun: TunConfig) -> RouterDevice {
        let inbox = Arc::new(Inbox::default());
        *self
            .shared
            .router
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&inbox));
        lock(&self.wants).router = Some(RouterWants {
            tun,
            routes: Vec::new(),
            excluded: Vec::new(),
            dns: RouterDns::Unused,
        });
        RouterDevice {
            tun: Arc::clone(self),
            inbox,
        }
    }

    /// Notes the names the router answers beside the peers', `None` for every name, for the next
    /// interface.
    pub fn set_names(&self, names: Option<Vec<String>>) {
        lock(&self.wants).names = names;
    }

    /// Sets the router's routes, excluded routes and DNS, then makes the interface match. A
    /// router with no device attached sets nothing.
    ///
    /// # Errors
    /// Returns why Android refused the interface.
    pub fn set_router_network(
        &self,
        routes: Vec<Network>,
        excluded: Vec<Network>,
        dns: RouterDns,
    ) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        if let Some(router) = &mut wants.router {
            router.routes = routes;
            router.excluded = excluded;
            router.dns = dns;
        }
        self.apply(&mut wants)
    }

    /// Sets the applications the interface takes, then makes the interface match.
    ///
    /// # Errors
    /// Returns why Android refused the interface.
    pub fn set_apps(&self, apps: AppLists) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        wants.apps = apps;
        self.apply(&mut wants)
    }

    /// The writer into whichever interface is open for the WireGuard of the hub that gave this
    /// device `address`.
    pub fn writer(&self, address: Ipv4Addr) -> TunWriter {
        TunWriter {
            shared: Arc::clone(&self.shared),
            address,
        }
    }

    fn detach_router(&self, inbox: &Arc<Inbox>) {
        let mut router = self
            .shared
            .router
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if !router.as_ref().is_some_and(|held| Arc::ptr_eq(held, inbox)) {
            return;
        }
        *router = None;
        drop(router);
        let mut wants = lock(&self.wants);
        wants.router = None;
        if let Err(error) = self.apply(&mut wants) {
            warn!(%error, "the interface without the router's routes was refused");
        }
    }

    /// Opens, replaces or closes the app's interface so that it is what `wants` asks for.
    fn apply(&self, wants: &mut Wants) -> io::Result<()> {
        let mut established = lock(&self.shared.established);
        let is_open = self.shared.is_open();
        let anchored = wants.overlays.len() > 1 || (wants.anchored && is_open);
        let mut request = wants.request(anchored);
        if cfg!(target_os = "ios")
            && let Some(request) = &mut request
        {
            suit_ios(request, wants.names.as_deref());
        }
        if *established == request && (request.is_none() || is_open) {
            return Ok(());
        }
        let fd = match &request {
            None => None,
            Some(request) => Some(Arc::new(self.establish(request.clone())?)),
        };
        wants.anchored = anchored && fd.is_some();
        self.shared.swap_flows(wants.anchored);
        self.shared.install(fd);
        let closed = established.is_some() && request.is_none();
        *established = request;
        if closed {
            self.host.close_tun();
        }
        Ok(())
    }

    fn establish(&self, request: TunRequest) -> io::Result<OwnedFd> {
        let fd = self.host.open_tun(request);
        if fd < 0 {
            return Err(io::Error::other(
                "VpnService refused to establish the interface",
            ));
        }
        // SAFETY: the app detached the descriptor from its ParcelFileDescriptor, so this is its
        // only owner from here on.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        set_nonblocking(fd.as_raw_fd())?;
        Ok(fd)
    }
}

impl Drop for Tun {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.wake.wake();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Shared {
    fn current(&self) -> Option<Arc<OwnedFd>> {
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn is_open(&self) -> bool {
        self.current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Puts `fd` under the reader and the writers. The descriptor before closes once the last
    /// writer still holding it lets go.
    fn install(&self, fd: Option<Arc<OwnedFd>>) {
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = fd;
        self.wake.wake();
    }

    fn write(&self, packet: &[u8]) -> io::Result<()> {
        match self.current() {
            Some(fd) => write_packet(fd.as_raw_fd(), packet),
            None => Ok(()),
        }
    }

    /// Starts swapping the hubs' packets, or stops and forgets their flows.
    fn swap_flows(&self, swaps: bool) {
        self.swaps.store(swaps, Ordering::Release);
        if !swaps {
            lock(&self.flows).clear();
        }
    }

    /// Passes `packet` through `swap` while the hubs' packets are swapped.
    fn swapped(
        &self,
        packet: &mut [u8],
        address: Ipv4Addr,
        swap: impl FnOnce(&mut Flows, &mut [u8], Ipv4Addr, Instant) -> Verdict,
    ) -> Verdict {
        if !self.swaps.load(Ordering::Acquire) {
            return Verdict::Pass;
        }
        swap(&mut lock(&self.flows), packet, address, Instant::now())
    }

    /// The WireGuard of the LAN direct link that takes the packets for `destination`, on the
    /// overlay of the hub in `slot`.
    fn direct(&self, slot: Slot, destination: u32) -> Option<mpsc::Sender<Vec<u8>>> {
        self.directs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&slot)
            .filter(|direct| direct.addresses.contains(&Ipv4Addr::from(destination)))
            .map(|direct| direct.wireguard.clone())
    }

    fn dispatch(&self, packet: &[u8]) {
        let splits = self.splits.read().unwrap_or_else(PoisonError::into_inner);
        let hub = destination(packet).and_then(|destination| {
            splits
                .iter()
                .find(|(_, split)| split.holds(destination))
                .map(|(slot, split)| (split, self.direct(*slot, destination)))
        });
        if let Some((hub, direct)) = hub {
            // The interface's MTU is the hub path's, so what is too long for the LAN is answered
            // as a router on the way would, and the sender makes it smaller.
            if direct.is_some() && packet.len() > usize::from(LAN_DIRECT_MTU) {
                if let Some(answer) = lan_packet::too_big(packet, LAN_DIRECT_MTU) {
                    let _ = self.write(&answer);
                }
                return;
            }
            let mut packet = packet.to_vec();
            if self.swapped(&mut packet, hub.address, Flows::outgoing) == Verdict::Pass {
                let _ = direct.as_ref().unwrap_or(&hub.wireguard).try_send(packet);
            }
            return;
        }
        drop(splits);
        let router = self.router.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(inbox) = router.as_ref() {
            inbox.push(packet.to_vec());
        }
    }

    /// The interface `fd` ended without the core closing it: Android revoked the VPN.
    fn lost(&self, fd: &Arc<OwnedFd>) {
        let mut current = self.current.write().unwrap_or_else(PoisonError::into_inner);
        if !current.as_ref().is_some_and(|held| Arc::ptr_eq(held, fd)) {
            return;
        }
        *current = None;
        drop(current);
        *lock(&self.established) = None;
        if let Some(inbox) = self
            .router
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            inbox.close();
        }
        warn!("the VpnService interface was lost");
        if let Some(signals) = self.signals.get() {
            let _ = signals.try_send(Signal::TunLost);
        }
    }
}

fn read_loop(shared: &Shared) {
    let mut buf = vec![0; READ_BUFFER];
    while !shared.stop.load(Ordering::Acquire) {
        let fd = shared.current();
        match wait_readable(fd.as_deref(), &shared.wake) {
            Ok(Readable::Packets) => {
                if let Some(fd) = &fd {
                    read_batch(shared, fd, &mut buf);
                }
            }
            Ok(Readable::Woken) => shared.wake.drain(),
            Ok(Readable::Ended) => {
                if let Some(fd) = &fd {
                    shared.lost(fd);
                }
            }
            Err(error) => {
                warn!(%error, "waiting on the interface failed");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn read_batch(shared: &Shared, fd: &Arc<OwnedFd>, buf: &mut [u8]) {
    for _ in 0..READ_BATCH {
        match read_packet(fd.as_raw_fd(), buf) {
            Ok(Some(len)) => shared.dispatch(&buf[..len]),
            Ok(None) => return,
            Err(error) => {
                warn!(%error, "reading the interface failed");
                shared.lost(fd);
                return;
            }
        }
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn interface_name(fd: RawFd) -> Option<String> {
    use std::ffi::CStr;

    // SAFETY: an all-zero ifreq is valid.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    // SAFETY: TUNGETIFF writes one ifreq, which `request` is.
    if unsafe { libc::ioctl(fd, libc::TUNGETIFF, &raw mut request) } < 0 {
        warn!(error = %io::Error::last_os_error(), "the interface's name was not read");
        return None;
    }
    // SAFETY: the kernel ends the name with a zero inside `ifr_name`.
    let name = unsafe { CStr::from_ptr(request.ifr_name.as_ptr()) };
    name.to_str().ok().map(str::to_owned)
}

#[cfg(not(any(target_os = "android", target_os = "linux", target_vendor = "apple")))]
fn interface_name(_fd: RawFd) -> Option<String> {
    None
}

enum Readable {
    Packets,
    Woken,
    Ended,
}

fn wait_readable(fd: Option<&OwnedFd>, wake: &WakePipe) -> io::Result<Readable> {
    let mut fds = [
        libc::pollfd {
            fd: wake.read.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: fd.map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let count = if fd.is_some() { 2 } else { 1 };
    // SAFETY: `fds` holds `count` valid pollfd structs.
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), count, -1) };
    if ready < 0 {
        let error = io::Error::last_os_error();
        return match error.kind() {
            io::ErrorKind::Interrupted => Ok(Readable::Woken),
            _ => Err(error),
        };
    }
    if fds[0].revents != 0 {
        return Ok(Readable::Woken);
    }
    if fds[1].revents & libc::POLLIN != 0 {
        return Ok(Readable::Packets);
    }
    if fds[1].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Ok(Readable::Ended);
    }
    Ok(Readable::Woken)
}

/// Packets for the router's stack, which polls them from its own thread.
#[derive(Debug, Default)]
struct Inbox {
    state: Mutex<InboxState>,
    ready: Condvar,
}

#[derive(Debug, Default)]
struct InboxState {
    packets: VecDeque<Vec<u8>>,
    woken: bool,
    closed: bool,
}

impl Inbox {
    fn push(&self, packet: Vec<u8>) {
        let mut state = lock(&self.state);
        if state.closed || state.packets.len() >= ROUTER_QUEUE {
            return;
        }
        state.packets.push_back(packet);
        self.ready.notify_one();
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.ready.notify_one();
    }
}

impl Wake for Inbox {
    fn wake(&self) {
        lock(&self.state).woken = true;
        self.ready.notify_one();
    }
}

/// The router's device: packets from the shared reader, written into the interface open now.
/// Dropping it takes the router's routes off the interface.
pub struct RouterDevice {
    tun: Arc<Tun>,
    inbox: Arc<Inbox>,
}

impl PacketIo for RouterDevice {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        let mut state = lock(&self.inbox.state);
        let Some(packet) = state.packets.pop_front() else {
            if state.closed {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "the VpnService interface was lost",
                ));
            }
            return Ok(None);
        };
        drop(state);
        let target = buf
            .get_mut(..packet.len())
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        target.copy_from_slice(&packet);
        Ok(Some(packet.len()))
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.tun.shared.write(packet)
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        let mut state = lock(&self.inbox.state);
        if state.packets.is_empty() && !state.woken && !state.closed {
            state = match timeout {
                Some(timeout) => {
                    self.inbox
                        .ready
                        .wait_timeout(state, timeout)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .inbox
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
        state.woken = false;
        Ok(())
    }
}

impl Device for RouterDevice {
    fn waker(&self) -> Arc<dyn Wake> {
        Arc::clone(&self.inbox) as Arc<dyn Wake>
    }
}

impl Drop for RouterDevice {
    fn drop(&mut self) {
        self.tun.detach_router(&self.inbox);
    }
}

/// GotaTun's inbound side: the packets the reader split off.
#[derive(Debug)]
pub struct OverlayRx(pub mpsc::Receiver<Vec<u8>>);

impl IpRecv for OverlayRx {
    async fn recv<'a>(
        &'a mut self,
        _pool: &mut PacketBufPool,
    ) -> io::Result<impl Iterator<Item = Packet<Ip>> + Send + 'a> {
        loop {
            let bytes = self.0.recv().await.ok_or_else(|| {
                io::Error::new(io::ErrorKind::UnexpectedEof, "the overlay queue closed")
            })?;
            if let Ok(packet) = Packet::<[u8]>::copy_from(bytes.as_slice()).try_into_ip() {
                return Ok(std::iter::once(packet));
            }
        }
    }

    fn mtu(&self) -> MtuWatcher {
        MtuWatcher::new(WIREGUARD_MTU)
    }
}

/// GotaTun's outbound side: its decrypted packets, into whichever interface is open.
pub struct TunWriter {
    shared: Arc<Shared>,
    /// This device's address on the hub's overlay.
    address: Ipv4Addr,
}

impl TunWriter {
    /// A packet with no interface open, or one the interface refuses, is dropped: WireGuard
    /// keeps running across an interface that is replaced.
    fn write(&self, packet: &mut [u8]) {
        if self.shared.swapped(packet, self.address, Flows::incoming) == Verdict::Pass {
            let _ = self.shared.write(packet);
        }
    }
}

impl IpSend for TunWriter {
    async fn send(&mut self, packet: Packet<Ip>) -> io::Result<()> {
        self.write(&mut packet.into_bytes());
        Ok(())
    }
}

/// The outbound side of a LAN direct link's GotaTun. WireGuard holds a peer to its own source
/// address but not to a destination, so only what is for this phone's overlay address passes.
pub struct DirectWriter(pub TunWriter);

impl IpSend for DirectWriter {
    async fn send(&mut self, packet: Packet<Ip>) -> io::Result<()> {
        let mut packet = packet.into_bytes();
        if lan_packet::admits(&packet, self.0.address) {
            self.0.write(&mut packet);
        }
        Ok(())
    }
}

/// Wakes the reader when the descriptor changes or the core stops.
struct WakePipe {
    read: OwnedFd,
    write: OwnedFd,
}

impl WakePipe {
    fn new() -> io::Result<Self> {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors pipe writes.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pipe succeeded, so both descriptors are open and owned by nobody else.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        for fd in [&read, &write] {
            set_nonblocking(fd.as_raw_fd())?;
            set_cloexec(fd.as_raw_fd())?;
        }
        Ok(Self { read, write })
    }

    fn wake(&self) {
        // A full pipe already holds a wake, so a failed write loses nothing.
        // SAFETY: one byte from a valid buffer; the pipe is non-blocking.
        let _ = unsafe { libc::write(self.write.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }

    fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: `buf` is valid for its length; the pipe is non-blocking.
        while unsafe { libc::read(self.read.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor the caller owns.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn set_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: fcntl on a descriptor the caller owns.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn read_packet(fd: RawFd, buf: &mut [u8]) -> io::Result<Option<usize>> {
    loop {
        // SAFETY: `buf` is valid for writes of its length.
        let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if read > 0 {
            return Ok(Some(read.unsigned_abs()));
        }
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the VpnService interface ended",
            ));
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(None),
            _ => return Err(error),
        }
    }
}

fn write_packet(fd: RawFd, packet: &[u8]) -> io::Result<()> {
    loop {
        // SAFETY: `packet` is valid for reads of its length.
        let written = unsafe { libc::write(fd, packet.as_ptr().cast(), packet.len()) };
        if written >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // The interface's queue is full: drop the packet rather than end the stack. The pair of
        // datagram sockets in front of iOS's packets says so with ENOBUFS.
        if cfg!(target_vendor = "apple") && error.raw_os_error() == Some(libc::ENOBUFS) {
            return Ok(());
        }
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(()),
            _ => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        os::{fd::IntoRawFd, unix::net::UnixStream},
        sync::atomic::AtomicU32,
    };

    use super::*;
    use crate::LogLevel;

    /// An app whose interfaces are socket pairs: the test holds the far end of each. A stream
    /// keeps no packet boundaries, so each test sends one packet at a time.
    #[derive(Default)]
    struct FakeHost {
        opened: Mutex<Vec<(TunRequest, UnixStream)>>,
        closed: AtomicU32,
        refuse: AtomicBool,
    }

    impl FakeHost {
        fn requests(&self) -> Vec<TunRequest> {
            lock(&self.opened)
                .iter()
                .map(|(request, _)| request.clone())
                .collect()
        }

        fn far_end(&self) -> UnixStream {
            lock(&self.opened)
                .last()
                .expect("an interface was opened")
                .1
                .try_clone()
                .unwrap()
        }
    }

    impl Host for FakeHost {
        fn protect(&self, _fd: i32) -> bool {
            true
        }

        fn open_tun(&self, request: TunRequest) -> i32 {
            if self.refuse.load(Ordering::Relaxed) {
                return -1;
            }
            let (near, far) = UnixStream::pair().unwrap();
            far.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            lock(&self.opened).push((request, far));
            near.into_raw_fd()
        }

        fn close_tun(&self) {
            self.closed.fetch_add(1, Ordering::Relaxed);
        }

        fn log(&self, _level: LogLevel, _target: String, _message: String) {}
    }

    fn network(text: &str) -> Network {
        text.parse().unwrap()
    }

    fn overlay() -> OverlayWants {
        OverlayWants {
            address: Ipv4Addr::new(10, 66, 0, 202),
            prefix_len: 24,
            routes: vec![network("10.66.0.0/24")],
            split: vec![network("10.66.0.0/24")],
        }
    }

    fn packet_to(destination: [u8; 4]) -> Vec<u8> {
        let mut packet = vec![0u8; 20];
        packet[0] = 0x45;
        packet[16..20].copy_from_slice(&destination);
        packet
    }

    fn router_routes() -> Vec<Network> {
        vec![network("0.0.0.0/1"), network("128.0.0.0/1")]
    }

    #[test]
    fn test_request_puts_overlay_address_first_and_caps_mtu() {
        let wants = Wants {
            overlays: BTreeMap::from([(Slot::FIRST, overlay())]),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: router_routes(),
                excluded: vec![network("203.0.113.7/32")],
                dns: RouterDns::Asked,
            }),
            apps: AppLists::default(),
            ..Wants::default()
        };

        let request = wants.request(false).unwrap();

        assert_eq!(request.addresses, ["10.66.0.202/24", "198.19.0.1/30"]);
        assert_eq!(request.routes, ["10.66.0.0/24", "0.0.0.0/1", "128.0.0.0/1"]);
        assert_eq!(request.excluded_routes, ["203.0.113.7/32"]);
        assert_eq!(request.dns_servers, ["198.19.0.2"]);
        assert_eq!(request.mtu, WIREGUARD_MTU);
    }

    #[test]
    fn test_request_without_router_routes_leaves_router_address_out() {
        let wants = Wants {
            overlays: BTreeMap::from([(Slot::FIRST, overlay())]),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: Vec::new(),
                excluded: Vec::new(),
                dns: RouterDns::Asked,
            }),
            apps: AppLists::default(),
            ..Wants::default()
        };

        let request = wants.request(false).unwrap();

        assert_eq!(request.addresses, ["10.66.0.202/24"]);
        assert!(request.dns_servers.is_empty());
    }

    #[test]
    fn test_request_for_the_peers_names_alone_has_the_resolver_and_the_zone_and_no_routes() {
        let mut wants = Wants {
            overlays: BTreeMap::from([(Slot::FIRST, overlay())]),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: Vec::new(),
                excluded: Vec::new(),
                dns: RouterDns::Searched,
            }),
            apps: AppLists::default(),
            ..Wants::default()
        };

        let request = wants.request(false).unwrap();

        assert_eq!(request.addresses, ["10.66.0.202/24", "198.19.0.1/30"]);
        assert_eq!(request.routes, ["10.66.0.0/24"]);
        assert_eq!(request.dns_servers, ["198.19.0.2"]);
        assert_eq!(request.search_domains, ["groupn.internal"]);
        wants.router.as_mut().unwrap().dns = RouterDns::Unused;
        assert!(wants.request(false).unwrap().search_domains.is_empty());
    }

    fn for_ios(routes: &[&str], dns: RouterDns, names: Option<&[String]>) -> TunRequest {
        let wants = Wants {
            overlays: BTreeMap::from([(Slot::FIRST, overlay())]),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: routes.iter().map(|text| network(text)).collect(),
                excluded: Vec::new(),
                dns,
            }),
            ..Wants::default()
        };
        let mut request = wants.request(false).unwrap();
        suit_ios(&mut request, names);
        request
    }

    #[test]
    fn test_ios_in_lan_routes_the_resolver_and_asks_it_for_the_peers_names_alone() {
        let request = for_ios(&[], RouterDns::Searched, Some(&[]));

        assert_eq!(request.addresses, ["10.66.0.202/24", "198.19.0.1/30"]);
        assert_eq!(request.routes, ["10.66.0.0/24", "198.19.0.2/32"]);
        assert_eq!(request.match_domains, ["groupn.internal"]);
    }

    #[test]
    fn test_ios_asks_the_resolver_for_the_rules_names_beside_the_peers() {
        let names = ["example.com".to_owned()];

        let request = for_ios(&["198.18.0.0/16"], RouterDns::Searched, Some(&names));

        assert_eq!(request.match_domains, ["example.com", "groupn.internal"]);
        assert!(request.addresses.iter().all(|text| !text.contains(':')));
    }

    #[test]
    fn test_ios_in_full_takes_ipv6_into_the_interface_and_every_name() {
        let routes = ["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"];

        let request = for_ios(&routes, RouterDns::Searched, None);

        assert_eq!(request.addresses.last().unwrap(), IPV6_ADDRESS);
        for route in ["::/1", "8000::/1", "198.19.0.2/32"] {
            assert!(request.routes.contains(&route.to_owned()), "{route}");
        }
        assert!(request.match_domains.is_empty());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn test_a_full_datagram_queue_drops_the_packet() {
        let (near, _far) = std::os::unix::net::UnixDatagram::pair().unwrap();
        near.set_nonblocking(true).unwrap();
        let mut full = false;
        for _ in 0..10_000 {
            full |= near
                .send(&[0; 1000])
                .is_err_and(|error| error.raw_os_error() == Some(libc::ENOBUFS));
        }

        assert!(full, "the queue has an end, and says ENOBUFS there");
        write_packet(near.as_raw_fd(), &[0; 1000]).unwrap();
    }

    #[test]
    fn test_allowed_apps_take_the_router_with_a_default_route_and_win_over_disallowed() {
        let wants = Wants {
            overlays: BTreeMap::new(),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: Vec::new(),
                excluded: Vec::new(),
                dns: RouterDns::Unused,
            }),
            apps: AppLists {
                allowed: vec!["com.example.mail".to_owned()],
                disallowed: vec!["com.example.bank".to_owned()],
            },
            ..Wants::default()
        };

        let request = wants.request(false).unwrap();

        assert_eq!(request.addresses, ["198.19.0.1/30"]);
        assert_eq!(request.routes, ["0.0.0.0/0"]);
        assert_eq!(request.allowed_apps, ["com.example.mail"]);
        assert!(request.disallowed_apps.is_empty());
    }

    #[test]
    fn test_disallowed_apps_ride_any_interface_and_add_no_route() {
        let wants = Wants {
            overlays: BTreeMap::from([(Slot::FIRST, overlay())]),
            router: None,
            apps: AppLists {
                allowed: Vec::new(),
                disallowed: vec!["com.example.bank".to_owned()],
            },
            ..Wants::default()
        };

        let request = wants.request(false).unwrap();

        assert_eq!(request.routes, ["10.66.0.0/24"]);
        assert_eq!(request.disallowed_apps, ["com.example.bank"]);
    }

    #[test]
    fn test_a_change_of_apps_replaces_the_open_interface() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
            .unwrap();

        tun.set_apps(AppLists {
            allowed: Vec::new(),
            disallowed: vec!["com.example.bank".to_owned()],
        })
        .unwrap();

        let requests = host.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1].disallowed_apps, ["com.example.bank"]);
    }

    #[test]
    fn test_request_with_nothing_wanted_is_none() {
        assert_eq!(Wants::default().request(false), None);
    }

    #[test]
    fn test_overlay_packets_reach_wireguard_and_others_the_router() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, mut wireguard) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
            .unwrap();
        let mut device = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Asked)
            .unwrap();
        let mut far = host.far_end();

        far.write_all(&packet_to([10, 66, 0, 1])).unwrap();
        assert_eq!(
            wireguard.blocking_recv().unwrap(),
            packet_to([10, 66, 0, 1])
        );
        far.write_all(&packet_to([1, 1, 1, 1])).unwrap();

        device.wait(Some(Duration::from_secs(5))).unwrap();
        let mut buf = [0u8; 64];
        let len = device.try_recv(&mut buf).unwrap().unwrap();
        assert_eq!(&buf[..len], packet_to([1, 1, 1, 1]).as_slice());
    }

    #[test]
    fn test_router_writes_reach_the_interface_open_now() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let mut device = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Unused)
            .unwrap();

        device.send(&packet_to([10, 0, 0, 9])).unwrap();

        let mut buf = [0u8; 64];
        let len = host.far_end().read(&mut buf).unwrap();
        assert_eq!(&buf[..len], packet_to([10, 0, 0, 9]).as_slice());
    }

    #[test]
    fn test_interface_is_replaced_only_when_the_request_changes() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
            .unwrap();
        let device = tun.attach_router(router::TUN);

        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Asked)
            .unwrap();
        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Asked)
            .unwrap();
        drop(device);

        let requests = host.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[1].addresses.len(), 2);
        assert_eq!(requests[2], requests[0]);
    }

    #[test]
    fn test_interface_closes_when_nothing_wants_it() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
            .unwrap();

        assert_eq!(host.closed.load(Ordering::Relaxed), 0);
        tun.set_overlay(Slot::FIRST, None).unwrap();
        tun.set_overlay(Slot::FIRST, None).unwrap();

        assert!(!tun.shared.is_open());
        assert_eq!(host.closed.load(Ordering::Relaxed), 1);
        assert_eq!(tun.overlay_address(Slot::FIRST), None);
    }

    /// The hub in the second slot, on 10.67.0.0/24.
    fn second() -> (Slot, OverlayWants) {
        let wants = OverlayWants {
            address: Ipv4Addr::new(10, 67, 0, 16),
            prefix_len: 24,
            routes: vec![network("10.67.0.0/24")],
            split: vec![network("10.67.0.0/24")],
        };
        (Slot::new(1).unwrap(), wants)
    }

    #[test]
    fn test_the_first_address_is_no_hubs_from_two_hubs_until_the_interface_closes() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (slot, wants) = second();
        let (to_first, _first) = mpsc::channel(8);
        let (to_second, _second) = mpsc::channel(8);

        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first.clone())))
            .unwrap();
        tun.set_overlay(slot, Some((wants, to_second))).unwrap();
        tun.set_overlay(slot, None).unwrap();
        let _router = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Asked)
            .unwrap();
        tun.set_router_network(Vec::new(), Vec::new(), RouterDns::Unused)
            .unwrap();
        tun.set_overlay(Slot::FIRST, None).unwrap();
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first)))
            .unwrap();

        let addresses: Vec<Vec<String>> = host
            .requests()
            .into_iter()
            .map(|request| request.addresses)
            .collect();
        let anchored = ["198.19.0.1/30", "10.66.0.202/24"];
        assert_eq!(addresses.len(), 6);
        assert_eq!(addresses[0], ["10.66.0.202/24"]);
        assert_eq!(
            addresses[1],
            ["198.19.0.1/30", "10.66.0.202/24", "10.67.0.16/24"]
        );
        assert_eq!(addresses[2], anchored);
        assert_eq!(addresses[3], anchored, "the router's address is there once");
        assert_eq!(addresses[4], anchored);
        assert_eq!(addresses[5], ["10.66.0.202/24"], "one hub again");
        assert_eq!(host.requests()[1].routes, ["10.66.0.0/24", "10.67.0.0/24"]);
    }

    #[test]
    fn test_a_lost_interface_comes_back_without_the_first_address_of_two_hubs() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (signals, mut received) = mpsc::channel(4);
        tun.report_loss_to(signals);
        let (slot, wants) = second();
        let (to_first, _first) = mpsc::channel(8);
        let (to_second, _second) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first.clone())))
            .unwrap();
        tun.set_overlay(slot, Some((wants, to_second))).unwrap();
        tun.set_overlay(slot, None).unwrap();

        lock(&host.opened).clear();
        assert_eq!(received.blocking_recv(), Some(Signal::TunLost));
        assert!(!tun.is_open());
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first)))
            .unwrap();

        assert_eq!(host.requests()[0].addresses, ["10.66.0.202/24"]);
    }

    /// A UDP packet with no checksum, which the swap leaves so.
    fn datagram(source: [u8; 4], destination: [u8; 4], ports: (u16, u16)) -> Vec<u8> {
        let mut packet = packet_to(destination);
        packet[9] = 17;
        packet[12..16].copy_from_slice(&source);
        packet.extend_from_slice(&ports.0.to_be_bytes());
        packet.extend_from_slice(&ports.1.to_be_bytes());
        packet.extend_from_slice(&[0, 8, 0, 0]);
        packet
    }

    #[test]
    fn test_with_two_hubs_each_gets_its_own_source_and_the_reply_the_first_address() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (slot, wants) = second();
        let (to_first, mut first) = mpsc::channel(8);
        let (to_second, mut other) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first)))
            .unwrap();
        tun.set_overlay(slot, Some((wants, to_second))).unwrap();
        let mut far = host.far_end();
        let anchor = [198, 19, 0, 1];
        let mut buf = [0u8; 64];

        for (hub, address, peer) in [
            (&mut first, [10, 66, 0, 202], [10, 66, 0, 5]),
            (&mut other, [10, 67, 0, 16], [10, 67, 0, 5]),
        ] {
            far.write_all(&datagram(anchor, peer, (40000, 53))).unwrap();
            let sent = hub.blocking_recv().unwrap();
            assert_eq!(sent[12..16], address);

            tun.writer(address.into())
                .write(&mut datagram(peer, address, (53, 40000)));
            let len = far.read(&mut buf).unwrap();
            assert_eq!(buf[16..20], anchor);
            assert_eq!(len, 28);
        }
    }

    #[test]
    fn test_a_direct_peers_packets_pass_the_hub_with_the_same_swap() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (slot, wants) = second();
        let (to_first, mut first) = mpsc::channel(8);
        let (to_second, _second) = mpsc::channel(8);
        let (to_direct, mut direct) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first.clone())))
            .unwrap();
        tun.set_overlay(slot, Some((wants, to_second))).unwrap();
        let mut far = host.far_end();
        let anchor = [198, 19, 0, 1];
        let (peer, other) = ([10, 66, 0, 5], [10, 66, 0, 6]);

        tun.set_direct(Slot::FIRST, BTreeSet::from([peer.into()]), &to_direct);
        far.write_all(&datagram(anchor, peer, (40000, 53))).unwrap();
        assert_eq!(
            direct.blocking_recv().unwrap()[12..],
            datagram([10, 66, 0, 202], peer, (40000, 53))[12..]
        );
        far.write_all(&datagram(anchor, other, (40000, 53)))
            .unwrap();
        assert_eq!(first.blocking_recv().unwrap()[16..20], other);

        tun.set_overlay(Slot::FIRST, Some((overlay(), to_first)))
            .unwrap();
        far.write_all(&datagram(anchor, peer, (40000, 53))).unwrap();
        assert!(direct.blocking_recv().is_some(), "the hub came up again");

        tun.set_direct(Slot::FIRST, BTreeSet::new(), &to_direct);
        far.write_all(&datagram(anchor, peer, (40000, 53))).unwrap();
        assert_eq!(first.blocking_recv().unwrap()[16..20], peer);
    }

    #[test]
    fn test_a_packet_too_long_for_the_lan_is_answered_and_not_sent() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_hub, mut hub) = mpsc::channel(8);
        let (to_direct, mut direct) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_hub)))
            .unwrap();
        let mut far = host.far_end();
        let (own, peer) = ([10, 66, 0, 202], [10, 66, 0, 5]);
        let mut long = datagram(own, peer, (40000, 53));
        long.resize(1421, 0);

        far.write_all(&long).unwrap();
        assert_eq!(hub.blocking_recv().unwrap().len(), 1421, "the hub's fits");
        tun.set_direct(Slot::FIRST, BTreeSet::from([peer.into()]), &to_direct);
        far.write_all(&long).unwrap();

        let mut buf = [0u8; 128];
        let len = far.read(&mut buf).unwrap();
        assert_eq!(
            buf[..len],
            lan_packet::too_big(&long, 1420).expect("an answer")
        );
        far.write_all(&long[..1420]).unwrap();
        assert_eq!(direct.blocking_recv().unwrap().len(), 1420);
    }

    #[tokio::test]
    async fn test_a_direct_peer_reaches_this_phones_address_only() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_hub, _hub) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_hub)))
            .unwrap();
        let own = Ipv4Addr::new(10, 66, 0, 202);
        let peer = [10, 66, 0, 5];
        let mut writer = DirectWriter(tun.writer(own));

        for destination in [[192, 168, 1, 20], [10, 66, 0, 1], own.octets()] {
            let packet = datagram(peer, destination, (53, 40000));
            let packet = Packet::<[u8]>::copy_from(packet.as_slice());
            writer
                .send(packet.try_into_ip().ok().unwrap())
                .await
                .unwrap();
        }

        let mut buf = [0u8; 128];
        let len = host.far_end().read(&mut buf).unwrap();
        assert_eq!(buf[..len], datagram(peer, own.octets(), (53, 40000)));
    }

    #[test]
    fn test_with_one_hub_no_packet_is_changed() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, mut wireguard) = mpsc::channel(8);
        tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
            .unwrap();
        let packet = datagram([198, 19, 0, 1], [10, 66, 0, 5], (40000, 53));

        host.far_end().write_all(&packet).unwrap();

        assert_eq!(wireguard.blocking_recv().unwrap(), packet);
    }

    #[test]
    fn test_refused_interface_is_an_error() {
        let host = Arc::new(FakeHost::default());
        host.refuse.store(true, Ordering::Relaxed);
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);

        assert!(
            tun.set_overlay(Slot::FIRST, Some((overlay(), to_wireguard)))
                .is_err()
        );
    }

    #[test]
    fn test_lost_interface_signals_the_agent_and_ends_the_router() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (signals, mut received) = mpsc::channel(4);
        tun.report_loss_to(signals);
        let mut device = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), RouterDns::Unused)
            .unwrap();

        drop(lock(&host.opened).pop());

        assert_eq!(received.blocking_recv(), Some(Signal::TunLost));
        device.wait(Some(Duration::from_secs(5))).unwrap();
        let mut buf = [0u8; 64];
        assert_eq!(
            device.try_recv(&mut buf).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
}

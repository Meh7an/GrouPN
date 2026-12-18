//! The one VpnService TUN the router and WireGuard share. One reader thread sends the overlay's
//! packets to GotaTun and the rest to the router's stack, so WireGuard keeps working in modes
//! where the router needs no TUN. Android fixes an interface's addresses and routes at
//! `establish()`, so a change of either asks the app for a new interface and swaps its descriptor
//! in under the reader and both writers.

use std::{
    collections::VecDeque,
    io,
    net::{IpAddr, Ipv4Addr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use agent::parts::Signal;
use gotatun::{
    packet::{Ip, Packet, PacketBufPool},
    tun::{IpRecv, IpSend, MtuWatcher},
};
use router::{Device, Network, PacketIo, TunConfig, Wake};
use tokio::sync::mpsc;
use tracing::warn;

use crate::{Host, TunRequest};

/// GotaTun reads into 4096-byte buffers, WireGuard's header and tag included, so a larger
/// datagram is cut and dropped: the phone's interface stays at 4064 whatever the profile says.
pub const WIREGUARD_MTU: u16 = 4064;
/// Packets waiting for the router's stack; more are dropped, as a congested link would.
const ROUTER_QUEUE: usize = 1024;
/// Packets one wake of the reader takes before it looks at its wake pipe again.
const READ_BATCH: usize = 64;
const READ_BUFFER: usize = 65_535;
/// What takes the allowed applications' traffic into the router.
const DEFAULT_ROUTE: Network = Network {
    address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    prefix_len: 0,
};

/// What WireGuard wants of the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayWants {
    /// The device's overlay address, the first on the interface: the kernel takes it as every
    /// route's source, and the hub's WireGuard accepts no other.
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    /// The networks routed into the interface for WireGuard.
    pub routes: Vec<Network>,
    /// The networks whose packets go to WireGuard rather than the router.
    pub split: Vec<Network>,
}

/// What the router wants of the interface. Its address and DNS are set only with its routes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RouterWants {
    tun: TunConfig,
    routes: Vec<Network>,
    excluded: Vec<Network>,
    dns: bool,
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
    overlay: Option<OverlayWants>,
    router: Option<RouterWants>,
    apps: AppLists,
}

impl Wants {
    /// The interface both sides want together; `None` when neither wants one. While the router
    /// runs, the allowed applications' traffic all enters it, so the router decides it by their
    /// rule whatever the routes.
    fn request(&self) -> Option<TunRequest> {
        let always_apps = !self.apps.allowed.is_empty();
        let router = self
            .router
            .as_ref()
            .filter(|wants| always_apps || !wants.routes.is_empty());
        if self.overlay.is_none() && router.is_none() {
            return None;
        }
        let mut request = TunRequest {
            addresses: Vec::new(),
            routes: Vec::new(),
            excluded_routes: Vec::new(),
            dns_servers: Vec::new(),
            mtu: WIREGUARD_MTU,
            allowed_apps: self.apps.allowed.clone(),
            disallowed_apps: if always_apps {
                Vec::new()
            } else {
                self.apps.disallowed.clone()
            },
        };
        if let Some(overlay) = &self.overlay {
            request
                .addresses
                .push(format!("{}/{}", overlay.address, overlay.prefix_len));
            add_networks(&mut request.routes, &overlay.routes);
        }
        if let Some(router) = router {
            request
                .addresses
                .push(format!("{}/{}", router.tun.address, router.tun.prefix_len));
            add_networks(&mut request.routes, &router.routes);
            if always_apps {
                add_networks(&mut request.routes, &[DEFAULT_ROUTE]);
            }
            add_networks(&mut request.excluded_routes, &router.excluded);
            if router.dns {
                request.dns_servers.push(router.tun.resolver.to_string());
            }
            request.mtu = request.mtu.min(router.tun.mtu);
        }
        Some(request)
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
    split: RwLock<Split>,
    router: RwLock<Option<Arc<Inbox>>>,
    signals: OnceLock<mpsc::Sender<Signal>>,
    wake: WakePipe,
    stop: AtomicBool,
}

/// Where the overlay's packets go.
#[derive(Debug, Default)]
struct Split {
    networks: Vec<(u32, u32)>,
    wireguard: Option<mpsc::Sender<Vec<u8>>>,
}

impl Split {
    fn holds(&self, packet: &[u8]) -> bool {
        if packet.len() < 20 || packet[0] >> 4 != 4 {
            return false;
        }
        let destination = u32::from_be_bytes([packet[16], packet[17], packet[18], packet[19]]);
        self.networks
            .iter()
            .any(|&(network, mask)| destination & mask == network)
    }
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
            split: RwLock::default(),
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

    /// Sets what WireGuard wants and where its packets go, or clears both, then makes the
    /// interface match.
    ///
    /// # Errors
    /// Returns why Android refused the interface.
    pub fn set_overlay(
        &self,
        overlay: Option<(OverlayWants, mpsc::Sender<Vec<u8>>)>,
    ) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        let (overlay, wireguard) = overlay.unzip();
        *self
            .shared
            .split
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Split {
            networks: overlay
                .as_ref()
                .map_or_else(Vec::new, |overlay| masked(&overlay.split)),
            wireguard,
        };
        wants.overlay = overlay;
        self.apply(&wants)
    }

    /// The device's overlay address while WireGuard is up.
    pub fn overlay_address(&self) -> Option<Ipv4Addr> {
        lock(&self.wants)
            .overlay
            .as_ref()
            .map(|overlay| overlay.address)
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
            dns: false,
        });
        RouterDevice {
            tun: Arc::clone(self),
            inbox,
        }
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
        dns: bool,
    ) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        if let Some(router) = &mut wants.router {
            router.routes = routes;
            router.excluded = excluded;
            router.dns = dns;
        }
        self.apply(&wants)
    }

    /// Sets the applications the interface takes, then makes the interface match.
    ///
    /// # Errors
    /// Returns why Android refused the interface.
    pub fn set_apps(&self, apps: AppLists) -> io::Result<()> {
        let mut wants = lock(&self.wants);
        wants.apps = apps;
        self.apply(&wants)
    }

    /// WireGuard's writer into whichever interface is open.
    pub fn writer(&self) -> TunWriter {
        TunWriter(Arc::clone(&self.shared))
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
        if let Err(error) = self.apply(&wants) {
            warn!(%error, "the interface without the router's routes was refused");
        }
    }

    /// Opens, replaces or closes the app's interface so that it is what `wants` asks for.
    fn apply(&self, wants: &Wants) -> io::Result<()> {
        let request = wants.request();
        let mut established = lock(&self.shared.established);
        if *established == request && (request.is_none() || self.shared.is_open()) {
            return Ok(());
        }
        let fd = match &request {
            None => None,
            Some(request) => Some(Arc::new(self.establish(request.clone())?)),
        };
        self.shared.install(fd);
        *established = request;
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

    fn dispatch(&self, packet: &[u8]) {
        let split = self.split.read().unwrap_or_else(PoisonError::into_inner);
        if split.holds(packet) {
            if let Some(wireguard) = &split.wireguard {
                let _ = wireguard.try_send(packet.to_vec());
            }
            return;
        }
        drop(split);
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
pub struct TunWriter(Arc<Shared>);

impl IpSend for TunWriter {
    async fn send(&mut self, packet: Packet<Ip>) -> io::Result<()> {
        // A packet with no interface open, or one the interface refuses, is dropped: WireGuard
        // keeps running across an interface that is replaced.
        let _ = self.0.write(&packet.into_bytes());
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
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            // The interface's queue is full: drop the packet rather than end the stack.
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
    };

    use super::*;
    use crate::LogLevel;

    /// An app whose interfaces are socket pairs: the test holds the far end of each. A stream
    /// keeps no packet boundaries, so each test sends one packet at a time.
    #[derive(Default)]
    struct FakeHost {
        opened: Mutex<Vec<(TunRequest, UnixStream)>>,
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
            overlay: Some(overlay()),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: router_routes(),
                excluded: vec![network("203.0.113.7/32")],
                dns: true,
            }),
            apps: AppLists::default(),
        };

        let request = wants.request().unwrap();

        assert_eq!(request.addresses, ["10.66.0.202/24", "198.19.0.1/30"]);
        assert_eq!(request.routes, ["10.66.0.0/24", "0.0.0.0/1", "128.0.0.0/1"]);
        assert_eq!(request.excluded_routes, ["203.0.113.7/32"]);
        assert_eq!(request.dns_servers, ["198.19.0.2"]);
        assert_eq!(request.mtu, WIREGUARD_MTU);
    }

    #[test]
    fn test_request_without_router_routes_leaves_router_address_out() {
        let wants = Wants {
            overlay: Some(overlay()),
            router: Some(RouterWants {
                tun: router::TUN,
                routes: Vec::new(),
                excluded: Vec::new(),
                dns: true,
            }),
            apps: AppLists::default(),
        };

        let request = wants.request().unwrap();

        assert_eq!(request.addresses, ["10.66.0.202/24"]);
        assert!(request.dns_servers.is_empty());
    }

    #[test]
    fn test_allowed_apps_take_the_router_with_a_default_route_and_win_over_disallowed() {
        let wants = Wants {
            overlay: None,
            router: Some(RouterWants {
                tun: router::TUN,
                routes: Vec::new(),
                excluded: Vec::new(),
                dns: false,
            }),
            apps: AppLists {
                allowed: vec!["com.example.mail".to_owned()],
                disallowed: vec!["com.example.bank".to_owned()],
            },
        };

        let request = wants.request().unwrap();

        assert_eq!(request.addresses, ["198.19.0.1/30"]);
        assert_eq!(request.routes, ["0.0.0.0/0"]);
        assert_eq!(request.allowed_apps, ["com.example.mail"]);
        assert!(request.disallowed_apps.is_empty());
    }

    #[test]
    fn test_disallowed_apps_ride_any_interface_and_add_no_route() {
        let wants = Wants {
            overlay: Some(overlay()),
            router: None,
            apps: AppLists {
                allowed: Vec::new(),
                disallowed: vec!["com.example.bank".to_owned()],
            },
        };

        let request = wants.request().unwrap();

        assert_eq!(request.routes, ["10.66.0.0/24"]);
        assert_eq!(request.disallowed_apps, ["com.example.bank"]);
    }

    #[test]
    fn test_a_change_of_apps_replaces_the_open_interface() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);
        tun.set_overlay(Some((overlay(), to_wireguard))).unwrap();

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
        assert_eq!(Wants::default().request(), None);
    }

    #[test]
    fn test_overlay_packets_reach_wireguard_and_others_the_router() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, mut wireguard) = mpsc::channel(8);
        tun.set_overlay(Some((overlay(), to_wireguard))).unwrap();
        let mut device = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), true)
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
        tun.set_router_network(router_routes(), Vec::new(), false)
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
        tun.set_overlay(Some((overlay(), to_wireguard))).unwrap();
        let device = tun.attach_router(router::TUN);

        tun.set_router_network(router_routes(), Vec::new(), true)
            .unwrap();
        tun.set_router_network(router_routes(), Vec::new(), true)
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
        tun.set_overlay(Some((overlay(), to_wireguard))).unwrap();

        tun.set_overlay(None).unwrap();

        assert!(!tun.shared.is_open());
        assert_eq!(tun.overlay_address(), None);
    }

    #[test]
    fn test_refused_interface_is_an_error() {
        let host = Arc::new(FakeHost::default());
        host.refuse.store(true, Ordering::Relaxed);
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (to_wireguard, _wireguard) = mpsc::channel(8);

        assert!(tun.set_overlay(Some((overlay(), to_wireguard))).is_err());
    }

    #[test]
    fn test_lost_interface_signals_the_agent_and_ends_the_router() {
        let host = Arc::new(FakeHost::default());
        let tun = Tun::new(Arc::clone(&host) as Arc<dyn Host>).unwrap();
        let (signals, mut received) = mpsc::channel(4);
        tun.report_loss_to(signals);
        let mut device = tun.attach_router(router::TUN);
        tun.set_router_network(router_routes(), Vec::new(), false)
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

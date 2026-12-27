//! The router's `Platform` on macOS: a utun through tun-rs, routes through `route(8)`, split DNS
//! through a configd session key, and sockets kept on the physical interface by `IP_BOUND_IF`
//! (all proven in M0.7). A pinned service's sockets are kept on the WireGuard utun by the same
//! option, once the agent has named it with `set_overlay_interface`; that is not measured on
//! macOS yet. With every name captured, the key has an empty match domain, and the
//! physical resolvers' addresses are routed into the utun too, so a resolver on the local subnet
//! is captured as well; one that is also the gateway is not, or the gateway would go with it.
//! The zone of the peers' names has a key of its own, which also makes it a search domain. macOS
//! puts it after the physical network's (measured on macOS 27), so where both know a bare name,
//! the physical network's device is found.
//! The owner of a flow, for the per-app rules, is the process that holds its socket
//! (`owners`); the TUN takes all traffic while such a rule needs it, and nothing here differs.

use std::{
    fmt, fs, io,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak},
    time::Duration,
};

use router::{
    Device, DnsCapture, FlowOwners, NetworkConfig, PacketIo, PathLink, PhysicalPath, Platform,
    Steps, TUN, TunConfig, Wake,
    socket2::{Domain, Socket},
};
use shared::peer_names::PEER_ZONE;
use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, watch},
    task::{JoinHandle, spawn_blocking},
    time::sleep,
};
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};

use super::{
    adapters,
    dns::{Captured, Store},
    notices,
    owners::{self, MacOwners},
    sys::{self, interface_name},
};
use crate::{
    bsd_routes::{self, Path, Route, Via},
    overlay::{OverlayInterface, OverlaySlot},
    preferred::PreferredAdapters,
};

/// The utun's IPv6 address (RFC 4193), so IPv6 routes can enter it; the router rejects them.
const IPV6_ADDRESS: &str = "fd5e:9a3c:71d4::1";
const IPV6_PREFIX_LEN: u8 = 126;
/// How often the network is read again when no notice came: DNS servers change without one.
const POLL: Duration = Duration::from_secs(30);
/// A change comes as several notices; they are handled once, after they settle.
const SETTLE: Duration = Duration::from_millis(300);
/// `ENOBUFS`: the utun's queue is full, so the packet is dropped as a link would drop it.
const NO_BUFFER_SPACE: i32 = 55;

/// Where the platform keeps its state.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The file that lists the routes in place, for the sweep after a crash.
    pub state_file: PathBuf,
}

/// The router's utun, routes and DNS on macOS.
#[derive(Debug)]
pub struct TunPlatform {
    shared: Arc<Shared>,
    watch: JoinHandle<()>,
}

#[derive(Debug)]
struct Shared {
    settings: Settings,
    store: Store,
    network: AsyncMutex<Applied>,
    physical: Mutex<Snapshot>,
    /// The paths of `physical`, for the agent.
    path: watch::Sender<PhysicalPath>,
    /// The WireGuard utun pinned services are bound to.
    overlay: OverlaySlot,
    /// Which process holds the socket a flow came from, for the per-app rules.
    owners: MacOwners,
    /// The adapter the agent chose for direct traffic, by interface index, which the direct
    /// sockets are bound to in place of the physical path's; `None` leaves them on the physical
    /// path.
    adapter: Mutex<Option<NonZeroU32>>,
    /// The chosen adapter's own DNS servers, which the router asks while its direct sockets are
    /// bound there: the physical path's may not answer from another adapter. Empty while none is
    /// chosen, before they are read, or when it has none.
    adapter_resolvers: Mutex<Vec<SocketAddr>>,
    /// The adapters that applications prefer, with their DNS servers.
    preferred: PreferredAdapters,
    /// Where a start's steps are reported; unset reports none.
    steps: OnceLock<Steps>,
}

/// What is set in macOS now.
#[derive(Debug, Default)]
struct Applied {
    /// The open utun's name.
    tun: Option<String>,
    wanted: Option<NetworkConfig>,
    routes: Vec<Route>,
    /// The names configd sends to the router.
    captured: Captured,
}

/// The physical network as it is now.
#[derive(Debug, Clone, Default)]
struct Snapshot {
    v4: Option<Path>,
    v6: Option<Path>,
    resolvers: Vec<SocketAddr>,
    /// The scoped defaults in the table, ours or the system's.
    scoped: Vec<Route>,
}

impl Snapshot {
    /// Whether `other` has the same paths and resolvers; the scoped defaults are not compared.
    fn same_network(&self, other: &Self) -> bool {
        self.v4 == other.v4 && self.v6 == other.v6 && self.resolvers == other.resolvers
    }

    /// The scoped defaults `applied` needs on these paths that the table no longer holds.
    fn lost_scoped(&self, applied: &Applied) -> Vec<Route> {
        let (Some(wanted), Some(tun)) = (&applied.wanted, &applied.tun) else {
            return Vec::new();
        };
        bsd_routes::wanted(wanted, tun, self.v4.as_ref(), self.v6.as_ref())
            .into_iter()
            .filter(|route| route.is_scoped_default() && !self.scoped.contains(route))
            .collect()
    }

    fn path(&self) -> PhysicalPath {
        let link = |path: &Path| PathLink {
            name: path.interface.clone(),
            index: path.index,
            gateway: Some(path.gateway),
        };
        PhysicalPath {
            v4: self.v4.as_ref().map(link),
            v6: self.v6.as_ref().map(link),
        }
    }
}

impl TunPlatform {
    /// Reads the physical network and starts following its changes, on the current runtime.
    ///
    /// # Errors
    /// Returns why configd or the routing socket could not be opened.
    pub async fn new(settings: Settings) -> io::Result<Self> {
        let store = Store::open()?;
        let physical = read_physical(&store, &[]).await.unwrap_or_else(|error| {
            tracing::warn!(%error, "reading the network failed");
            Snapshot::default()
        });
        let shared = Arc::new(Shared {
            settings,
            store,
            network: AsyncMutex::default(),
            path: watch::Sender::new(physical.path()),
            physical: Mutex::new(physical),
            overlay: OverlaySlot::default(),
            owners: owners::owners(),
            adapter: Mutex::new(None),
            adapter_resolvers: Mutex::default(),
            preferred: PreferredAdapters::default(),
            steps: OnceLock::new(),
        });
        let notices = notices::listen()?;
        let watch = tokio::spawn(follow(Arc::downgrade(&shared), notices));
        Ok(Self { shared, watch })
    }

    /// Reports each route and DNS change to `steps`: every route is a run of `route(8)`, so on a
    /// busy Mac they are most of a start.
    #[must_use]
    pub fn with_steps(self, steps: Steps) -> Self {
        // Set once, before the platform is shared.
        let _ = self.shared.steps.set(steps);
        self
    }

    /// Sets the WireGuard utun that pinned services' sockets are bound to, or `None` when
    /// WireGuard is down: pinned flows are then reset. No route is installed for them: the
    /// bound socket is expected to reach the address through the utun's own routes, which the
    /// M0.4 spike did not measure on macOS (it had no macOS VM). If the scoped lookup finds none,
    /// the bound connect black-holes and a scoped `/32` route on the utun is the fix.
    pub fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        if self.shared.overlay.set(interface.clone()) {
            tracing::debug!(?interface, "the pinned services' interface changed");
        }
    }

    /// Keeps the direct sockets on the interface with `index`, which the agent's adapter rules
    /// chose, or on the physical path again for `None`; the router then asks that interface's
    /// DNS servers. Sockets already open keep their interface.
    pub fn set_adapter(&self, index: Option<u32>) {
        let index = index.and_then(NonZeroU32::new);
        let previous = std::mem::replace(&mut *lock(&self.shared.adapter), index);
        if previous == index {
            return;
        }
        tracing::debug!(?index, "the direct sockets' adapter changed");
        lock(&self.shared.adapter_resolvers).clear();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let shared = Arc::clone(&self.shared);
            runtime.spawn(async move { shared.read_adapter_resolvers().await });
        }
    }
}

impl Drop for TunPlatform {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

/// The DNS servers of the interface with `index`, as configd has them; `None` when they cannot be
/// read.
async fn resolvers_of(index: NonZeroU32) -> Option<Vec<SocketAddr>> {
    spawn_blocking(move || {
        let name = interface_name(index)?;
        adapters::dns_of_interface(&name)
    })
    .await
    .map_err(io::Error::other)
    .and_then(|read| read)
    .inspect_err(|error| tracing::debug!(%error, %index, "reading an adapter's DNS failed"))
    .ok()
}

/// Keeps `socket` on the interface with `index`, whatever the routes say.
fn bind_interface(socket: &Socket, domain: Domain, index: Option<NonZeroU32>) -> io::Result<()> {
    if domain == Domain::IPV6 {
        socket.bind_device_by_index_v6(index)
    } else {
        socket.bind_device_by_index_v4(index)
    }
}

/// Reads the network again after each settled notice, and at every [`POLL`].
async fn follow(seen: Weak<Shared>, mut notices: mpsc::Receiver<()>) {
    let mut listening = true;
    loop {
        tokio::select! {
            more = notices.recv(), if listening => {
                if more.is_some() {
                    sleep(SETTLE).await;
                    while notices.try_recv().is_ok() {}
                } else {
                    tracing::warn!("the routing socket stopped; polling only");
                    listening = false;
                }
            }
            () = sleep(POLL) => {}
        }
        let Some(shared) = seen.upgrade() else {
            return;
        };
        shared.network_changed().await;
    }
}

/// The physical paths, skipping `ours`, and the physical resolvers.
async fn read_physical(store: &Store, ours: &[String]) -> io::Result<Snapshot> {
    let ours = ours.to_vec();
    let (v4, v6) = spawn_blocking(move || {
        let ours: Vec<&str> = ours.iter().map(String::as_str).collect();
        (physical_path("inet", &ours), physical_path("inet6", &ours))
    })
    .await
    .map_err(io::Error::other)?;
    let resolvers = store
        .resolvers()
        .await?
        .into_iter()
        .filter(|server| server.ip() != IpAddr::V4(TUN.resolver))
        .collect();
    let (v4, mut scoped) = v4?;
    let (v6, scoped_v6) = v6.unwrap_or_else(|error| {
        tracing::debug!(%error, "reading the IPv6 routes failed");
        (None, Vec::new())
    });
    scoped.extend(scoped_v6);
    Ok(Snapshot {
        v4,
        v6,
        resolvers,
        scoped,
    })
}

/// One family's physical path, and the scoped defaults its table holds.
fn physical_path(family: &str, ours: &[&str]) -> io::Result<(Option<Path>, Vec<Route>)> {
    let output = sys::run("netstat", &["-rn", "-f", family])?;
    let scoped = bsd_routes::scoped_defaults(&output);
    let Some((gateway, interface)) = bsd_routes::physical_default(&output, ours) else {
        return Ok((None, scoped));
    };
    let index = sys::interface_index(&interface)?;
    let path = Path {
        interface,
        index,
        gateway,
    };
    Ok((Some(path), scoped))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn step(&self, step: &'static str) {
        if let Some(steps) = self.steps.get() {
            steps.done(step);
        }
    }

    async fn read_physical(&self, applied: &Applied) -> io::Result<Snapshot> {
        read_physical(&self.store, applied.tun.as_slice()).await
    }

    /// Keeps `found` as the physical network, and tells the agent when its paths moved.
    fn store_physical(&self, found: Snapshot) {
        let path = found.path();
        *lock(&self.physical) = found;
        self.path.send_if_modified(|current| {
            let changed = *current != path;
            *current = path;
            changed
        });
    }

    /// Reads the chosen adapter's DNS servers, and keeps them while it is still the one chosen;
    /// then those of the adapters that applications prefer.
    async fn read_adapter_resolvers(&self) {
        let chosen = *lock(&self.adapter);
        if let Some(index) = chosen
            && let Some(servers) = resolvers_of(index).await
            && *lock(&self.adapter) == Some(index)
        {
            *lock(&self.adapter_resolvers) = servers;
        }
        for index in self.preferred.indexes() {
            if let Some(kept) = NonZeroU32::new(index)
                && let Some(servers) = resolvers_of(kept).await
            {
                self.preferred.store(index, servers);
            }
        }
    }

    /// The DNS servers the router asks: the chosen adapter's, else the physical path's.
    fn resolvers(&self) -> Vec<SocketAddr> {
        let chosen = lock(&self.adapter_resolvers).clone();
        if chosen.is_empty() {
            lock(&self.physical).resolvers.clone()
        } else {
            chosen
        }
    }

    /// Follows the physical network: excluded routes move to its new path, and a scoped default
    /// macOS dropped is added again.
    async fn network_changed(&self) {
        self.read_adapter_resolvers().await;
        let mut applied = self.network.lock().await;
        let found = match self.read_physical(&applied).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(%error, "reading the network failed");
                return;
            }
        };
        let moved = !lock(&self.physical).same_network(&found);
        let lost = found.lost_scoped(&applied);
        if !moved && lost.is_empty() {
            return;
        }
        if moved {
            tracing::info!(
                v4 = ?found.v4.as_ref().map(|path| &path.interface),
                v6 = ?found.v6.as_ref().map(|path| &path.interface),
                resolvers = found.resolvers.len(),
                "the physical network changed"
            );
        }
        for route in &lost {
            tracing::warn!(%route, "a scoped default was gone; adding it again");
        }
        self.store_physical(found);
        if let Some(wanted) = applied.wanted.clone()
            && let Err(error) = self.route(&mut applied, &wanted).await
        {
            tracing::warn!(%error, "following the network change failed");
        }
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        let mut applied = self.network.lock().await;
        // Read again now: a notice may not have settled yet.
        self.store_physical(self.read_physical(&applied).await?);
        self.step("network read");
        self.route(&mut applied, wanted).await?;
        applied.wanted = Some(wanted.clone());
        let captured = captured(wanted);
        if applied.captured != captured {
            self.store.capture(captured.clone(), TUN.resolver).await?;
            applied.captured = captured;
            self.step("DNS set");
        }
        Ok(())
    }

    /// Makes the routes what `wanted` needs on the physical paths of now.
    async fn route(&self, applied: &mut Applied, wanted: &NetworkConfig) -> io::Result<()> {
        let Some(tun) = applied.tun.clone() else {
            return Err(io::Error::other("the TUN is not open"));
        };
        let physical = lock(&self.physical).clone();
        // One macOS dropped is no longer ours to keep, so it is added again below.
        applied
            .routes
            .retain(|route| !route.is_scoped_default() || physical.scoped.contains(route));
        let mut config = wanted.clone();
        if wanted.dns == DnsCapture::All {
            let resolvers: Vec<IpAddr> = physical.resolvers.iter().map(SocketAddr::ip).collect();
            config.tun_routes.extend(bsd_routes::resolver_hosts(
                &resolvers,
                physical.v4.as_ref(),
                physical.v6.as_ref(),
            ));
        }
        let desired = bsd_routes::wanted(&config, &tun, physical.v4.as_ref(), physical.v6.as_ref());
        // macOS must not hold a route the state file does not know of.
        let both: Vec<&Route> = applied
            .routes
            .iter()
            .chain(
                desired
                    .iter()
                    .filter(|route| !applied.routes.contains(route)),
            )
            .collect();
        self.save(&both)?;
        let mut left = Vec::new();
        for route in applied.routes.drain(..) {
            if desired.contains(&route) {
                left.push(route);
            } else if let Err(error) = delete_route(route.clone()).await {
                tracing::warn!(%error, %route, "removing a route failed");
                // Kept, so that `clear` and the sweep try again.
                left.push(route);
            }
        }
        applied.routes = left;
        for route in desired {
            if applied.routes.contains(&route) {
                continue;
            }
            match add_route(route.clone()).await {
                Ok(()) => {
                    applied.routes.push(route);
                    self.step("route added");
                }
                // The system's own scoped default serves as well, and is not ours to remove.
                Err(error) if route.is_scoped_default() && exists(&error) => {
                    tracing::debug!(%route, "a scoped default is there already");
                }
                Err(error) => {
                    self.save(&applied.routes.iter().collect::<Vec<_>>())?;
                    return Err(error);
                }
            }
        }
        self.save(&applied.routes.iter().collect::<Vec<_>>())
    }

    async fn clear(&self) -> io::Result<()> {
        let mut applied = self.network.lock().await;
        applied.wanted = None;
        let mut failure = None;
        for route in std::mem::take(&mut applied.routes).into_iter().rev() {
            if let Err(error) = delete_route(route.clone()).await {
                tracing::warn!(%error, %route, "removing a route failed");
                applied.routes.push(route);
                failure = Some(error);
            }
        }
        if applied.captured != Captured::default() {
            match self.store.capture(Captured::default(), TUN.resolver).await {
                Ok(()) => applied.captured = Captured::default(),
                Err(error) => failure = Some(error),
            }
        }
        if failure.is_none() {
            self.remove_state()?;
        }
        failure.map_or(Ok(()), Err)
    }

    /// Removes the routes a crashed run left, as its state file lists them. The utun and the
    /// routes into it went with that process, and configd removed its DNS key.
    async fn sweep(&self) -> io::Result<()> {
        let left: Vec<Route> = match fs::read_to_string(&self.settings.state_file) {
            Ok(text) => text.lines().filter_map(Route::parse).collect(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error),
        };
        for route in left.into_iter().rev() {
            match delete_route(route.clone()).await {
                Ok(()) => tracing::info!(%route, "swept a route"),
                Err(error) => tracing::warn!(%error, %route, "sweeping a route failed"),
            }
        }
        self.remove_state()
    }

    fn save(&self, routes: &[&Route]) -> io::Result<()> {
        let lines: String = routes
            .iter()
            .map(|route| route.state_line() + "\n")
            .collect();
        if let Some(dir) = self.settings.state_file.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&self.settings.state_file, lines)
    }

    fn remove_state(&self) -> io::Result<()> {
        match fs::remove_file(&self.settings.state_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The names configd is to send to the router for `wanted`.
fn captured(wanted: &NetworkConfig) -> Captured {
    let searched = wanted.peer_names.then_some(PEER_ZONE);
    let names = match &wanted.dns {
        DnsCapture::Names(names) => names
            .iter()
            .filter(|name| Some(name.as_str()) != searched)
            .cloned()
            .collect(),
        // An empty match domain makes the key the resolver for every name.
        DnsCapture::All => vec![String::new()],
        DnsCapture::None => Vec::new(),
    };
    Captured { names, searched }
}

async fn add_route(route: Route) -> io::Result<()> {
    run_route("add", route).await
}

/// A route that is gone already is no error, nor is one into a utun that is closed, which took
/// its routes with it.
pub(super) async fn delete_route(route: Route) -> io::Result<()> {
    if let Via::Interface(name) = &route.via
        && sys::interface_index(name).is_err()
    {
        return Ok(());
    }
    match run_route("delete", route).await {
        Err(error) if error.to_string().contains("not in table") => Ok(()),
        done => done,
    }
}

pub(super) async fn run_route(action: &'static str, route: Route) -> io::Result<()> {
    spawn_blocking(move || {
        let args = route.args();
        let mut command = vec!["-n", action];
        command.extend(args.iter().map(String::as_str));
        sys::run("route", &command).map(drop)
    })
    .await
    .map_err(io::Error::other)?
}

pub(super) fn exists(error: &io::Error) -> bool {
    error.to_string().contains("File exists")
}

fn open_tun(tun: &TunConfig) -> io::Result<TunDevice> {
    let device = DeviceBuilder::new()
        .ipv4(tun.address, tun.prefix_len, Some(tun.resolver))
        .ipv6(IPV6_ADDRESS, IPV6_PREFIX_LEN)
        .mtu(tun.mtu)
        .associate_route(false)
        .build_sync()?;
    device.set_nonblocking(true)?;
    let name = device.name()?;
    Ok(TunDevice {
        device,
        event: Arc::new(InterruptEvent::new()?),
        name,
    })
}

impl Platform for TunPlatform {
    type Device = TunDevice;

    async fn open(&self, tun: &TunConfig) -> io::Result<TunDevice> {
        let tun = *tun;
        let device = spawn_blocking(move || open_tun(&tun))
            .await
            .map_err(io::Error::other)??;
        tracing::info!(utun = %device.name, "the router's utun is open");
        self.shared.network.lock().await.tun = Some(device.name.clone());
        Ok(device)
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        self.shared.configure(wanted).await
    }

    async fn clear(&self) -> io::Result<()> {
        self.shared.clear().await
    }

    async fn sweep(&self) -> io::Result<()> {
        self.shared.sweep().await
    }

    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        if let Some(index) = *lock(&self.shared.adapter) {
            return bind_interface(socket, domain, Some(index));
        }
        let physical = lock(&self.shared.physical);
        let path = if domain == Domain::IPV6 {
            physical.v6.as_ref().or(physical.v4.as_ref())
        } else {
            physical.v4.as_ref()
        };
        let index = path
            .ok_or_else(|| io::Error::from(io::ErrorKind::NetworkUnreachable))?
            .index;
        drop(physical);
        bind_interface(socket, domain, NonZeroU32::new(index))
    }

    fn bind_to(&self, socket: &Socket, domain: Domain, adapter: u32) -> io::Result<()> {
        // Index 0 would take the binding away.
        let index = NonZeroU32::new(adapter).ok_or(io::ErrorKind::InvalidInput)?;
        bind_interface(socket, domain, Some(index))
    }

    fn prefer_adapters(&self, adapters: &[u32]) {
        if self.shared.preferred.set(adapters)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let shared = Arc::clone(&self.shared);
            runtime.spawn(async move { shared.read_adapter_resolvers().await });
        }
    }

    fn resolvers_of(&self, adapter: u32) -> Vec<SocketAddr> {
        self.shared.preferred.resolvers(adapter)
    }

    fn bind_overlay(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        let index = self.shared.overlay.index_for(domain)?;
        socket.bind_device_by_index_v4(Some(index))
    }

    fn owners(&self) -> &dyn FlowOwners {
        &self.shared.owners
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.shared.resolvers()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.shared.path.subscribe()
    }
}

/// The open utun. Closing it removes it and the routes into it.
pub struct TunDevice {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    name: String,
}

// No Debug: tun-rs' types have none.
impl fmt::Debug for TunDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TunDevice")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PacketIo for TunDevice {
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
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    || error.raw_os_error() == Some(NO_BUFFER_SPACE) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        match self.device.wait_readable_intr_timeout(&self.event, timeout) {
            Ok(()) => Ok(()),
            // The event stays set until reset. Resetting before the stack checks its channels
            // keeps any wake that lands after this point.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => self.event.reset(),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Device for TunDevice {
    fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(Waker(Arc::clone(&self.event)))
    }
}

struct Waker(Arc<InterruptEvent>);

impl Wake for Waker {
    fn wake(&self) {
        if let Err(error) = self.0.trigger() {
            tracing::warn!(%error, "waking the stack failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_route_errors_are_told_apart() {
        assert!(exists(&io::Error::other(
            "route -n add: add net default: gateway 10.0.0.1: File exists"
        )));
        assert!(!exists(&io::Error::other("route: bad address")));
    }

    #[test]
    fn test_only_the_peers_zone_is_searched() {
        let captured = |dns, peer_names| {
            captured(&NetworkConfig {
                tun_routes: Vec::new(),
                excluded_routes: Vec::new(),
                dns,
                peer_names,
                overlay_routes: Vec::new(),
                app_marks: Default::default(),
            })
        };
        let rule = "always.example".to_owned();
        let both = DnsCapture::Names(vec![rule.clone(), PEER_ZONE.to_owned()]);

        let with_names = captured(both, true);
        assert_eq!(with_names.names, ["always.example"]);
        assert_eq!(with_names.searched, Some(PEER_ZONE));
        let all = captured(DnsCapture::All, true);
        assert_eq!(all.names, [""]);
        assert_eq!(all.searched, Some(PEER_ZONE));
        let without = captured(DnsCapture::Names(vec![rule.clone()]), false);
        assert_eq!((without.names, without.searched), (vec![rule], None));
        assert_eq!(captured(DnsCapture::None, false), Captured::default());
    }
}

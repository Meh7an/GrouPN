//! The router's `Platform` on Windows: a wintun adapter, routes through IP Helper, NRPT rules for
//! DNS, and sockets kept on the physical interface by `IP_UNICAST_IF`. The keeper holds the
//! adapter, so a hand-over leaves it with its address, routes and rules for the next run.

use std::{
    fmt, fs, io,
    net::{IpAddr, SocketAddr},
    os::windows::io::AsRawSocket,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use keeper::Adapter as Kept;
use router::{
    Device, DnsCapture, FlowOwners, NetworkConfig, PacketIo, PathLink, PhysicalPath, Platform, TUN,
    TunConfig, Wake,
    socket2::{Domain, Socket},
};
use shared::peer_names::PEER_ZONE;
use tokio::{sync::watch, task::spawn_blocking};
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};
use windows_sys::Win32::Networking::WinSock::{
    IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, SOCKET, setsockopt,
};

use super::{
    Keeper,
    network::{self, AdapterSetup, Family, Snapshot, Watch},
    registry,
};
use crate::{
    app_owners::{IpHelper, Owners, ProcessApi},
    nrpt,
    overlay::{OverlayInterface, OverlaySlot, unicast_if_value},
    preferred::PreferredAdapters,
    routes::{self, Route},
    search_list::{self, Record},
};

/// The TUN's IPv6 address (RFC 4193), so IPv6 routes can enter the TUN; the router rejects them.
const IPV6_ADDRESS: &str = "fd5e:9a3c:71d4::1";
const IPV6_PREFIX_LEN: u8 = 126;

/// Where the platform finds its driver and keeps its state.
#[derive(Debug, Clone)]
pub struct Settings {
    /// `wintun.dll`, loaded by this path only.
    pub wintun: PathBuf,
    /// The file that lists the routes in place, for the sweep after a crash and for the next run
    /// after a hand-over.
    pub state_file: PathBuf,
    /// Holds the adapter across this process' restarts; without one the adapter goes with it.
    pub keeper: Option<Arc<Keeper>>,
}

/// The router's TUN, routes and DNS on Windows.
#[derive(Debug)]
pub struct TunPlatform {
    shared: Arc<Shared>,
    _watch: Watch,
}

#[derive(Debug)]
struct Shared {
    settings: Settings,
    network: Mutex<Applied>,
    physical: Mutex<Snapshot>,
    /// The paths of `physical`, for the agent.
    path: watch::Sender<PhysicalPath>,
    /// The LUID of the adapter the last run handed over, until this run opens or clears it.
    claimed: Mutex<Option<u64>>,
    /// Set once this run hands the adapter over, so closing the TUN leaves it with the keeper.
    handing_over: Arc<AtomicBool>,
    /// The WireGuard adapter pinned services are bound to, and routed on.
    overlay: OverlaySlot,
    /// Finds the process behind a flow's socket, for the per-app rules.
    owners: Owners<IpHelper, ProcessApi>,
    /// The adapter the agent chose for direct traffic, by interface index, which the direct
    /// sockets are bound to in place of the physical path's; `None` leaves them on the physical
    /// path.
    adapter: Mutex<Option<u32>>,
    /// The chosen adapter's own DNS servers, which the router asks while its direct sockets are
    /// bound there: the physical path's may not answer from another adapter. Empty while none is
    /// chosen, before they are read, or when it has none.
    adapter_resolvers: Mutex<Vec<SocketAddr>>,
    /// The adapters that applications prefer, with their DNS servers.
    preferred: PreferredAdapters,
}

/// What is set in Windows now.
#[derive(Debug, Default)]
struct Applied {
    /// The TUN's LUID, while one is open.
    tun: Option<u64>,
    wanted: Option<NetworkConfig>,
    routes: Vec<Route>,
    dns: bool,
}

impl TunPlatform {
    /// Reads the physical network and starts following its changes.
    ///
    /// # Errors
    /// Returns why the watcher could not start.
    pub fn new(settings: Settings) -> io::Result<Self> {
        let physical = read_physical().unwrap_or_default();
        let shared = Arc::new(Shared {
            settings,
            network: Mutex::default(),
            path: watch::Sender::new(physical_path(&physical)),
            physical: Mutex::new(physical),
            claimed: Mutex::new(None),
            handing_over: Arc::new(AtomicBool::new(false)),
            overlay: OverlaySlot::default(),
            owners: Owners::new(IpHelper::new(), ProcessApi),
            adapter: Mutex::new(None),
            adapter_resolvers: Mutex::default(),
            preferred: PreferredAdapters::default(),
        });
        let seen = Arc::downgrade(&shared);
        let watch = Watch::start(move || {
            if let Some(shared) = Weak::upgrade(&seen) {
                shared.network_changed();
            }
        })?;
        Ok(Self {
            shared,
            _watch: watch,
        })
    }

    /// Sets the WireGuard adapter that pinned services' sockets are bound to and routed on, or
    /// `None` when WireGuard is down: pinned flows are then reset, and their routes removed.
    /// Windows fails a socket bound to an adapter that has no route to its destination, so each
    /// pinned address's `/32` is installed on this adapter at metric 9000 from the router's
    /// [`NetworkConfig::overlay_routes`]. This blocks while Windows changes them, so call it
    /// from a blocking task.
    pub fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        if self.shared.overlay.set(interface) {
            self.shared.overlay_changed();
        }
    }

    /// Keeps the direct sockets on the adapter with interface `index`, which the agent's adapter
    /// rules chose, or on the physical path again for `None`; the router then asks that adapter's
    /// DNS servers. Sockets already open keep their adapter.
    pub fn set_adapter(&self, index: Option<u32>) {
        let previous = std::mem::replace(&mut *lock(&self.shared.adapter), index);
        if previous == index {
            return;
        }
        tracing::debug!(?index, "the direct sockets' adapter changed");
        lock(&self.shared.adapter_resolvers).clear();
        if index.is_some() {
            self.read_resolvers();
        }
    }

    /// Reads the DNS servers of the adapters in use, off the runtime's threads.
    fn read_resolvers(&self) {
        let shared = Arc::clone(&self.shared);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(move || shared.read_adapter_resolvers())),
            Err(_) => shared.read_adapter_resolvers(),
        }
    }

    /// Runs `work` on the blocking pool, since Windows may take its time.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Shared) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let shared = Arc::clone(&self.shared);
        spawn_blocking(move || work(&shared))
            .await
            .map_err(io::Error::other)?
    }
}

fn read_physical() -> io::Result<Snapshot> {
    network::snapshot(IpAddr::V4(TUN.resolver))
}

/// The default routes of `snapshot`; Windows routes name an interface by its index only.
fn physical_path(snapshot: &Snapshot) -> PhysicalPath {
    let link = |path: &routes::Path| PathLink {
        name: format!("interface {}", path.index),
        index: path.index,
        gateway: path.gateway,
    };
    PhysicalPath {
        v4: snapshot.v4.as_ref().map(link),
        v6: snapshot.v6.as_ref().map(link),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Keeps `found` as the physical network, and tells the agent when its paths moved.
    fn store_physical(&self, found: Snapshot) {
        let path = physical_path(&found);
        *lock(&self.physical) = found;
        self.path.send_if_modified(|current| {
            let changed = *current != path;
            *current = path;
            changed
        });
    }

    /// Reads the chosen adapter's DNS servers, and keeps them while it is still the one chosen;
    /// then those of the adapters that applications prefer.
    fn read_adapter_resolvers(&self) {
        let read = |index| {
            network::dns_of_index(index, IpAddr::V4(TUN.resolver))
                .inspect_err(
                    |error| tracing::debug!(%error, index, "reading an adapter's DNS failed"),
                )
                .ok()
        };
        let chosen = *lock(&self.adapter);
        if let Some(index) = chosen
            && let Some(servers) = read(index)
            && *lock(&self.adapter) == Some(index)
        {
            *lock(&self.adapter_resolvers) = servers;
        }
        for index in self.preferred.indexes() {
            if let Some(servers) = read(index) {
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

    /// Follows the physical network: excluded routes move to its new path.
    fn network_changed(&self) {
        self.read_adapter_resolvers();
        let found = match read_physical() {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(%error, "reading the network failed");
                return;
            }
        };
        let mut applied = lock(&self.network);
        // An adapter's suffix may change where nothing else does.
        if applied.wanted.as_ref().is_some_and(|now| now.peer_names)
            && let Err(error) = self.search_zone(true)
        {
            tracing::warn!(%error, "following the network's DNS suffix failed");
        }
        if *lock(&self.physical) == found {
            return;
        }
        tracing::info!(
            v4 = ?found.v4.as_ref().map(|path| path.index),
            v6 = ?found.v6.as_ref().map(|path| path.index),
            resolvers = found.resolvers.len(),
            "the physical network changed"
        );
        self.store_physical(found);
        if let Some(wanted) = applied.wanted.clone()
            && let Err(error) = self.route(&mut applied, &wanted)
        {
            tracing::warn!(%error, "following the network change failed");
        }
    }

    /// Moves the pinned addresses' routes to the adapter now set.
    fn overlay_changed(&self) {
        let mut applied = lock(&self.network);
        if let Some(wanted) = applied.wanted.clone()
            && let Err(error) = self.route(&mut applied, &wanted)
        {
            tracing::warn!(%error, "moving the pinned services' routes failed");
        }
    }

    /// The LUID of the WireGuard adapter, when one is set and Windows still knows it.
    fn overlay_luid(&self) -> Option<u64> {
        let interface = self.overlay.get()?;
        match network::luid_of_index(interface.index) {
            Ok(luid) => Some(luid),
            Err(error) => {
                tracing::warn!(%error, name = %interface.name, "the WireGuard adapter is gone");
                None
            }
        }
    }

    fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        let mut applied = lock(&self.network);
        // Read again now: the watcher may not have settled yet.
        self.store_physical(read_physical()?);
        self.route(&mut applied, wanted)?;
        applied.wanted = Some(wanted.clone());
        let rules = nrpt::rules(&wanted.dns);
        if wanted.dns == DnsCapture::None {
            if applied.dns {
                registry::clear_rules()?;
                applied.dns = false;
            }
        } else {
            if registry::group_policy_rules() {
                tracing::warn!("Group Policy has name resolution rules, so Windows ignores ours");
            }
            applied.dns = true;
            registry::set_rules(&rules, TUN.resolver)?;
        }
        // Without it the names still work with the zone behind them.
        if let Err(error) = self.search_zone(wanted.peer_names) {
            tracing::warn!(%error, "setting Windows' DNS search list failed");
        }
        Ok(())
    }

    /// Puts the zone of the peers' names first in Windows' search list, with the suffixes of the
    /// adapters as they are now behind it, or gives the user's own list back. Called with the
    /// network's lock held.
    fn search_zone(&self, wanted: bool) -> io::Result<()> {
        let current = registry::search_list()?;
        let record = self.search_record()?;
        let users = search_list::users_list(PEER_ZONE, &current, record.as_ref());
        if !wanted {
            if users != current {
                registry::set_search_list(&users)?;
            }
            return remove_file(&self.search_file());
        }
        let suffixes = network::suffixes(registry::primary_suffix()?)?;
        let set = search_list::with_zone(PEER_ZONE, &users, &suffixes);
        let record = Some(Record {
            users,
            set: set.clone(),
        })
        .filter(|new| Some(new) != record.as_ref());
        // Windows must not hold a list whose file does not say what was there before.
        if let Some(record) = record {
            fs::write(self.search_file(), record.to_text())?;
        }
        if set != current {
            if registry::group_policy_search_list() {
                tracing::warn!("Group Policy has a DNS search list, so Windows ignores ours");
            }
            registry::set_search_list(&set)?;
        }
        Ok(())
    }

    /// Where the user's own search list is kept while the zone is in Windows'.
    fn search_file(&self) -> PathBuf {
        self.settings.state_file.with_file_name("search-list")
    }

    fn search_record(&self) -> io::Result<Option<Record>> {
        match fs::read_to_string(self.search_file()) {
            Ok(text) => Ok(Record::parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Makes the routes what `wanted` needs on the physical paths of now.
    fn route(&self, applied: &mut Applied, wanted: &NetworkConfig) -> io::Result<()> {
        let tun = applied
            .tun
            .ok_or_else(|| io::Error::other("the TUN is not open"))?;
        let physical = lock(&self.physical).clone();
        let overlay = if wanted.overlay_routes.is_empty() {
            None
        } else {
            self.overlay_luid()
        };
        let desired = routes::wanted(
            wanted,
            tun,
            physical.v4.as_ref(),
            physical.v6.as_ref(),
            overlay,
        );
        // Windows must not hold a route the state file does not know of.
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
            } else if let Err(error) = network::remove_route(&route) {
                tracing::warn!(%error, %route, "removing a route failed");
                // Kept, so that `clear` and the sweep try again.
                left.push(route);
            }
        }
        applied.routes = left;
        for route in desired {
            if !applied.routes.contains(&route) && network::add_route(&route)? {
                applied.routes.push(route);
            }
        }
        self.save(&applied.routes.iter().collect::<Vec<_>>())
    }

    fn clear(&self) -> io::Result<()> {
        let mut applied = lock(&self.network);
        applied.wanted = None;
        let mut failure = None;
        for route in applied.routes.drain(..).rev() {
            if let Err(error) = network::remove_route(&route) {
                tracing::warn!(%error, %route, "removing a route failed");
                failure = Some(error);
            }
        }
        if let Err(error) = registry::clear_rules() {
            failure = Some(error);
        } else {
            applied.dns = false;
        }
        if let Err(error) = self.search_zone(false) {
            failure = Some(error);
        }
        // A handed-over adapter this run never opened; an open one goes when its TUN closes.
        if lock(&self.claimed).take().is_some()
            && let Err(error) = self.release()
        {
            failure = Some(error);
        }
        if failure.is_none() {
            self.remove_state()?;
        }
        failure.map_or(Ok(()), Err)
    }

    /// Takes over the adapter the last run handed over to the keeper, with the routes the state
    /// file lists and the name rules, or sweeps when none was handed over.
    fn resume(&self) -> io::Result<bool> {
        let Some(keeper) = &self.settings.keeper else {
            self.sweep()?;
            return Ok(false);
        };
        let Some(luid) = keeper.claim(Kept::Router)? else {
            self.sweep()?;
            return Ok(false);
        };
        let routes = self.saved_routes()?;
        tracing::info!(
            routes = routes.len(),
            "took over the TUN the last run handed over"
        );
        let mut applied = lock(&self.network);
        applied.routes = routes;
        applied.dns = true;
        drop(applied);
        *lock(&self.claimed) = Some(luid);
        Ok(true)
    }

    /// Leaves the adapter with the keeper, and its routes and name rules in place; the state
    /// file lists the routes for the next run, or for the sweep without one. Without a keeper the
    /// adapter goes with this process, so everything is cleared.
    fn hand_over(&self) -> io::Result<()> {
        let Some(keeper) = &self.settings.keeper else {
            return self.clear();
        };
        self.handing_over.store(true, Ordering::Release);
        let mut applied = lock(&self.network);
        applied.wanted = None;
        self.save(&applied.routes.iter().collect::<Vec<_>>())?;
        let routes = applied.routes.len();
        drop(applied);
        let kept = keeper.keep(Kept::Router)?;
        tracing::info!(
            routes,
            kept,
            "left the TUN's routes and DNS for the next run"
        );
        Ok(())
    }

    /// Has the keeper remove its adapter; without a keeper there is none outside this process.
    fn release(&self) -> io::Result<()> {
        match &self.settings.keeper {
            Some(keeper) => keeper.remove(Kept::Router),
            None => Ok(()),
        }
    }

    /// Removes what a crashed run left: its routes, its name rules and the keeper's adapter.
    fn sweep(&self) -> io::Result<()> {
        for route in &self.saved_routes()? {
            match network::remove_route(route) {
                Ok(()) => tracing::info!(%route, "swept a route"),
                Err(error) => tracing::warn!(%error, %route, "sweeping a route failed"),
            }
        }
        if registry::clear_rules()? {
            tracing::info!("swept the name resolution rules");
        }
        self.search_zone(false)?;
        self.release()?;
        self.remove_state()
    }

    /// The routes the state file lists; none without one.
    fn saved_routes(&self) -> io::Result<Vec<Route>> {
        match fs::read_to_string(&self.settings.state_file) {
            Ok(text) => Ok(text.lines().filter_map(Route::parse).collect()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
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
        remove_file(&self.settings.state_file)
    }

    /// Opens the TUN: the adapter the last run handed over as it is, else a new one, from the
    /// keeper when there is one.
    fn open(&self, tun: &TunConfig) -> io::Result<TunDevice> {
        let release = self.settings.keeper.as_ref().map(|keeper| Release {
            keeper: Arc::clone(keeper),
            handing_over: Arc::clone(&self.handing_over),
        });
        let claimed = lock(&self.claimed).take();
        let (device, expected) = match (&self.settings.keeper, claimed) {
            (Some(_), Some(luid)) => (open_adapter(&self.settings.wintun, None)?, Some(luid)),
            (Some(keeper), None) => {
                let made = keeper.make(Kept::Router)?;
                // From here on a failure removes the keeper's adapter as `release` drops.
                let device = open_adapter(&self.settings.wintun, Some(tun))?;
                (device, Some(made.luid))
            }
            (None, _) => (open_adapter(&self.settings.wintun, Some(tun))?, None),
        };
        let luid = network::luid_of_index(device.if_index()?)?;
        if expected.is_some_and(|expected| expected != luid) {
            return Err(io::Error::other(
                "the TUN opened by name is not the keeper's adapter",
            ));
        }
        for family in [Family::V4, Family::V6] {
            network::set_up_interface(AdapterSetup {
                luid,
                family,
                mtu: None,
            })?;
        }
        let mut applied = lock(&self.network);
        applied.tun = Some(luid);
        Ok(TunDevice {
            device,
            event: Arc::new(InterruptEvent::new()?),
            _release: release,
        })
    }
}

/// Removes the file at `path`; one that is gone already is no error.
fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Opens the wintun adapter by its name, creating it when it is missing. `tun` sets its MTU and
/// addresses; `None` opens a kept adapter as it is.
fn open_adapter(wintun: &Path, tun: Option<&TunConfig>) -> io::Result<SyncDevice> {
    let wintun = wintun
        .to_str()
        .ok_or_else(|| io::Error::other("the path of wintun.dll is not valid UTF-8"))?;
    let builder = DeviceBuilder::new()
        .name(Kept::Router.name())
        .description(Kept::Router.name())
        .device_guid(Kept::Router.guid())
        .wintun_file(wintun.to_owned());
    let builder = match tun {
        Some(tun) => builder
            .mtu(tun.mtu)
            // No destination: tun-rs turns one into a default route.
            .ipv4(tun.address, tun.prefix_len, None)
            .ipv6(IPV6_ADDRESS, IPV6_PREFIX_LEN),
        None => builder,
    };
    builder.enable(true).build_sync()
}

/// Has the keeper remove its adapter once this run's TUN on it closes, unless it is being handed
/// over.
struct Release {
    keeper: Arc<Keeper>,
    handing_over: Arc<AtomicBool>,
}

impl Drop for Release {
    fn drop(&mut self) {
        if self.handing_over.load(Ordering::Acquire) {
            return;
        }
        if let Err(error) = self.keeper.remove(Kept::Router) {
            tracing::warn!(%error, "removing the TUN's adapter failed");
        }
    }
}

impl Platform for TunPlatform {
    type Device = TunDevice;

    async fn open(&self, tun: &TunConfig) -> io::Result<TunDevice> {
        let tun = *tun;
        self.blocking(move |shared| shared.open(&tun)).await
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        let wanted = wanted.clone();
        self.blocking(move |shared| shared.configure(&wanted)).await
    }

    async fn clear(&self) -> io::Result<()> {
        self.blocking(Shared::clear).await
    }

    async fn sweep(&self) -> io::Result<()> {
        self.blocking(Shared::sweep).await
    }

    async fn resume(&self) -> io::Result<bool> {
        self.blocking(Shared::resume).await
    }

    async fn hand_over(&self) -> io::Result<()> {
        self.blocking(Shared::hand_over).await
    }

    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        let v6 = domain == Domain::IPV6;
        if let Some(index) = *lock(&self.shared.adapter) {
            return bind_interface(socket, v6, index);
        }
        let physical = lock(&self.shared.physical);
        let path = if v6 {
            physical.v6.as_ref().or(physical.v4.as_ref())
        } else {
            physical.v4.as_ref()
        };
        let index = path
            .ok_or_else(|| io::Error::from(io::ErrorKind::NetworkUnreachable))?
            .index;
        drop(physical);
        bind_interface(socket, v6, index)
    }

    fn bind_to(&self, socket: &Socket, domain: Domain, adapter: u32) -> io::Result<()> {
        bind_interface(socket, domain == Domain::IPV6, adapter)
    }

    fn prefer_adapters(&self, adapters: &[u32]) {
        if self.shared.preferred.set(adapters) {
            self.read_resolvers();
        }
    }

    fn resolvers_of(&self, adapter: u32) -> Vec<SocketAddr> {
        self.shared.preferred.resolvers(adapter)
    }

    fn bind_overlay(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        let index = self.shared.overlay.index_for(domain)?;
        bind_interface(socket, false, index.get())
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

/// Keeps `socket` on the interface `index`, whatever the routes say: `IP_UNICAST_IF` (network
/// byte order) or `IPV6_UNICAST_IF` (host order). Windows then fails a connect to a destination
/// the interface has no route to.
///
/// # Errors
/// Returns why Windows refused the option.
pub fn bind_interface(socket: &Socket, v6: bool, index: u32) -> io::Result<()> {
    let value = unicast_if_value(v6, index);
    let (level, option) = if v6 {
        (IPPROTO_IPV6, IPV6_UNICAST_IF)
    } else {
        (IPPROTO_IP, IP_UNICAST_IF)
    };
    let socket = SOCKET::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
    let len = i32::try_from(size_of::<u32>()).map_err(io::Error::other)?;
    // SAFETY: `value` outlives the call and `len` is its size.
    let result = unsafe { setsockopt(socket, level, option, (&raw const value).cast(), len) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The open wintun adapter.
pub struct TunDevice {
    // Fields drop in order: the session on the adapter ends before the keeper is told.
    device: SyncDevice,
    event: Arc<InterruptEvent>,
    _release: Option<Release>,
}

// No Debug: tun-rs' types have none.
impl fmt::Debug for TunDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TunDevice").finish_non_exhaustive()
    }
}

impl PacketIo for TunDevice {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match self.device.try_recv(buf) {
            Ok(len) => Ok(Some(len)),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.device.send(packet).map(drop)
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
    use std::net::{Ipv4Addr, UdpSocket};

    use super::*;

    fn platform(dir: &str) -> TunPlatform {
        TunPlatform::new(Settings {
            wintun: PathBuf::from("wintun.dll"),
            state_file: std::env::temp_dir()
                .join(format!("groupn-{dir}-{}", std::process::id()))
                .join("routes"),
            keeper: None,
        })
        .unwrap()
    }

    #[test]
    fn test_physical_network_is_read_and_sockets_bind_to_it() {
        let platform = platform("bind");
        let Some(path) = lock(&platform.shared.physical).v4.clone() else {
            return;
        };
        assert!(path.gateway.is_some());
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let socket = Socket::from(socket);
        platform.bind(&socket, Domain::IPV4).unwrap();
        assert!(
            platform
                .resolvers()
                .iter()
                .all(|server| server.ip() != IpAddr::V4(TUN.resolver))
        );
    }

    #[test]
    fn test_routes_need_an_open_tun_and_leave_no_state_file() {
        let platform = platform("state");
        let wanted = NetworkConfig {
            tun_routes: vec!["198.18.0.0/16".parse().unwrap()],
            excluded_routes: Vec::new(),
            dns: DnsCapture::None,
            peer_names: false,
            overlay_routes: Vec::new(),
            app_marks: Default::default(),
        };
        let mut applied = lock(&platform.shared.network);
        assert!(platform.shared.route(&mut applied, &wanted).is_err());
        assert!(!platform.shared.settings.state_file.exists());
    }

    #[test]
    fn test_sweep_reads_the_state_file_and_removes_it() {
        let platform = platform("sweep");
        let shared = &platform.shared;
        // A documentation network on a LUID no interface has: nothing to remove.
        let route = Route {
            network: "192.0.2.0/24".parse().unwrap(),
            luid: u64::MAX,
            next_hop: None,
            metric: 0,
        };
        shared.save(&[&route]).unwrap();

        let left = fs::read_to_string(&shared.settings.state_file).unwrap();
        assert_eq!(Route::parse(left.trim()), Some(route));
        shared.remove_state().unwrap();
        shared.remove_state().unwrap();
        assert!(!shared.settings.state_file.exists());
        fs::remove_dir(shared.settings.state_file.parent().unwrap()).unwrap();
    }
}

//! The router's `Platform` on Linux: a TUN through tun-rs, routes over netlink in the main table,
//! split DNS through systemd-resolved on the TUN's link, and sockets kept on the physical link by
//! `SO_BINDTOIFINDEX` (all proven in M0.7). A pinned service's sockets are kept on the WireGuard
//! link the same way (M0.4), once the agent has named it with `set_overlay_interface`.
//!
//! Each TUN opened goes into systemd's file descriptor store too, so it outlives a restart of the
//! agent with its routes and DNS (M1.1); the next run takes it over instead of sweeping it. Where
//! SELinux keeps systemd from receiving it (Fedora's enforcing policy, M1.1), systemd drops the
//! message without telling the agent, and the next run opens a new TUN, as after a stop.

use std::{
    fmt, fs, io,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    os::fd::{AsFd, IntoRawFd},
    path::{Path as FsPath, PathBuf},
    process::Command,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::Duration,
};

use router::{
    AppGroup, Device, DnsCapture, FlowOwners, NetworkConfig, NoOwners, PacketIo, PathLink,
    PeerNaming, PhysicalPath, Platform, TUN, TunConfig, Wake,
    socket2::{Domain, Socket},
};
use tokio::{
    sync::{Mutex as AsyncMutex, watch},
    task::{JoinHandle, spawn_blocking},
    time::sleep,
};
use tun_rs::{DeviceBuilder, InterruptEvent, SyncDevice};

use super::{
    netlink::{Netlink, Notices},
    systemd, wireguard,
};
use crate::{
    app_rules::{
        AppRouting, CgroupOwners, SharedGroups, SockDiag, SysCgroups, SysCommands, Via, Want,
    },
    kernel_routes::{self, Candidate, Path, Route},
    overlay::{OverlayInterface, OverlaySlot},
    preferred::PreferredAdapters,
    resolved::{capture_commands, link_servers, resolv_conf_servers, usable},
};

/// The TUN's name; the kernel allows 15 bytes.
const LINK_NAME: &str = "groupn-router";
/// The TUN's IPv6 address (RFC 4193), so IPv6 routes can enter the TUN; the router rejects them.
const IPV6_ADDRESS: &str = "fd5e:9a3c:71d4::1";
const IPV6_PREFIX_LEN: u8 = 126;
/// How often the network is read again when no notice came: DNS servers change without one.
const POLL: Duration = Duration::from_secs(30);
/// A change comes as several notices; they are handled once, after they settle.
const SETTLE: Duration = Duration::from_millis(300);
/// Read when systemd-resolved does not answer.
const RESOLV_CONF: &str = "/etc/resolv.conf";
/// `rp_filter`'s strict mode.
const STRICT: u8 = 1;

/// Where the platform keeps its state.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The file that lists the routes in place, for the sweep after a crash.
    pub state_file: PathBuf,
    /// How systemd-resolved gets the peers' names answered: it asks the agent itself where it
    /// can, and its version decides that.
    pub peer_naming: PeerNaming,
}

/// The router's TUN, routes and DNS on Linux.
#[derive(Debug)]
pub struct TunPlatform {
    shared: Arc<Shared>,
    watch: JoinHandle<()>,
}

#[derive(Debug)]
struct Shared {
    settings: Settings,
    network: AsyncMutex<Applied>,
    physical: Mutex<Snapshot>,
    /// The paths of `physical`, for the agent.
    path: watch::Sender<PhysicalPath>,
    /// The TUN an earlier run handed over, until the router opens it.
    kept: Mutex<Option<TunDevice>>,
    /// The WireGuard link pinned services are bound to.
    overlay: OverlaySlot,
    /// The adapter the agent chose for direct traffic, which the direct sockets are bound to in
    /// place of the physical path's link; `None` leaves them on the physical path.
    adapter: Mutex<Option<NonZeroU32>>,
    /// The chosen adapter's own DNS servers, which the router asks while its direct sockets are
    /// bound there: the physical path's may not answer from another adapter (a home router's
    /// private resolver). Empty while none is chosen, before they are read, or when it has none.
    adapter_resolvers: Mutex<Vec<SocketAddr>>,
    /// The adapters that applications prefer, with their DNS servers.
    preferred: PreferredAdapters,
    /// The cgroups, table, rules and routes of the application rules.
    apps: Arc<Mutex<AppRouting<SysCgroups, SysCommands>>>,
    /// Finds the owner of a flow that reaches the TUN; `None` where the kernel has no
    /// `sock_diag`, and no flow then has an application rule.
    owners: Option<CgroupOwners<SockDiag>>,
}

/// What is set in Linux now.
#[derive(Debug, Default)]
struct Applied {
    tun_open: bool,
    wanted: Option<NetworkConfig>,
    routes: Vec<Route>,
    /// The capture resolved has for the TUN's link; `Some` also after a part-way failure.
    dns: Option<DnsCapture>,
    /// Whether the TUN's link may hold a capture an earlier run set, which this run never read.
    dns_inherited: bool,
    /// The link strict reverse-path filtering was last reported for.
    strict_reported: Option<String>,
}

/// The physical network as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Snapshot {
    v4: Option<Path>,
    v6: Option<Path>,
    resolvers: Vec<SocketAddr>,
}

impl Snapshot {
    fn path(&self) -> PhysicalPath {
        let link = |path: &Path| PathLink {
            name: path.link.clone(),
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
    /// Returns why the kernel's notices could not be listened to.
    pub async fn new(settings: Settings) -> io::Result<Self> {
        let physical = read_physical().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "reading the network failed");
            Snapshot::default()
        });
        let groups = Arc::new(SharedGroups::default());
        let owners = match SockDiag::open() {
            Ok(table) => Some(CgroupOwners::new(table, Arc::clone(&groups))),
            Err(error) => {
                tracing::warn!(%error, "sock_diag is not available; application rules find no owner");
                None
            }
        };
        let shared = Arc::new(Shared {
            settings,
            network: AsyncMutex::default(),
            path: watch::Sender::new(physical.path()),
            physical: Mutex::new(physical),
            kept: Mutex::default(),
            overlay: OverlaySlot::default(),
            adapter: Mutex::default(),
            adapter_resolvers: Mutex::default(),
            preferred: PreferredAdapters::default(),
            apps: Arc::new(Mutex::new(AppRouting::new(
                SysCgroups::new(),
                SysCommands,
                groups,
            ))),
            owners,
        });
        let notices = Notices::listen()?;
        let watch = tokio::spawn(follow(Arc::downgrade(&shared), notices));
        Ok(Self { shared, watch })
    }

    /// Sets the WireGuard link that pinned services' sockets are bound to, or `None` when
    /// WireGuard is down: pinned flows are then reset. Nothing else is needed on Linux: a socket
    /// bound to a link reaches a destination that has no route there as an on-link one.
    pub fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        if self.shared.overlay.set(interface.clone()) {
            tracing::debug!(?interface, "the pinned services' interface changed");
        }
    }

    /// Keeps the direct sockets on the link with `index`, which the agent's adapter rules chose,
    /// or on the physical path's link again for `None`. Sockets already open keep their link.
    pub fn set_adapter(&self, index: Option<u32>) {
        let index = index.and_then(NonZeroU32::new);
        let previous = std::mem::replace(&mut *lock(&self.shared.adapter), index);
        if previous == index {
            return;
        }
        tracing::debug!(?index, "the direct sockets' adapter changed");
        lock(&self.shared.adapter_resolvers).clear();
        // The *never* applications' table follows the adapter too.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let shared = Arc::clone(&self.shared);
            runtime.spawn(async move { shared.adapter_moved().await });
        }
    }
}

impl Drop for TunPlatform {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

/// Reads the network again after each settled notice, and at every [`POLL`].
async fn follow(seen: Weak<Shared>, mut notices: Notices) {
    let mut listening = true;
    loop {
        tokio::select! {
            more = notices.next(), if listening => {
                if more {
                    sleep(SETTLE).await;
                    notices.drain();
                } else {
                    tracing::warn!("the kernel's notices stopped; polling only");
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

async fn read_physical() -> io::Result<Snapshot> {
    let defaults = Netlink::connect()?.defaults().await?;
    let links = wireguard::link_names();
    let ours: Vec<&str> = std::iter::once(LINK_NAME)
        .chain(links.iter().map(String::as_str))
        .collect();
    let v4 = kernel_routes::physical(defaults.v4, &ours);
    let v6 = kernel_routes::physical(defaults.v6, &ours);
    let mut links: Vec<String> = Vec::new();
    for path in [&v4, &v6].into_iter().flatten() {
        if !links.contains(&path.link) {
            links.push(path.link.clone());
        }
    }
    let resolvers = spawn_blocking(move || physical_resolvers(&links))
        .await
        .map_err(io::Error::other)?;
    Ok(Snapshot { v4, v6, resolvers })
}

/// The lowest-metric IPv4 default route of the main table on the link with `index`, which the
/// agent chose; `None` when it has none or the kernel cannot be read.
async fn adapter_via(index: NonZeroU32) -> Option<Via> {
    let defaults = match Netlink::connect() {
        Ok(netlink) => netlink.defaults().await,
        Err(error) => Err(error),
    };
    let defaults = defaults
        .inspect_err(|error| tracing::warn!(%error, "reading the chosen adapter's route failed"))
        .ok()?;
    chosen_default(defaults.v4, index.get())
}

fn chosen_default(candidates: Vec<Candidate>, index: u32) -> Option<Via> {
    candidates
        .into_iter()
        .filter(|candidate| candidate.index == index)
        .min_by_key(|candidate| candidate.metric)
        .map(|candidate| Via {
            link: candidate.link,
            gateway: candidate.gateway,
        })
}

/// The DNS servers resolved has for the physical `links`, or `/etc/resolv.conf`'s without it.
fn physical_resolvers(links: &[String]) -> Vec<SocketAddr> {
    let from_resolved: io::Result<Vec<SocketAddr>> = links
        .iter()
        .map(|link| resolvectl(&["dns", link]).map(|output| link_servers(&output)))
        .collect::<io::Result<Vec<_>>>()
        .map(|servers| servers.concat());
    let servers = from_resolved.unwrap_or_else(|error| {
        tracing::debug!(%error, "systemd-resolved did not answer; reading {RESOLV_CONF}");
        fs::read_to_string(RESOLV_CONF)
            .map(|text| resolv_conf_servers(&text))
            .unwrap_or_default()
    });
    usable(servers, IpAddr::V4(TUN.resolver))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Keeps a direct socket on the adapter the agent chose, else on the physical path's link.
    fn bind_direct(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        let v6 = domain == Domain::IPV6;
        let chosen = *lock(&self.adapter);
        let index = match chosen {
            Some(chosen) => Some(chosen),
            None => {
                let physical = lock(&self.physical);
                let path = if v6 {
                    physical.v6.as_ref().or(physical.v4.as_ref())
                } else {
                    physical.v4.as_ref()
                };
                let path =
                    path.ok_or_else(|| io::Error::from(io::ErrorKind::NetworkUnreachable))?;
                NonZeroU32::new(path.index)
            }
        };
        if v6 {
            socket.bind_device_by_index_v6(index)
        } else {
            socket.bind_device_by_index_v4(index)
        }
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

    /// The DNS servers the router asks: the chosen adapter's, else the physical path's.
    fn resolvers(&self) -> Vec<SocketAddr> {
        let chosen = lock(&self.adapter_resolvers).clone();
        if chosen.is_empty() {
            lock(&self.physical).resolvers.clone()
        } else {
            chosen
        }
    }

    /// Reads the chosen adapter's DNS servers from systemd-resolved (or `/etc/resolv.conf`), and
    /// keeps them while it is still the one chosen; then those of the adapters that applications
    /// prefer.
    async fn read_adapter_resolvers(&self) {
        let chosen = lock(&self.adapter).map(NonZeroU32::get);
        let preferred = self.preferred.indexes();
        if chosen.is_none() && preferred.is_empty() {
            return;
        }
        let names = match Netlink::connect() {
            Ok(netlink) => netlink.link_names().await,
            Err(error) => Err(error),
        };
        let names = names
            .inspect_err(|error| tracing::debug!(%error, "reading the adapters' names failed"))
            .unwrap_or_default();
        for index in chosen.into_iter().chain(preferred) {
            let Some(link) = names.get(&index).cloned() else {
                tracing::debug!(index, "an adapter has no name, so its DNS is not read");
                continue;
            };
            let servers = spawn_blocking(move || physical_resolvers(&[link]))
                .await
                .unwrap_or_default();
            if chosen == Some(index) && lock(&self.adapter).map(NonZeroU32::get) == chosen {
                lock(&self.adapter_resolvers).clone_from(&servers);
            }
            self.preferred.store(index, servers);
        }
    }

    /// Follows the physical network: excluded routes move to its new path.
    async fn network_changed(&self) {
        self.read_adapter_resolvers().await;
        let found = match read_physical().await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(%error, "reading the network failed");
                return;
            }
        };
        let mut applied = self.network.lock().await;
        if *lock(&self.physical) == found {
            return;
        }
        tracing::info!(
            v4 = ?found.v4.as_ref().map(|path| &path.link),
            v6 = ?found.v6.as_ref().map(|path| &path.link),
            resolvers = found.resolvers.len(),
            "the physical network changed"
        );
        self.store_physical(found);
        if let Some(wanted) = applied.wanted.clone() {
            if let Err(error) = self.route(&mut applied, &wanted).await {
                tracing::warn!(%error, "following the network change failed");
            }
            // The *never* applications' way out is the physical path's.
            if let Err(error) = self.apply_apps(&wanted).await {
                tracing::warn!(%error, "moving the application rules to the new path failed");
            }
        }
    }

    /// The agent chose another adapter: the router asks its resolvers, and the *never*
    /// applications' IPv4 way out moves to it.
    async fn adapter_moved(&self) {
        self.read_adapter_resolvers().await;
        let applied = self.network.lock().await;
        let Some(wanted) = applied.wanted.clone() else {
            return;
        };
        if let Err(error) = self.apply_apps(&wanted).await {
            tracing::warn!(%error, "moving the application rules to the chosen adapter failed");
        }
    }

    /// Makes the application cgroups, table, rules and routes what `wanted` says: the *never*
    /// applications leave by the adapter the agent chose for IPv4, else by the physical paths of
    /// now.
    async fn apply_apps(&self, wanted: &NetworkConfig) -> io::Result<()> {
        let physical = lock(&self.physical).clone();
        let chosen = *lock(&self.adapter);
        let via = |path: &Option<Path>| {
            path.as_ref().map(|path| Via {
                link: path.link.clone(),
                gateway: Some(path.gateway),
            })
        };
        let v4 = match chosen {
            Some(index) => adapter_via(index).await.or_else(|| via(&physical.v4)),
            None => via(&physical.v4),
        };
        let want = Want {
            marks: wanted.app_marks.clone(),
            tun: LINK_NAME.to_owned(),
            v4,
            v6: via(&physical.v6),
        };
        let apps = Arc::clone(&self.apps);
        spawn_blocking(move || lock(&apps).apply(&want))
            .await
            .map_err(io::Error::other)?
    }

    /// Runs `work` on the application rules, off the runtime's threads: it starts programs.
    async fn with_apps(
        &self,
        work: impl FnOnce(&mut AppRouting<SysCgroups, SysCommands>) + Send + 'static,
    ) -> io::Result<()> {
        let apps = Arc::clone(&self.apps);
        spawn_blocking(move || work(&mut lock(&apps)))
            .await
            .map_err(io::Error::other)
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        let mut applied = self.network.lock().await;
        // Read again now: a notice may not have settled yet.
        self.store_physical(read_physical().await?);
        self.route(&mut applied, wanted).await?;
        applied.wanted = Some(wanted.clone());
        self.apply_apps(wanted).await?;
        let current = applied.dns.clone().unwrap_or(DnsCapture::None);
        if current != wanted.dns || applied.dns_inherited {
            applied.dns = Some(wanted.dns.clone());
            let commands = capture_commands(LINK_NAME, &wanted.dns, TUN.resolver);
            run_resolvectl(commands).await?;
            applied.dns_inherited = false;
            if wanted.dns == DnsCapture::None {
                applied.dns = None;
            }
        }
        self.report_strict_filtering(&mut applied);
        Ok(())
    }

    /// Strict reverse-path filtering drops replies to direct sockets whose remote falls in a
    /// captured range, since the best route back points into the TUN. It is reported, never
    /// changed.
    fn report_strict_filtering(&self, applied: &mut Applied) {
        let Some(link) = lock(&self.physical)
            .v4
            .as_ref()
            .map(|path| path.link.clone())
        else {
            return;
        };
        if rp_filter(&link) == Some(STRICT) {
            if applied.strict_reported.as_ref() != Some(&link) {
                tracing::warn!(
                    %link,
                    "strict reverse-path filtering: replies to direct flows into captured ranges \
                     are dropped; loose mode (2) lets them through"
                );
                applied.strict_reported = Some(link);
            }
        } else {
            applied.strict_reported = None;
        }
    }

    /// Makes the routes what `wanted` needs on the physical paths of now.
    async fn route(&self, applied: &mut Applied, wanted: &NetworkConfig) -> io::Result<()> {
        if !applied.tun_open {
            return Err(io::Error::other("the TUN is not open"));
        }
        let physical = lock(&self.physical).clone();
        let desired = kernel_routes::wanted(
            wanted,
            LINK_NAME,
            physical.v4.as_ref(),
            physical.v6.as_ref(),
        );
        // Linux must not hold a route the state file does not know of.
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
        let netlink = Netlink::connect()?;
        let mut left = Vec::new();
        for route in applied.routes.drain(..) {
            if desired.contains(&route) {
                left.push(route);
            } else if let Err(error) = netlink.delete_route(&route).await {
                tracing::warn!(%error, %route, "removing a route failed");
                // Kept, so that `clear` and the sweep try again.
                left.push(route);
            }
        }
        applied.routes = left;
        for route in desired {
            if !applied.routes.contains(&route) {
                netlink.add_route(&route).await?;
                applied.routes.push(route);
            }
        }
        self.save(&applied.routes.iter().collect::<Vec<_>>())
    }

    /// Removes the TUN's routes and DNS, and the application rules too unless `keep_apps`: the
    /// TUN goes and comes back, and the marks, `ip` rules and the *always* blackhole must hold
    /// meanwhile, so that no flow of an application group leaks while its TUN is not there.
    async fn clear(&self, keep_apps: bool) -> io::Result<()> {
        let mut applied = self.network.lock().await;
        applied.wanted = None;
        let netlink = Netlink::connect()?;
        let mut failure = None;
        for route in applied.routes.drain(..).rev() {
            if let Err(error) = netlink.delete_route(&route).await {
                tracing::warn!(%error, %route, "removing a route failed");
                failure = Some(error);
            }
        }
        let apps = if keep_apps {
            self.with_apps(AppRouting::tun_lost).await
        } else {
            self.with_apps(AppRouting::clear).await
        };
        if let Err(error) = apps {
            tracing::warn!(%error, "removing the application rules failed");
        }
        // The settings go with the link, so a closed TUN has none left.
        if (applied.dns.is_some() || applied.dns_inherited) && link_exists(LINK_NAME) {
            match run_resolvectl(capture_commands(LINK_NAME, &DnsCapture::None, TUN.resolver)).await
            {
                Ok(()) => {
                    applied.dns = None;
                    applied.dns_inherited = false;
                }
                Err(error) => failure = Some(error),
            }
        } else {
            applied.dns = None;
            applied.dns_inherited = false;
        }
        // systemd's copy would keep the TUN after the router closes its own; a kept TUN the
        // router never opened is closed here.
        if let Err(error) = systemd::remove(systemd::TUN_NAME) {
            tracing::warn!(%error, "taking the TUN out of systemd's store failed");
        }
        drop(lock(&self.kept).take());
        if failure.is_none() {
            self.remove_state()?;
        }
        failure.map_or(Ok(()), Err)
    }

    /// Takes over the TUN systemd kept across a restart, with the routes the state file lists
    /// and the DNS capture on its link; without one, sweeps as after a crash. Returns whether a
    /// TUN was kept.
    async fn resume(&self) -> io::Result<bool> {
        let Some(device) = kept_tun() else {
            self.sweep().await?;
            return Ok(false);
        };
        let routes = self.saved_routes()?;
        let mut applied = self.network.lock().await;
        tracing::info!(
            routes = routes.len(),
            "took over the TUN the last run handed over"
        );
        applied.routes = routes;
        applied.dns_inherited = true;
        drop(applied);
        lock(&self.apps).inherit();
        *lock(&self.kept) = Some(device);
        Ok(true)
    }

    /// Leaves the routes and the DNS capture for the next run, which takes the TUN back from
    /// systemd's store; the state file lists the routes for it, or for the sweep without one.
    async fn hand_over(&self) -> io::Result<()> {
        let mut applied = self.network.lock().await;
        applied.wanted = None;
        self.save(&applied.routes.iter().collect::<Vec<_>>())?;
        tracing::info!(
            routes = applied.routes.len(),
            "left the TUN's routes and DNS for the next run"
        );
        Ok(())
    }

    /// Removes what a crashed run left: the routes in the state file and any other route marked
    /// as the agent's off the WireGuard link. The TUN, its routes and its DNS settings went with
    /// that process.
    async fn sweep(&self) -> io::Result<()> {
        let left = self.saved_routes()?;
        let netlink = Netlink::connect()?;
        for route in &left {
            match netlink.delete_route(route).await {
                Ok(()) => tracing::info!(%route, "swept a route"),
                Err(error) => tracing::warn!(%error, %route, "sweeping a route failed"),
            }
        }
        let keep: Vec<u32> = netlink
            .link(wireguard::LINK_NAME)
            .await?
            .map(|link| link.index)
            .into_iter()
            .collect();
        let marked = netlink.delete_marked_routes(&keep).await?;
        if marked > 0 {
            tracing::info!(marked, "swept marked routes the state file did not list");
        }
        // The table, rules and cgroups are named, so no state file lists them.
        if let Err(error) = self.with_apps(AppRouting::sweep).await {
            tracing::warn!(%error, "sweeping the application rules failed");
        }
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
        match fs::remove_file(&self.settings.state_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The reverse-path filtering Linux applies on `link`: the higher of `all` and the link's own.
fn rp_filter(link: &str) -> Option<u8> {
    let read = |name: &str| {
        fs::read_to_string(format!("/proc/sys/net/ipv4/conf/{name}/rp_filter"))
            .ok()?
            .trim()
            .parse::<u8>()
            .ok()
    };
    Some(read("all")?.max(read(link)?))
}

fn link_exists(name: &str) -> bool {
    FsPath::new("/sys/class/net").join(name).exists()
}

async fn run_resolvectl(commands: Vec<Vec<String>>) -> io::Result<()> {
    spawn_blocking(move || {
        commands.iter().try_for_each(|args| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            resolvectl(&args).map(drop)
        })
    })
    .await
    .map_err(io::Error::other)?
}

/// Runs `resolvectl` and returns what it printed.
fn resolvectl(args: &[&str]) -> io::Result<String> {
    let output = Command::new("resolvectl").args(args).output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(io::Error::other(format!(
        "resolvectl {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn open_tun(tun: &TunConfig) -> io::Result<TunDevice> {
    let device = DeviceBuilder::new()
        .name(LINK_NAME)
        .ipv4(tun.address, tun.prefix_len, None)
        .ipv6(IPV6_ADDRESS, IPV6_PREFIX_LEN)
        .mtu(tun.mtu)
        .enable(true)
        .build_sync()?;
    tun_device(device)
}

fn tun_device(device: SyncDevice) -> io::Result<TunDevice> {
    device.set_nonblocking(true)?;
    Ok(TunDevice {
        device,
        event: Arc::new(InterruptEvent::new()?),
    })
}

/// The router's TUN systemd kept in its store across a restart, if it handed one back. A
/// descriptor that is not that TUN is closed and taken out of the store.
fn kept_tun() -> Option<TunDevice> {
    let fd = systemd::take(systemd::TUN_NAME)?;
    // SAFETY: the descriptor is owned here and passed on whole. Only `open_tun` stores one, and
    // it makes a TUN with tun-rs' defaults: IFF_NO_PI framing, no IFF_VNET_HDR.
    let kept = unsafe { SyncDevice::from_fd(fd.into_raw_fd()) }.and_then(|device| {
        let name = device.name()?;
        if name != LINK_NAME {
            return Err(io::Error::other(format!("{name} is not the router's TUN")));
        }
        tun_device(device)
    });
    match kept {
        Ok(device) => Some(device),
        Err(error) => {
            tracing::warn!(%error, "the TUN systemd kept cannot be taken over; sweeping instead");
            if let Err(error) = systemd::remove(systemd::TUN_NAME) {
                tracing::warn!(%error, "taking the TUN out of systemd's store failed");
            }
            None
        }
    }
}

impl Platform for TunPlatform {
    type Device = TunDevice;

    async fn open(&self, tun: &TunConfig) -> io::Result<TunDevice> {
        let kept = lock(&self.shared.kept).take();
        if let Some(device) = kept {
            self.shared.network.lock().await.tun_open = true;
            return Ok(device);
        }
        let tun = *tun;
        let device = spawn_blocking(move || open_tun(&tun))
            .await
            .map_err(io::Error::other)??;
        if let Err(error) = systemd::store(systemd::TUN_NAME, device.device.as_fd()) {
            tracing::warn!(%error, "storing the TUN with systemd failed; a restart will close it");
        }
        self.shared.network.lock().await.tun_open = true;
        Ok(device)
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        self.shared.configure(wanted).await
    }

    async fn clear(&self) -> io::Result<()> {
        self.shared.clear(false).await
    }

    async fn reset(&self) -> io::Result<()> {
        self.shared.clear(true).await
    }

    async fn sweep(&self) -> io::Result<()> {
        self.shared.sweep().await
    }

    async fn resume(&self) -> io::Result<bool> {
        self.shared.resume().await
    }

    async fn hand_over(&self) -> io::Result<()> {
        self.shared.hand_over().await
    }

    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        self.shared.bind_direct(socket, domain)
    }

    fn bind_to(&self, socket: &Socket, domain: Domain, adapter: u32) -> io::Result<()> {
        // Index 0 would take the binding away.
        let index = NonZeroU32::new(adapter).ok_or(io::ErrorKind::InvalidInput)?;
        if domain == Domain::IPV6 {
            socket.bind_device_by_index_v6(Some(index))
        } else {
            socket.bind_device_by_index_v4(Some(index))
        }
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
        match &self.shared.owners {
            Some(owners) => owners,
            None => &NoOwners,
        }
    }

    fn marks_apps(&self) -> bool {
        true
    }

    fn peer_naming(&self) -> PeerNaming {
        self.shared.settings.peer_naming
    }

    fn place_process(&self, pid: u32, uid: u32, group: AppGroup) -> io::Result<()> {
        lock(&self.shared.apps).place(group, pid, uid)
    }

    async fn release_apps(&self) -> io::Result<()> {
        self.shared.with_apps(AppRouting::clear).await
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.shared.resolvers()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.shared.path.subscribe()
    }
}

/// The open TUN. It is not persistent: the kernel removes it, its routes and its DNS settings
/// when it is closed.
pub struct TunDevice {
    device: SyncDevice,
    event: Arc<InterruptEvent>,
}

// No Debug: tun-rs' types have none.
impl fmt::Debug for TunDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TunDevice").finish_non_exhaustive()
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
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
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
    use std::net::Ipv4Addr;

    use super::*;

    fn platform_state(dir: &str) -> Shared {
        Shared {
            settings: Settings {
                state_file: std::env::temp_dir()
                    .join(format!("groupn-{dir}-{}", std::process::id()))
                    .join("routes"),
                peer_naming: PeerNaming::Direct,
            },
            network: AsyncMutex::default(),
            physical: Mutex::default(),
            path: watch::Sender::default(),
            kept: Mutex::default(),
            overlay: OverlaySlot::default(),
            adapter: Mutex::default(),
            adapter_resolvers: Mutex::default(),
            preferred: PreferredAdapters::default(),
            apps: Arc::new(Mutex::new(AppRouting::new(
                SysCgroups::new(),
                SysCommands,
                Arc::default(),
            ))),
            owners: None,
        }
    }

    #[test]
    fn test_routes_need_an_open_tun_and_leave_no_state_file() {
        let shared = platform_state("state");
        let wanted = NetworkConfig {
            tun_routes: vec!["198.18.0.0/16".parse().unwrap()],
            excluded_routes: Vec::new(),
            dns: DnsCapture::None,
            peer_names: false,
            overlay_routes: Vec::new(),
            app_marks: Default::default(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut applied = shared.network.lock().await;
            assert!(shared.route(&mut applied, &wanted).await.is_err());
        });
        assert!(!shared.settings.state_file.exists());
    }

    #[test]
    fn test_state_file_is_written_and_removed() {
        let shared = platform_state("save");
        let route = Route::on_link("192.0.2.0/24".parse().unwrap(), "groupn-no-link");
        shared.save(&[&route]).unwrap();

        let left = fs::read_to_string(&shared.settings.state_file).unwrap();
        assert_eq!(Route::parse(left.trim()), Some(route));
        shared.remove_state().unwrap();
        shared.remove_state().unwrap();
        assert!(!shared.settings.state_file.exists());
        fs::remove_dir(shared.settings.state_file.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_hand_over_lists_the_routes_for_the_next_run() {
        let shared = platform_state("handover");
        let route = Route::on_link("192.0.2.0/24".parse().unwrap(), LINK_NAME);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut applied = shared.network.lock().await;
            applied.routes = vec![route.clone()];
            applied.wanted = Some(NetworkConfig {
                tun_routes: vec!["192.0.2.0/24".parse().unwrap()],
                excluded_routes: Vec::new(),
                dns: DnsCapture::All,
                peer_names: false,
                overlay_routes: Vec::new(),
                app_marks: Default::default(),
            });
            drop(applied);
            shared.hand_over().await.unwrap();
            assert!(shared.network.lock().await.wanted.is_none());
        });

        assert_eq!(shared.saved_routes().unwrap(), [route]);
        shared.remove_state().unwrap();
        assert!(shared.saved_routes().unwrap().is_empty());
        fs::remove_dir(shared.settings.state_file.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_rp_filter_of_a_missing_link_is_unknown() {
        assert_eq!(rp_filter("groupn-no-link"), None);
    }

    fn loopback() -> NonZeroU32 {
        // SAFETY: a NUL-terminated name.
        let index = unsafe { libc::if_nametoindex(c"lo".as_ptr()) };
        NonZeroU32::new(index).expect("the loopback has an index")
    }

    fn udp() -> Socket {
        Socket::new(Domain::IPV4, router::socket2::Type::DGRAM, None).unwrap()
    }

    fn physical_over(index: u32) -> Snapshot {
        Snapshot {
            v4: Some(Path {
                link: "physical0".to_owned(),
                index,
                gateway: Ipv4Addr::new(192, 0, 2, 1).into(),
            }),
            ..Snapshot::default()
        }
    }

    /// Whether the kernel refused an unprivileged bind to a link (before 5.7, or by a policy), in
    /// which case the test has nothing to show.
    fn refused_by_the_kernel(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(libc::EPERM | libc::EACCES | libc::ENOPROTOOPT)
        )
    }

    #[test]
    fn test_a_direct_socket_goes_to_the_physical_path_when_no_adapter_is_chosen() {
        let shared = platform_state("direct-physical");
        *lock(&shared.physical) = physical_over(loopback().get());
        let socket = udp();

        match shared.bind_direct(&socket, Domain::IPV4) {
            Err(error) if refused_by_the_kernel(&error) => return,
            bound => bound.unwrap(),
        }

        assert_eq!(socket.device_index_v4().unwrap(), Some(loopback()));
    }

    #[test]
    fn test_a_direct_socket_goes_to_the_chosen_adapter_and_not_the_physical_path() {
        let shared = platform_state("direct-chosen");
        *lock(&shared.physical) = physical_over(u32::MAX);
        *lock(&shared.adapter) = Some(loopback());
        let socket = udp();

        match shared.bind_direct(&socket, Domain::IPV4) {
            Err(error) if refused_by_the_kernel(&error) => return,
            bound => bound.unwrap(),
        }

        assert_eq!(socket.device_index_v4().unwrap(), Some(loopback()));
    }

    #[test]
    fn test_a_direct_socket_with_no_path_and_no_adapter_is_refused_and_left_unbound() {
        let shared = platform_state("direct-none");
        let socket = udp();

        let refused = shared.bind_direct(&socket, Domain::IPV4).unwrap_err();

        assert_eq!(refused.kind(), io::ErrorKind::NetworkUnreachable);
        assert_eq!(socket.device_index_v4().unwrap_or(None), None);
    }

    fn default_on(link: &str, index: u32, gateway: Option<[u8; 4]>, metric: u32) -> Candidate {
        Candidate {
            link: link.to_owned(),
            index,
            gateway: gateway.map(|octets| Ipv4Addr::from(octets).into()),
            metric,
        }
    }

    #[test]
    fn test_the_router_asks_the_chosen_adapters_resolvers_else_the_physical_ones() {
        let shared = platform_state("resolvers");
        let physical: SocketAddr = "10.211.55.1:53".parse().unwrap();
        let chosen: SocketAddr = "10.150.0.11:53".parse().unwrap();
        lock(&shared.physical).resolvers = vec![physical];
        assert_eq!(shared.resolvers(), [physical]);

        *lock(&shared.adapter_resolvers) = vec![chosen];

        assert_eq!(shared.resolvers(), [chosen]);
    }

    #[test]
    fn test_the_never_way_out_is_the_chosen_adapters_lowest_metric_default() {
        let defaults = vec![
            default_on("eth0", 2, Some([192, 168, 1, 1]), 100),
            default_on("wlan0", 3, Some([10, 0, 0, 9]), 900),
            default_on("wlan0", 3, Some([10, 0, 0, 1]), 600),
        ];

        let via = chosen_default(defaults, 3).unwrap();

        assert_eq!(via.link, "wlan0");
        assert_eq!(via.gateway, Some(Ipv4Addr::new(10, 0, 0, 1).into()));
    }

    #[test]
    fn test_a_chosen_adapter_with_no_default_route_gives_no_way_out() {
        let defaults = vec![default_on("eth0", 2, Some([192, 168, 1, 1]), 100)];

        assert_eq!(chosen_default(defaults, 3), None);
    }
}

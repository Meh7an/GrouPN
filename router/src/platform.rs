//! What the router needs from each OS (M2.3-M2.5): the TUN, its routes and DNS, and sockets that
//! stay on the physical network, or, for a pinned service, on the WireGuard interface.

use std::{
    collections::BTreeMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use overlay_core::Verdict;
use shared::{AppId, ProfileId, RuleListKind};
use socket2::{Domain, Socket};
use tokio::sync::watch;

use crate::{
    net::Network,
    owner::{FlowOwners, NoOwners},
};

/// The packet side of a TUN, as the stack thread uses it.
pub trait PacketIo {
    /// Reads one IP packet without blocking; `Ok(None)` when none is waiting.
    ///
    /// # Errors
    /// `InvalidInput` for a packet larger than `buf`; any other error ends the stack.
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>>;

    /// Writes one IP packet.
    ///
    /// # Errors
    /// Any error ends the stack.
    fn send(&mut self, packet: &[u8]) -> io::Result<()>;

    /// Blocks until a packet may be waiting, [`Wake::wake`] is called, or `timeout` passes.
    ///
    /// # Errors
    /// Any error ends the stack.
    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

/// Wakes the stack thread out of [`PacketIo::wait`] from any thread. A wake while the stack is
/// not waiting is kept for its next wait.
pub trait Wake: Send + Sync {
    fn wake(&self);
}

/// An open TUN. Dropping it closes it.
pub trait Device: PacketIo + Send + 'static {
    /// Returns the waker of this device's [`PacketIo::wait`].
    fn waker(&self) -> Arc<dyn Wake>;
}

/// The TUN the router asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TunConfig {
    /// The OS's address on the TUN.
    pub address: Ipv4Addr,
    /// The stack's address, where the router's resolver answers.
    pub resolver: Ipv4Addr,
    /// The prefix both addresses share.
    pub prefix_len: u8,
    pub mtu: u16,
}

/// Which names' queries the OS sends to the router's resolver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DnsCapture {
    /// None.
    None,
    /// These names and their subdomains.
    Names(Vec<String>),
    /// Every name.
    All,
}

/// How the OS is made to know the peers' names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerNaming {
    /// Through the router's resolver, bare names too.
    Router,
    /// Through the router's resolver, and only with the zone behind them: the OS has no way that
    /// keeps a bare name from the physical network's resolvers.
    RouterFullOnly,
    /// Past the router: the OS asks the agent itself, bare names too, and needs no TUN for it.
    Direct,
    /// Not at all.
    Unsupported,
}

impl PeerNaming {
    /// Whether the names need the router's resolver, and so its TUN.
    pub const fn needs_router(self) -> bool {
        matches!(self, Self::Router | Self::RouterFullOnly)
    }

    /// Whether a peer's bare name works.
    pub const fn has_short_names(self) -> bool {
        matches!(self, Self::Router | Self::Direct)
    }
}

/// The applications whose rules send their traffic the same way, which a marking platform keeps
/// together (Linux: one cgroup per group).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AppGroup {
    /// The *never* rules' applications: their traffic must keep out of the TUN.
    Never,
    /// The applications of the *always* rules that name this profile, or none for the selected
    /// one: their traffic must enter the TUN.
    Always(Option<ProfileId>),
    /// One application with an adapter exception, whatever list it is on: its internet traffic
    /// must enter the TUN, since only the router can give one application an adapter.
    Own {
        /// The application, by its identifier's [`AppId::digest`].
        app: u64,
        /// Whether it also has an *always* rule, so that it must not go past a missing TUN.
        always: bool,
    },
}

/// What a platform's marks do with the traffic of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Marking {
    /// It keeps to the physical network.
    Direct,
    /// It enters the TUN, and goes nowhere while there is none.
    Tun,
    /// Its internet traffic enters the TUN, and goes as if unmarked while there is none.
    TunWhileUp,
}

impl AppGroup {
    /// The group of the one application `app`, which has an adapter exception. The digest is the
    /// same on every run, so a program placed before a restart stays in it.
    pub fn own(app: &AppId, always: bool) -> Self {
        Self::Own {
            app: app.digest(),
            always,
        }
    }

    /// What marks do with the group's traffic.
    pub const fn marking(self) -> Marking {
        match self {
            Self::Never => Marking::Direct,
            Self::Always(_) | Self::Own { always: true, .. } => Marking::Tun,
            Self::Own { always: false, .. } => Marking::TunWhileUp,
        }
    }
}

impl From<Verdict> for AppGroup {
    fn from(verdict: Verdict) -> Self {
        match verdict.list {
            RuleListKind::Never => Self::Never,
            RuleListKind::Always => Self::Always(verdict.via),
        }
    }
}

/// The groups whose applications' traffic a platform marks itself, each with one of its
/// application rules, or with its own application for [`AppGroup::Own`].
///
/// A flow that still reaches the TUN is attributed to its group through [`Platform::owners`],
/// which names that rule: the router then decides it as it decides the rule's own application.
/// Nothing is marked for a group that has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppMarks(BTreeMap<AppGroup, AppId>);

impl AppMarks {
    /// Makes `rule` stand for `group`, unless another does already.
    pub fn add(&mut self, group: AppGroup, rule: &AppId) {
        self.0.entry(group).or_insert_with(|| rule.clone());
    }

    /// The rule that stands for `group`.
    pub fn rule(&self, group: AppGroup) -> Option<&AppId> {
        self.0.get(&group)
    }

    /// The groups to mark, *never* first.
    pub fn groups(&self) -> impl Iterator<Item = AppGroup> {
        self.0.keys().copied()
    }

    /// Whether any group's traffic must enter the TUN.
    pub fn need_tun(&self) -> bool {
        self.groups()
            .any(|group| group.marking() != Marking::Direct)
    }

    /// Whether no group has an application rule.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'a> FromIterator<(AppGroup, &'a AppId)> for AppMarks {
    fn from_iter<I: IntoIterator<Item = (AppGroup, &'a AppId)>>(rules: I) -> Self {
        let mut marks = Self::default();
        for (group, rule) in rules {
            marks.add(group, rule);
        }
        marks
    }
}

/// Everything the router wants set while its TUN is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkConfig {
    /// The networks routed into the TUN. IPv6 ones need the TUN to have an IPv6 address.
    pub tun_routes: Vec<Network>,
    /// The networks kept on the physical interface although a TUN route covers them.
    pub excluded_routes: Vec<Network>,
    /// The names sent to the router's resolver, the peers' zone among them with `peer_names`.
    pub dns: DnsCapture,
    /// Whether the peers' names are the router's to answer. The platform then makes the zone
    /// [`PEER_ZONE`](shared::peer_names::PEER_ZONE) a search domain where it can, so that a bare
    /// name is looked up in it, before the physical network's where the OS allows that.
    pub peer_names: bool,
    /// The pinned addresses' `/32`s, which the platform must be able to route on the WireGuard
    /// interface at a high metric, below the TUN's own routes: where a socket bound to an
    /// interface with no route to its destination fails (Windows) this lets the pinned flows'
    /// sockets connect. Where the bound socket needs no route (Linux, macOS) the platform sets
    /// nothing. They are also in `tun_routes`, which is what takes the flows into the router.
    pub overlay_routes: Vec<Network>,
    /// The groups of applications whose traffic the platform marks, when it [`marks
    /// applications`](Platform::marks_apps); empty elsewhere.
    pub app_marks: AppMarks,
}

/// One default route of the physical network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathLink {
    /// The interface's name, or its index where the OS names none ("interface 12").
    pub name: String,
    pub index: u32,
    /// `None` on point-to-point links.
    pub gateway: Option<IpAddr>,
}

/// The physical network's default routes, skipping the agent's own interfaces. A change of
/// either means the device moved to another network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhysicalPath {
    pub v4: Option<PathLink>,
    pub v6: Option<PathLink>,
}

/// The TUN, routes and DNS of one OS.
pub trait Platform: Send + Sync + 'static {
    /// The OS's TUN.
    type Device: Device;

    /// Opens the TUN with its address and MTU, with no routes into it.
    ///
    /// # Errors
    /// Returns why the OS refused.
    fn open(&self, tun: &TunConfig) -> impl Future<Output = io::Result<Self::Device>> + Send;

    /// Makes the routes and DNS exactly `wanted`, adding and removing what differs from what this
    /// platform set before. It also follows network changes on its own until [`clear`](Self::clear).
    ///
    /// # Errors
    /// Returns what could not be set; the router then clears everything.
    fn configure(&self, wanted: &NetworkConfig) -> impl Future<Output = io::Result<()>> + Send;

    /// Removes everything [`configure`](Self::configure) set; what is gone already is no error.
    ///
    /// # Errors
    /// Returns what could not be removed.
    fn clear(&self) -> impl Future<Output = io::Result<()>> + Send;

    /// Removes what [`configure`](Self::configure) set, and the TUN's own state, for a TUN that
    /// closes while the router keeps running and opens it again at once (it was lost, or the
    /// configuration failed and the agent will try again). What must hold across that gap, such
    /// as an application mark and the blackhole that keeps an *always* application from leaking
    /// past a missing TUN, stays. By default this is [`clear`](Self::clear).
    ///
    /// # Errors
    /// Returns what could not be removed.
    fn reset(&self) -> impl Future<Output = io::Result<()>> + Send {
        async move { self.clear().await }
    }

    /// Removes what a crashed run left behind.
    ///
    /// # Errors
    /// Returns what could not be removed.
    fn sweep(&self) -> impl Future<Output = io::Result<()>> + Send;

    /// Takes over what an earlier run of the agent handed over, or removes what it left as
    /// [`sweep`](Self::sweep) does. Returns whether a TUN was kept for this run: its routes and
    /// DNS are then known to this platform, and the next [`open`](Self::open) returns that TUN.
    ///
    /// # Errors
    /// Returns what could not be removed.
    fn resume(&self) -> impl Future<Output = io::Result<bool>> + Send {
        async { self.sweep().await.map(|()| false) }
    }

    /// Leaves the TUN's routes and DNS for the next run where the OS keeps the TUN across a
    /// restart; a platform that cannot keep it removes them, as [`clear`](Self::clear) does.
    ///
    /// # Errors
    /// Returns what could not be kept or removed.
    fn hand_over(&self) -> impl Future<Output = io::Result<()>> + Send {
        self.clear()
    }

    /// Keeps `socket` of family `domain` on the physical interface, whatever the routes say.
    ///
    /// # Errors
    /// Returns why the OS refused.
    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()>;

    /// Keeps `socket` of family `domain` on the network adapter with interface `adapter`, which an
    /// application with an adapter exception prefers, whatever the routes and the device-wide
    /// adapter say.
    ///
    /// # Errors
    /// Returns why the OS refused, or `Unsupported` where the platform has no such binding.
    fn bind_to(&self, socket: &Socket, domain: Domain, adapter: u32) -> io::Result<()> {
        let _ = (socket, domain, adapter);
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Names the adapters [`bind_to`](Self::bind_to) may be asked for from now on, so that the
    /// platform has their DNS servers in memory for [`resolvers_of`](Self::resolvers_of).
    fn prefer_adapters(&self, adapters: &[u32]) {
        let _ = adapters;
    }

    /// The DNS servers of the network adapter with interface `adapter`, asked through it. Like
    /// [`resolvers`](Self::resolvers), which is the default, it must answer from memory.
    fn resolvers_of(&self, adapter: u32) -> Vec<SocketAddr> {
        let _ = adapter;
        self.resolvers()
    }

    /// Keeps `socket` of family `domain` on the WireGuard interface, so that a pinned flow leaves
    /// with this device's overlay address, whatever the routes say. The router only asks for IPv4.
    /// A platform without the overlay interface known refuses; the router then resets the flow.
    ///
    /// # Errors
    /// Returns why the OS refused, or `Unsupported` where the platform has no such binding.
    fn bind_overlay(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        let _ = (socket, domain);
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Finds the application that owns a flow, for the per-app rules. A platform that cannot yet
    /// returns [`NoOwners`], under which no flow has an application rule.
    fn owners(&self) -> &dyn FlowOwners {
        &NoOwners
    }

    /// How the OS gets the peers' names answered; the same for as long as the platform lives.
    fn peer_naming(&self) -> PeerNaming {
        PeerNaming::Router
    }

    /// Whether this process has memory for one more flow. A platform that ends a process for its
    /// memory says no in time; it must answer at once, since every new flow asks.
    fn has_room(&self) -> bool {
        true
    }

    /// Whether the platform marks an application's traffic itself, by the groups in
    /// [`NetworkConfig::app_marks`] (Linux). A plan's *always* application rule then needs the TUN
    /// up in every mode, since the marked traffic is routed into it, and the platform's
    /// [`owners`](Self::owners) tells the router which marked flows reach the TUN.
    fn marks_apps(&self) -> bool {
        false
    }

    /// Places the process `pid`, of user `uid`, in `group`, whose traffic the platform marks, for
    /// as long as the process lives. A launcher calls it for itself before it starts an
    /// application.
    ///
    /// # Errors
    /// `Unsupported` where the platform marks nothing; `PermissionDenied` when `pid` is gone or
    /// is not a process of `uid`; otherwise why the OS refused.
    fn place_process(&self, pid: u32, uid: u32, group: AppGroup) -> io::Result<()> {
        let _ = (pid, uid, group);
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Removes what the platform holds for application marks when no TUN is up: the groups
    /// [`place_process`](Self::place_process) made. What
    /// [`clear`](Self::clear) removes with the TUN is not this.
    ///
    /// # Errors
    /// Returns what could not be removed.
    fn release_apps(&self) -> impl Future<Output = io::Result<()>> + Send {
        async { Ok(()) }
    }

    /// The physical network's own DNS servers, never the router's resolver. Asked at each lookup,
    /// so it must answer from memory.
    fn resolvers(&self) -> Vec<SocketAddr>;

    /// The physical path as last read, updated whenever the platform sees it change, whether a
    /// TUN is open or not.
    fn physical(&self) -> watch::Receiver<PhysicalPath>;
}

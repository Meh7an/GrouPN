//! The parts the agent drives, each behind a trait so tests run on fakes and each OS (M2.3-M2.5)
//! plugs in its own: the transport (M2.7), the router (M2.8), WireGuard, and the system checks.

use std::{net::Ipv4Addr, time::Duration};

use overlay_core::{RouterPlan, TransportConfig};
use router::{AppFailure, AppGroup, AppPaths, PeerNaming, PhysicalPath};
use shared::{
    DomainName, Exit, ExitFailure, Overlay, PortHealth, ProfileId, Timestamp, WgPublicKey,
    direct::LinkProblem,
    peer_names::PeerNames,
    tunnel::{LinkSpec, PeerSpec, Slot},
};

/// Wall-clock time for the status stream, which reports Unix seconds.
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> Timestamp;
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Why an OS part refused a request. The details are for the agent's log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct BackendError {
    message: String,
    link_problem: LinkProblem,
}

impl BackendError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            link_problem: LinkProblem::default(),
        }
    }

    /// The same error, with what the apps say of the direct link it stopped.
    #[must_use]
    pub fn with_link_problem(self, link_problem: LinkProblem) -> Self {
        Self {
            link_problem,
            ..self
        }
    }

    /// What the apps say of the direct link this error stopped.
    pub fn link_problem(&self) -> LinkProblem {
        self.link_problem
    }
}

/// Why the router's platform did not place a process in an application group.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    /// The process is gone, or is not the user's it was said to be.
    #[error("the process is gone or is not the caller's")]
    UnknownCaller,
    /// The OS refused; the details are for the agent's log.
    #[error("placing the process failed: {0}")]
    Failed(BackendError),
}

/// WireGuard's interface (wg0) as its OS reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WireGuardStats {
    pub up: bool,
    pub mtu: Option<u16>,
    /// The hub's latest handshake; `None` before the first.
    pub latest_handshake: Option<Timestamp>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// WireGuard's interface as the OS names it, which pinned services' sockets are bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayInterface {
    /// The interface index, which every platform binds by.
    pub index: u32,
    /// The interface's name, for logs: `groupn`, `utun5`, `GrouPN`.
    pub name: String,
}

/// What WireGuard's own interface routes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RoutePolicy {
    /// The overlay and the profile's published subnets: for the profiles that route the overlay.
    #[default]
    Full,
    /// No route at all: WireGuard is up only because of pinned services, which the router sends
    /// into it by their `/32`.
    PinnedOnly,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl From<RoutePolicy> for ::backend::RoutePolicy {
    fn from(policy: RoutePolicy) -> Self {
        match policy {
            RoutePolicy::Full => Self::Full,
            RoutePolicy::PinnedOnly => Self::PinnedOnly,
        }
    }
}

/// A router platform that can be told which interface is WireGuard's.
pub trait OverlayPlatform: router::Platform {
    /// Keeps `interface` as the one pinned services' sockets are bound to, or clears it. Where
    /// the OS has to change routes it blocks meanwhile.
    fn set_overlay_interface(&self, interface: Option<OverlayInterface>);

    /// Keeps the router's direct sockets on the network adapter with interface `index`, which the
    /// adapter rules chose, or on the physical path again for `None`. A platform that does not
    /// bind to an adapter yet ignores it.
    fn set_adapter(&self, index: Option<u32>) {
        let _ = index;
    }
}

/// A LAN peer's counters on a direct link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectPeerStats {
    pub public_key: WgPublicKey,
    pub received_bytes: u64,
    /// Whether the peer has completed a handshake on this link.
    pub shook_hands: bool,
}

/// One slot's LAN direct link (v0.3 M3.2): a WireGuard link of its own beside the hub's, with
/// this device's key and overlay address, listening on [`Slot::direct_port`]. What comes in
/// through it reaches this device's overlay address and nothing else, as the hub would have it.
/// It is closed with [`close`](Self::close); the OS may keep one that is only dropped.
pub trait DirectLink: Send + 'static {
    /// Adds `peer`, or points it at another endpoint and keeps its session. Its traffic stays on
    /// the hub path.
    ///
    /// # Errors
    /// Returns why the OS refused.
    fn set_peer(
        &mut self,
        peer: &PeerSpec,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Forgets the peer with `key`, whose traffic is on the hub path; an unknown one is no error.
    ///
    /// # Errors
    /// Returns why the OS refused.
    fn remove_peer(
        &mut self,
        key: &WgPublicKey,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Reads every peer's counters.
    ///
    /// # Errors
    /// Returns why the OS could not be asked.
    fn stats(&self) -> impl Future<Output = Result<Vec<DirectPeerStats>, BackendError>> + Send;

    /// Sends the peer at the overlay `address` one small datagram through this link, whichever
    /// way its traffic goes. One that is lost is made up for by the next.
    fn probe(&self, address: Ipv4Addr);

    /// Sends the traffic for the overlay `address` through this link.
    ///
    /// # Errors
    /// Returns why it stays on the hub path.
    fn go_direct(
        &mut self,
        address: Ipv4Addr,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Sends the traffic for the overlay `address` to the hub again.
    ///
    /// # Errors
    /// Returns why it may still go through this link, which then has to be closed.
    fn go_hub(
        &mut self,
        address: Ipv4Addr,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Checks that the link and what limits its incoming traffic still stand, and restores the
    /// limit when another program removed it.
    ///
    /// # Errors
    /// Returns what is gone and could not be restored; the link must be closed then.
    fn check(&mut self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Removes the link; all its peers' traffic is on the hub path afterwards.
    ///
    /// # Errors
    /// Returns why something of it may be left.
    fn close(self) -> impl Future<Output = Result<(), BackendError>> + Send;
}

/// The direct link of a platform that has none: there is never one.
#[derive(Debug, Clone, Copy)]
pub enum NoDirectLink {}

impl DirectLink for NoDirectLink {
    async fn set_peer(&mut self, _peer: &PeerSpec) -> Result<(), BackendError> {
        match *self {}
    }

    async fn remove_peer(&mut self, _key: &WgPublicKey) -> Result<(), BackendError> {
        match *self {}
    }

    async fn stats(&self) -> Result<Vec<DirectPeerStats>, BackendError> {
        match *self {}
    }

    fn probe(&self, _address: Ipv4Addr) {
        match *self {}
    }

    async fn go_direct(&mut self, _address: Ipv4Addr) -> Result<(), BackendError> {
        match *self {}
    }

    async fn go_hub(&mut self, _address: Ipv4Addr) -> Result<(), BackendError> {
        match *self {}
    }

    async fn check(&mut self) -> Result<(), BackendError> {
        match *self {}
    }

    async fn close(self) -> Result<(), BackendError> {
        match self {}
    }
}

/// WireGuard on this OS: wireguard-go, WireGuard-NT or the kernel. One value drives the link of
/// one slot; [`at`](Self::at) gives the others (v0.3 M2.1).
pub trait TunnelBackend: Send + Sync + 'static {
    /// The slot's LAN direct link, [`NoDirectLink`] where there is none.
    type Direct: DirectLink;

    /// Opens the slot's LAN direct link as `link` says, beside the hub's link and with all its
    /// peers' traffic on the hub path. One an earlier run left is replaced. `link` has a peer:
    /// GotaTun listens only once it was built with one.
    ///
    /// # Errors
    /// Returns why it could not be opened, its limit on incoming traffic included; nothing of it
    /// is left then.
    fn open_direct(
        &self,
        link: &LinkSpec,
    ) -> impl Future<Output = Result<Self::Direct, BackendError>> + Send {
        let _ = link;
        async {
            Err(BackendError::new(
                "this system has no LAN direct link in this version",
            ))
        }
    }

    /// The link of `slot`, driven by the same program, folders and keeper.
    #[must_use]
    fn at(&self, slot: Slot) -> Self
    where
        Self: Sized;

    /// Brings the link up as `link` says, its hub at the slot's wgframe port, routing what
    /// `routes` says. Replaces the link that is up, which is also how the policy changes: that
    /// is a new WireGuard session.
    ///
    /// # Errors
    /// Returns why the interface could not come up.
    fn up(
        &self,
        link: &LinkSpec,
        routes: RoutePolicy,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Takes wg0 down; taking down an interface that is not up is not an error.
    ///
    /// # Errors
    /// Returns why the interface could not be removed.
    fn down(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Keeps the link an earlier run handed over when it is set as `link` says with `routes`, its
    /// peer session and the TCP sessions on its address included. Returns whether it was kept;
    /// `up` follows otherwise. One set up with the other policy is not kept.
    ///
    /// # Errors
    /// Returns why the OS could not be asked.
    fn adopt(
        &self,
        link: &LinkSpec,
        routes: RoutePolicy,
    ) -> impl Future<Output = Result<bool, BackendError>> + Send;

    /// Leaves wg0 up for the next run of the agent, where the OS lets it outlive this one;
    /// elsewhere takes it down as [`down`](Self::down) does. Returns whether it was left up.
    ///
    /// # Errors
    /// Returns why it could not be left or taken down.
    fn hand_over(&self) -> impl Future<Output = Result<bool, BackendError>> + Send;

    /// Reads wg0's state and counters.
    ///
    /// # Errors
    /// Returns why the OS could not be asked.
    fn stats(&self) -> impl Future<Output = Result<WireGuardStats, BackendError>> + Send;

    /// The interface the link is up on for `link`, or `None` when the OS cannot say. Pinned
    /// services' sockets are bound to it, so without it their flows are reset.
    fn interface(&self, link: &LinkSpec) -> Option<OverlayInterface> {
        let _ = link;
        None
    }

    /// Sends the hub, at `overlay`'s `.1`, one datagram through wg0, so that its WireGuard learns
    /// the endpoint of the stream that replaced the last one at once instead of at this device's
    /// next packet. A platform that cannot ignores it.
    ///
    /// # Errors
    /// Returns why the datagram could not be sent.
    fn nudge(&self, overlay: Overlay) -> impl Future<Output = Result<(), BackendError>> + Send {
        let _ = overlay;
        async { Ok(()) }
    }
}

/// The in-process transport: VLESS over REALITY or the CDN exit (M2.7). A clone is another
/// handle to the same transport.
pub trait Transport: Clone + Send + Sync + 'static {
    /// What wgframe opens its stream through, straight into the transport. Each restart of
    /// wgframe gets a clone.
    type Upstream: wgframe::Upstream + Clone;

    /// What the router sends a profile's VPN flows through (v0.3 M2.1).
    type RouterExit: Send + 'static;

    /// A transport of its own for another hub (v0.3 M2.1): it dials as this one does (the same
    /// socket protection), holds no exit, and reports no events.
    #[must_use]
    fn fresh(&self) -> Self;

    /// The router's way through this transport's exit.
    fn router_exit(&self) -> Self::RouterExit;

    /// How many dials through the exit have failed since the transport was made. A
    /// [`fresh`](Self::fresh) transport reports no events, so this is what says its exit may be
    /// down.
    fn dial_failures(&self) -> u32;

    /// Connects `exit`, replacing any exit connected before, and returns once a handshake has
    /// gone through. The agent also calls it to probe an exit that went down.
    ///
    /// # Errors
    /// Returns why the handshake failed.
    fn connect(
        &self,
        config: &TransportConfig,
        exit: Exit,
    ) -> impl Future<Output = Result<(), ExitFailure>> + Send;

    /// Whether `exit` still answers a handshake, asked on a connection of its own made the way
    /// the exit's dials are (the same adapter, the same socket protection), so the exit that is
    /// connected and its flows are not touched.
    ///
    /// # Errors
    /// Returns why the handshake failed.
    fn check_exit(
        &self,
        config: &TransportConfig,
        exit: Exit,
    ) -> impl Future<Output = Result<(), ExitFailure>> + Send;

    /// Drops the exit's connections; new flows are refused until the next connect.
    fn disconnect(&self) -> impl Future<Output = ()> + Send;

    /// Returns the opener wgframe uses for its stream.
    fn upstream(&self) -> Self::Upstream;

    /// Keeps every later dial to the exit, wgframe's stream and the agent's own direct fetches
    /// included, on the network adapter with interface `index`, or leaves the route to the OS for
    /// `None`. Connections already open keep the adapter they were made on.
    fn bind_adapter(&self, index: Option<u32>);

    /// Whether `exit` answers a handshake within `limit` through the adapter with interface
    /// `index`, tried on a connection of its own so that the exit that is connected keeps
    /// running meanwhile.
    fn probe_adapter(
        &self,
        config: &TransportConfig,
        exit: Exit,
        index: u32,
        limit: Duration,
    ) -> impl Future<Output = bool> + Send;
}

/// The agent's router and its TUN (M2.8).
pub trait Router: Send + Sync + 'static {
    /// A profile's way out, which the transport gives.
    type Exit;

    /// Gives each connected profile's VPN flows its own exit (v0.3 M2.1); a profile with none
    /// counts as down.
    fn set_exits(&self, exits: Vec<(ProfileId, Self::Exit)>);

    /// Switches to `plan`; a plan that needs no TUN takes it down.
    ///
    /// # Errors
    /// Returns why the TUN, its routes or its DNS could not be set.
    fn apply(&self, plan: &RouterPlan) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Ends the flows for a restart of the agent, leaving the TUN's routes and DNS for the next
    /// run where the OS keeps the TUN.
    ///
    /// # Errors
    /// Returns what could not be kept or removed.
    fn hand_over(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Whether the TUN is up; `None` while the plan needs none.
    fn tun_up(&self) -> Option<bool>;

    /// Resolves a name with the physical network's resolvers, past the TUN and the exit.
    ///
    /// # Errors
    /// Returns why no resolver gave an IPv4 address.
    fn resolve(
        &self,
        name: &DomainName,
    ) -> impl Future<Output = Result<Ipv4Addr, BackendError>> + Send;

    /// The physical network's default routes as last read, from memory.
    fn physical(&self) -> PhysicalPath;

    /// Names the WireGuard interface pinned services' sockets are bound to, or `None` once
    /// WireGuard is down. A router with no pinned services to carry needs nothing here.
    fn set_overlay_interface(
        &self,
        interface: Option<OverlayInterface>,
    ) -> impl Future<Output = ()> + Send {
        let _ = interface;
        async {}
    }

    /// Keeps the direct sockets on the network adapter with interface `index`, or on the physical
    /// path again for `None`; a router that makes none needs nothing here.
    fn set_adapter(&self, index: Option<u32>) -> impl Future<Output = ()> + Send {
        let _ = index;
        async {}
    }

    /// Answers for the peers in `names` from now on; a plan with `peer_names` makes the OS ask.
    fn set_peer_names(&self, names: PeerNames) {
        let _ = names;
    }

    /// How the OS gets the peers' names answered, which never changes.
    fn peer_naming(&self) -> PeerNaming {
        PeerNaming::Router
    }

    /// Says which adapters the applications with an exception use from now on; a router that
    /// tells no application apart needs nothing here.
    fn set_app_paths(&self, paths: AppPaths) {
        let _ = paths;
    }

    /// The adapters passed over now, each for one application whose connections failed through it.
    fn app_failures(&self) -> Vec<AppFailure> {
        Vec::new()
    }

    /// Places the process `pid`, which is user `uid`'s, in `group`, whose applications' rules it
    /// follows for as long as it lives (Linux: a cgroup). A router whose OS marks no
    /// application's traffic refuses.
    ///
    /// # Errors
    /// [`PlaceError::UnknownCaller`] when `pid` is gone or not `uid`'s; otherwise why the OS
    /// refused.
    fn place_process(
        &self,
        pid: u32,
        uid: u32,
        group: AppGroup,
    ) -> impl Future<Output = Result<(), PlaceError>> + Send {
        let _ = (pid, uid, group);
        async {
            Err(PlaceError::Failed(BackendError::new(
                "this platform places no processes",
            )))
        }
    }
}

/// Read-only checks of this device: who holds a port.
pub trait SystemProbe: Send + Sync + 'static {
    /// Reports the UDP `port` on loopback: free, held by this agent (`Listening`), or held by
    /// another program.
    fn udp_port(&self, port: u16) -> impl Future<Output = PortHealth> + Send;
}

/// What the transport and the router tell the agent about the exit and the TUN as it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// A dial or handshake through the exit failed, for a flow or for the transport itself.
    ExitFailed(ExitFailure),
    /// The exit's connection closed without an error, as a CDN WebSocket does on Cloudflare's
    /// idle timeout or a deploy.
    ExitClosed,
    /// The agent's TUN or wg0 disappeared.
    TunLost,
    /// The physical path may have changed: another network, a cable pulled, Wi-Fi back.
    NetworkChanged,
    /// The machine's network adapters changed: one came, went, lost its link or its route. Sent
    /// at once, where `NetworkChanged` waits for the network to settle, so the tunnel can leave a
    /// dead adapter in about a second.
    AdaptersChanged,
    /// The router passes an adapter over for an application that prefers it, or no longer does.
    AppPathsChanged,
}

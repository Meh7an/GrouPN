//! The parts the agent drives, each behind a trait so tests run on fakes and each OS (M2.3-M2.5)
//! plugs in its own: the transport (M2.7), the router (M2.8), WireGuard, and the system checks.

use std::net::Ipv4Addr;

use overlay_core::{RouterPlan, TransportConfig};
use router::PhysicalPath;
use shared::{ClientProfile, DomainName, Exit, ExitFailure, PortHealth, RuleListKind, Timestamp};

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
}

impl BackendError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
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
}

/// WireGuard on this OS: wireguard-go, WireGuard-NT or the kernel.
pub trait TunnelBackend: Send + Sync + 'static {
    /// Brings wg0 up for `profile`, its peer endpoint at wgframe's UDP port, routing what
    /// `routes` says. Replaces the wg0 that is up, which is also how the policy changes: that is
    /// a new WireGuard session.
    ///
    /// # Errors
    /// Returns why the interface could not come up.
    fn up(
        &self,
        profile: &ClientProfile,
        routes: RoutePolicy,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Takes wg0 down; taking down an interface that is not up is not an error.
    ///
    /// # Errors
    /// Returns why the interface could not be removed.
    fn down(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Keeps the wg0 an earlier run handed over when it is set for `profile` with `routes`, its
    /// peer session and the TCP sessions on its address included. Returns whether it was kept;
    /// `up` follows otherwise. One set up with the other policy is not kept.
    ///
    /// # Errors
    /// Returns why the OS could not be asked.
    fn adopt(
        &self,
        profile: &ClientProfile,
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

    /// The interface wg0 is up on for `profile`, or `None` when the OS cannot say. Pinned
    /// services' sockets are bound to it, so without it their flows are reset.
    fn interface(&self, profile: &ClientProfile) -> Option<OverlayInterface> {
        let _ = profile;
        None
    }
}

/// The in-process transport: VLESS over REALITY or the CDN exit (M2.7).
pub trait Transport: Send + Sync + 'static {
    /// What wgframe opens its stream through, straight into the transport. Each restart of
    /// wgframe gets a clone.
    type Upstream: wgframe::Upstream + Clone;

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

    /// Drops the exit's connections; new flows are refused until the next connect.
    fn disconnect(&self) -> impl Future<Output = ()> + Send;

    /// Returns the opener wgframe uses for its stream.
    fn upstream(&self) -> Self::Upstream;
}

/// The agent's router and its TUN (M2.8).
pub trait Router: Send + Sync + 'static {
    /// Switches to `plan`; a plan with no TUN routes takes the TUN down.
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

    /// Places the process `pid`, which is user `uid`'s, in the group whose applications follow
    /// the rules of `list` for as long as the process lives (Linux: a cgroup). A router whose OS
    /// marks no application's traffic refuses.
    ///
    /// # Errors
    /// [`PlaceError::UnknownCaller`] when `pid` is gone or not `uid`'s; otherwise why the OS
    /// refused.
    fn place_process(
        &self,
        pid: u32,
        uid: u32,
        list: RuleListKind,
    ) -> impl Future<Output = Result<(), PlaceError>> + Send {
        let _ = (pid, uid, list);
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
}

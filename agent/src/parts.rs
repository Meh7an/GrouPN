//! The parts the agent drives, each behind a trait so tests run on fakes and each OS (M2.3-M2.5)
//! plugs in its own: the transport (M2.7), the router (M2.8), WireGuard, and the system checks.

use std::net::Ipv4Addr;

use overlay_core::{RouterPlan, TransportConfig};
use router::PhysicalPath;
use shared::{ClientProfile, DomainName, Exit, ExitFailure, PortHealth, Timestamp};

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

/// WireGuard on this OS: wireguard-go, WireGuard-NT or the kernel.
pub trait TunnelBackend: Send + Sync + 'static {
    /// Brings wg0 up for `profile`, its peer endpoint at wgframe's UDP port.
    ///
    /// # Errors
    /// Returns why the interface could not come up.
    fn up(&self, profile: &ClientProfile) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Takes wg0 down; taking down an interface that is not up is not an error.
    ///
    /// # Errors
    /// Returns why the interface could not be removed.
    fn down(&self) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Keeps the wg0 an earlier run handed over when it is set for `profile`, its peer session
    /// and the TCP sessions on its address included. Returns whether it was kept; `up` follows
    /// otherwise.
    ///
    /// # Errors
    /// Returns why the OS could not be asked.
    fn adopt(
        &self,
        profile: &ClientProfile,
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

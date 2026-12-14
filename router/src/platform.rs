//! What the router needs from each OS (M2.3-M2.5): the TUN, its routes and DNS, and sockets that
//! stay on the physical network, or, for a pinned service, on the WireGuard interface.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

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

/// Everything the router wants set while its TUN is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkConfig {
    /// The networks routed into the TUN. IPv6 ones need the TUN to have an IPv6 address.
    pub tun_routes: Vec<Network>,
    /// The networks kept on the physical interface although a TUN route covers them.
    pub excluded_routes: Vec<Network>,
    /// The names sent to the router's resolver.
    pub dns: DnsCapture,
    /// The pinned addresses' `/32`s, which the platform must be able to route on the WireGuard
    /// interface at a high metric, below the TUN's own routes: where a socket bound to an
    /// interface with no route to its destination fails (Windows) this lets the pinned flows'
    /// sockets connect. Where the bound socket needs no route (Linux, macOS) the platform sets
    /// nothing. They are also in `tun_routes`, which is what takes the flows into the router.
    pub overlay_routes: Vec<Network>,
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

    /// The physical network's own DNS servers, never the router's resolver. Asked at each lookup,
    /// so it must answer from memory.
    fn resolvers(&self) -> Vec<SocketAddr>;

    /// The physical path as last read, updated whenever the platform sees it change, whether a
    /// TUN is open or not.
    fn physical(&self) -> watch::Receiver<PhysicalPath>;
}

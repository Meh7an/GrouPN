//! What the router needs from Android: the VpnService TUN, fixed at establish, and `protect`.

use std::{
    fmt, io,
    net::{Ipv4Addr, SocketAddr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use router::{
    NetworkConfig, PhysicalPath, Platform, TunConfig,
    socket2::{Domain, Socket},
};
use tokio::sync::{mpsc, watch};

use crate::{
    Host, TunRequest,
    tun::{Overlay, TunDevice, TunSlot},
};

/// GotaTun's packet buffers hold 4096 bytes, WireGuard's header and tag included, so a larger
/// datagram is cut and dropped.
pub const WIREGUARD_MTU: u16 = 4064;

/// Keeps sockets out of the VPN through `VpnService.protect`, counting each answer.
pub struct Protector {
    host: Arc<dyn Host>,
    pub protected: AtomicU64,
    pub refused: AtomicU64,
}

impl fmt::Debug for Protector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Protector")
            .field("protected", &self.protected)
            .field("refused", &self.refused)
            .finish_non_exhaustive()
    }
}

impl Protector {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self {
            host,
            protected: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }

    /// Asks Android to send `fd`'s traffic outside the VPN.
    ///
    /// # Errors
    /// Returns an error when the VpnService refuses, so the caller never sends into a loop.
    pub fn protect(&self, fd: RawFd) -> io::Result<()> {
        if self.host.protect(fd) {
            self.protected.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        self.refused.fetch_add(1, Ordering::Relaxed);
        Err(io::Error::other("VpnService refused to protect the socket"))
    }
}

/// The interface as Android establishes it: every address and route is fixed then, so the
/// router's plan must be known before the TUN opens.
#[derive(Debug, Clone)]
pub struct Interface {
    /// The device's overlay address and the overlay's prefix length.
    pub overlay_address: (Ipv4Addr, u8),
    pub routes: Vec<String>,
}

/// The router's platform on Android.
pub struct AndroidPlatform {
    host: Arc<dyn Host>,
    protector: Arc<Protector>,
    interface: Interface,
    overlay: Overlay,
    to_wireguard: mpsc::Sender<Vec<u8>>,
    slot: Arc<TunSlot>,
    resolvers: Vec<SocketAddr>,
    physical: watch::Sender<PhysicalPath>,
}

impl AndroidPlatform {
    pub fn new(
        host: Arc<dyn Host>,
        protector: Arc<Protector>,
        interface: Interface,
        overlay: Overlay,
        to_wireguard: mpsc::Sender<Vec<u8>>,
        slot: Arc<TunSlot>,
        resolvers: Vec<SocketAddr>,
    ) -> Self {
        Self {
            host,
            protector,
            interface,
            overlay,
            to_wireguard,
            slot,
            resolvers,
            physical: watch::Sender::new(PhysicalPath::default()),
        }
    }
}

impl Platform for AndroidPlatform {
    type Device = TunDevice;

    async fn open(&self, tun: &TunConfig) -> io::Result<TunDevice> {
        let (overlay_address, overlay_prefix) = self.interface.overlay_address;
        // The kernel takes the first address as every route's source, and the hub's WireGuard
        // accepts only the overlay address; the router answers whatever source a flow has.
        let request = TunRequest {
            addresses: vec![
                format!("{overlay_address}/{overlay_prefix}"),
                format!("{}/{}", tun.address, tun.prefix_len),
            ],
            routes: self.interface.routes.clone(),
            dns_servers: vec![tun.resolver.to_string()],
            mtu: tun.mtu.min(WIREGUARD_MTU),
        };
        let fd = self.host.open_tun(request);
        if fd < 0 {
            return Err(io::Error::other("VpnService refused to establish the TUN"));
        }
        // SAFETY: the host detached the descriptor from its ParcelFileDescriptor, so this is
        // its only owner from here on.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        TunDevice::new(
            fd,
            self.overlay.clone(),
            self.to_wireguard.clone(),
            &self.slot,
        )
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        // Excluded routes (the server's /32) are not set: every outgoing socket is protected
        // instead, which is what this spike tests.
        let missing: Vec<String> = wanted
            .tun_routes
            .iter()
            .map(ToString::to_string)
            .filter(|route| !self.interface.routes.contains(route))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "routes not established with the TUN: {}",
                missing.join(", ")
            ),
        ))
    }

    async fn clear(&self) -> io::Result<()> {
        Ok(())
    }

    async fn sweep(&self) -> io::Result<()> {
        Ok(())
    }

    fn bind(&self, socket: &Socket, _domain: Domain) -> io::Result<()> {
        self.protector.protect(socket.as_raw_fd())
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.resolvers.clone()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.physical.subscribe()
    }
}

impl fmt::Debug for AndroidPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AndroidPlatform")
            .field("interface", &self.interface)
            .finish_non_exhaustive()
    }
}

//! GotaTun as the agent's WireGuard: its UDP goes to wgframe on loopback, which needs no
//! `protect`, and its packets come from and go to the shared TUN.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use agent::parts::{BackendError, OverlayInterface, RoutePolicy, TunnelBackend, WireGuardStats};
use gotatun::{
    device::{Device, DeviceBuilder, Peer},
    udp::socket::UdpSocketFactory,
    x25519::{PublicKey, StaticSecret},
};
use router::Network;
use shared::{
    Ipv4Network, Overlay, Timestamp,
    tunnel::{LinkSpec, Slot},
};
use tokio::sync::{Mutex, mpsc};

use crate::{
    direct::GotaTunDirect,
    platform::Protector,
    tun::{OverlayRx, OverlayWants, Tun, TunWriter, WIREGUARD_MTU},
};

/// Packets waiting for a link's WireGuard; more are dropped, as a congested link would.
pub const OVERLAY_QUEUE: usize = 1024;
/// What the status names the overlay's interface: the VpnService TUN has no fixed name.
const INTERFACE_NAME: &str = "tun";

type Wireguard = Device<(UdpSocketFactory, TunWriter, OverlayRx)>;

/// One hub's WireGuard in this process, on the shared TUN.
pub struct GotaTun {
    tun: Arc<Tun>,
    slot: Slot,
    /// The first slot's wgframe endpoint; the other slots' ports follow it.
    base: SocketAddr,
    /// Keeps the LAN direct link's socket out of the VPN.
    protector: Arc<Protector>,
    device: Mutex<Option<Wireguard>>,
}

impl std::fmt::Debug for GotaTun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GotaTun")
            .field("slot", &self.slot)
            .field("frame", &self.frame())
            .finish_non_exhaustive()
    }
}

impl GotaTun {
    /// The first slot's WireGuard, whose peer is wgframe's endpoint `base`.
    pub fn new(tun: Arc<Tun>, base: SocketAddr, protector: Arc<Protector>) -> Self {
        Self {
            tun,
            slot: Slot::FIRST,
            base,
            protector,
            device: Mutex::new(None),
        }
    }

    /// The wgframe endpoint of the slot, where the agent has it listen.
    fn frame(&self) -> SocketAddr {
        let port = self.base.port() + u16::from(self.slot.index());
        SocketAddr::new(self.base.ip(), port)
    }

    async fn stop(&self, device: &mut Option<Wireguard>) {
        if let Some(running) = device.take() {
            running.stop().await;
        }
    }
}

impl TunnelBackend for GotaTun {
    type Direct = GotaTunDirect;

    async fn open_direct(&self, link: &LinkSpec) -> Result<GotaTunDirect, BackendError> {
        let (tun, protector) = (Arc::clone(&self.tun), Arc::clone(&self.protector));
        GotaTunDirect::open(tun, protector, self.slot, link).await
    }

    fn at(&self, slot: Slot) -> Self {
        Self {
            slot,
            ..Self::new(
                Arc::clone(&self.tun),
                self.base,
                Arc::clone(&self.protector),
            )
        }
    }

    async fn up(&self, link: &LinkSpec, routes: RoutePolicy) -> Result<(), BackendError> {
        let mut device = self.device.lock().await;
        self.stop(&mut device).await;
        let networks = overlay_networks(link);
        let address = link.address;
        let prefix_len = Overlay::PREFIX_LEN;
        let (to_wireguard, packets) = mpsc::channel(OVERLAY_QUEUE);
        let wants = OverlayWants {
            address,
            prefix_len,
            routes: match routes {
                RoutePolicy::Full => networks.clone(),
                RoutePolicy::PinnedOnly => Vec::new(),
            },
            split: networks.clone(),
        };
        self.tun
            .set_overlay(self.slot, Some((wants, to_wireguard)))
            .map_err(|error| BackendError::new(error.to_string()))?;
        match build(link, self.frame(), &self.tun, OverlayRx(packets)).await {
            Ok(running) => {
                *device = Some(running);
                Ok(())
            }
            Err(error) => {
                let _ = self.tun.set_overlay(self.slot, None);
                Err(error)
            }
        }
    }

    async fn down(&self) -> Result<(), BackendError> {
        let mut device = self.device.lock().await;
        self.stop(&mut device).await;
        self.tun
            .set_overlay(self.slot, None)
            .map_err(|error| BackendError::new(error.to_string()))
    }

    /// No interface outlives the process on Android, so there is never one to keep.
    async fn adopt(&self, _link: &LinkSpec, _routes: RoutePolicy) -> Result<bool, BackendError> {
        Ok(false)
    }

    async fn hand_over(&self) -> Result<bool, BackendError> {
        self.down().await.map(|()| false)
    }

    /// Up while the shared interface is open too: a lost one is opened again by the next `up`.
    async fn stats(&self) -> Result<WireGuardStats, BackendError> {
        let device = self.device.lock().await;
        let Some(running) = device.as_ref().filter(|_| self.tun.is_open()) else {
            return Ok(WireGuardStats::default());
        };
        let peer = running.peers().await.into_iter().next();
        let now = Timestamp::now();
        Ok(WireGuardStats {
            up: true,
            mtu: Some(WIREGUARD_MTU),
            latest_handshake: peer
                .as_ref()
                .and_then(|peer| peer.stats.last_handshake)
                .map(|age| handshake_at(now, age)),
            received_bytes: peer.as_ref().map_or(0, |peer| peer.stats.rx_bytes as u64),
            sent_bytes: peer.as_ref().map_or(0, |peer| peer.stats.tx_bytes as u64),
        })
    }

    /// The index is the slot: every hub is on the one interface, so what sets this link apart is
    /// the address its slot has there.
    fn interface(&self, _link: &LinkSpec) -> Option<OverlayInterface> {
        Some(OverlayInterface {
            index: u32::from(self.slot.index()),
            name: INTERFACE_NAME.to_owned(),
        })
    }
}

async fn build(
    link: &LinkSpec,
    frame: SocketAddr,
    tun: &Tun,
    packets: OverlayRx,
) -> Result<Wireguard, BackendError> {
    let hub = link
        .first_peer()
        .ok_or_else(|| BackendError::new("the link has no hub"))?;
    let allowed = hub
        .allowed
        .iter()
        .map(|network| network.to_string().parse())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| BackendError::new("an overlay network WireGuard cannot take"))?;
    let mut peer = Peer::new(PublicKey::from(*hub.public_key.as_bytes()))
        .with_endpoint(frame)
        .with_allowed_ips(allowed);
    peer.keepalive = hub.keepalive_secs;
    DeviceBuilder::new()
        .with_default_udp()
        .with_ip_pair(tun.writer(link.address), packets)
        .with_private_key(StaticSecret::from(*link.private_key.expose_bytes()))
        .with_peer(peer)
        .build()
        .await
        .map_err(|error| BackendError::new(format!("GotaTun did not start: {error}")))
}

/// The overlay, then the published subnets: what the hub's allowed IPs held before (v0.2).
fn overlay_networks(link: &LinkSpec) -> Vec<Network> {
    std::iter::once(link.overlay.network())
        .chain(link.subnets.iter().copied())
        .map(|network: Ipv4Network| Network {
            address: IpAddr::V4(network.network()),
            prefix_len: network.prefix_len(),
        })
        .collect()
}

fn handshake_at(now: Timestamp, age: Duration) -> Timestamp {
    let age = i64::try_from(age.as_secs()).unwrap_or(i64::MAX);
    Timestamp::from_unix_seconds(now.unix_seconds().saturating_sub(age))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_handshake_at_counts_back_from_now() {
        let now = Timestamp::from_unix_seconds(1_800_000_100);

        assert_eq!(
            handshake_at(now, Duration::from_secs(40)),
            Timestamp::from_unix_seconds(1_800_000_060)
        );
    }
}

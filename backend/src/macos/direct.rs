//! A LAN direct link on macOS (v0.3 M3.2): a second utun beside a hub's, with this device's key
//! and overlay address, whose WireGuard is GotaTun inside the agent. It listens on the slot's
//! direct port. A peer's traffic is moved onto it by a `/32` route alone.
//!
//! The utun is the agent's own, so it goes with its routes when the agent does, a crash included,
//! and the hub path returns by itself.
//!
//! WireGuard holds a peer to its own source address but not to a destination, and a Mac may
//! forward (Internet Sharing), so [`admits`] drops whatever is not for this device's overlay
//! address before it reaches the utun: the hub would not carry it either.

use std::{
    collections::BTreeSet,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use gotatun::{
    device::{Device, DeviceBuilder, Peer},
    packet::{Ip, Packet, PacketBufPool},
    tun::{IpRecv, IpSend, MtuWatcher},
    udp::{
        UdpTransportFactory, UdpTransportFactoryParams,
        socket::{UdpSocket, UdpSocketFactory},
    },
    x25519::{PublicKey, StaticSecret},
};
use router::Network;
use shared::{
    WgPublicKey,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use tokio::{io::unix::AsyncFd, sync::mpsc, task::spawn_blocking};
use tun_rs::{DeviceBuilder as UtunBuilder, SyncDevice};

use super::{
    platform::{delete_route, run_route},
    sys,
    wireguard::{Error, holder_of},
};
use crate::bsd_routes::Route;

/// The discard port, where a probe goes. The other side drops it, once WireGuard has counted it.
const DISCARD_PORT: u16 = 9;
const IPV4_HEADER: usize = 20;
const UDP_HEADER: usize = 8;
/// A probe carries one byte.
const PROBE_LEN: usize = IPV4_HEADER + UDP_HEADER + 1;
const UDP: u8 = 17;
/// Probes waiting for GotaTun; one that finds no room is made up for by the next.
const PROBE_QUEUE: usize = 64;
/// Packets taken from the utun at once.
const READ_BATCH: usize = 64;
const READ_BUFFER: usize = 65_535;

/// The utuns that are direct links now.
static OPEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Whether `name` is a LAN direct link's utun. It holds the same overlay address as its hub's
/// utun, so a search for the hub's by that address passes over it.
pub fn is_direct_link(name: &str) -> bool {
    open_links().contains(name)
}

/// Whether there is a direct link now, whose routes may stand where a hub's would go.
pub(super) fn any_open() -> bool {
    !open_links().is_empty()
}

fn open_links() -> MutexGuard<'static, BTreeSet<String>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A utun's place among the direct links, given up when it goes.
#[derive(Debug)]
struct Listed(String);

impl Listed {
    fn new(name: String) -> Self {
        open_links().insert(name.clone());
        Self(name)
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        open_links().remove(&self.0);
    }
}

/// A peer's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerStats {
    pub public_key: WgPublicKey,
    pub received_bytes: u64,
    pub shook_hands: bool,
}

/// An open direct link.
pub struct DirectLink {
    utun: Listed,
    device: Device<(LanUdp, Incoming, Outgoing)>,
    probes: mpsc::Sender<Vec<u8>>,
    address: Ipv4Addr,
    /// The phones, whose `/32` on the hub's utun gives way to this link's, and its MTU.
    phones: Vec<Ipv4Addr>,
    phone_mtu: u16,
    direct: BTreeSet<Ipv4Addr>,
}

impl std::fmt::Debug for DirectLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectLink")
            .field("utun", &self.utun.0)
            .finish_non_exhaustive()
    }
}

impl DirectLink {
    /// Opens `slot`'s direct link as `link` says. No traffic goes through it yet.
    ///
    /// # Errors
    /// Returns why the utun or its WireGuard could not be made; nothing of it is left then.
    pub async fn open(slot: Slot, link: &LinkSpec) -> Result<Self, Error> {
        let (address, mtu) = (link.address, link.mtu);
        let utun = spawn_blocking(move || open_utun(address, mtu))
            .await
            .map_err(|error| Error::system("opening the direct utun")(io::Error::other(error)))?
            .map_err(Error::system("opening the direct utun"))?;
        let name = utun
            .name()
            .map_err(Error::system("naming the direct utun"))?;
        let listed = Listed::new(name);
        let utun = Arc::new(utun);
        let (probes, queued) = mpsc::channel(PROBE_QUEUE);
        // SAFETY: the descriptor is the utun's own, which stays open and the same until the last
        // `Arc` goes, and the `AsyncFd` holds one.
        let reader = unsafe { AsyncFd::register(Arc::clone(&utun)) }
            .map_err(|error| Error::system("reading the direct utun")(error.into()))?;
        let outgoing = Outgoing {
            utun: reader,
            probes: queued,
            buffer: vec![0; READ_BUFFER],
            mtu,
        };
        let device = DeviceBuilder::new()
            .with_udp(LanUdp(UdpSocketFactory::default()))
            .with_ip_pair(Incoming { utun, address }, outgoing)
            .with_private_key(StaticSecret::from(*link.private_key.expose_bytes()))
            .with_listen_port(slot.direct_port().get())
            .with_peers(
                link.peers
                    .iter()
                    .map(peer)
                    .collect::<Result<Vec<_>, Error>>()?,
            )
            .build()
            .await
            .map_err(|error| Error::system("starting the direct link")(io::Error::other(error)))?;
        Ok(Self {
            utun: listed,
            device,
            probes,
            address,
            phones: link.capped.clone(),
            phone_mtu: link.capped_mtu,
            direct: BTreeSet::new(),
        })
    }

    /// Adds `spec`'s peer, or points it at another endpoint and keeps its session.
    ///
    /// # Errors
    /// Returns why GotaTun refused.
    pub async fn set_peer(&mut self, spec: &PeerSpec) -> Result<(), Error> {
        let new = peer(spec)?;
        let endpoint = SocketAddr::V4(spec.endpoint);
        self.device
            .write(async |device| {
                let key = new.public_key;
                let known = device
                    .modify_peer(&key, |peer| peer.set_endpoint(Some(endpoint)))
                    .await;
                if !known {
                    device.add_peer(new);
                }
            })
            .await
            .map_err(|error| Error::system("setting a direct peer")(io::Error::other(error)))
    }

    /// Forgets the peer with `key`; an unknown one is no error.
    ///
    /// # Errors
    /// Returns why GotaTun refused.
    pub async fn remove_peer(&mut self, key: &WgPublicKey) -> Result<(), Error> {
        let key = PublicKey::from(*key.as_bytes());
        self.device
            .write(async |device| {
                device.remove_peer(&key).await;
            })
            .await
            .map_err(|error| Error::system("removing a direct peer")(io::Error::other(error)))
    }

    /// Reads every peer's counters.
    pub async fn stats(&self) -> Vec<PeerStats> {
        let peers = self.device.read(async |device| device.peers().await).await;
        peers
            .into_iter()
            .map(|peer| PeerStats {
                public_key: WgPublicKey::from_bytes(*peer.peer.public_key.as_bytes()),
                received_bytes: u64::try_from(peer.stats.rx_bytes).unwrap_or(u64::MAX),
                shook_hands: peer.stats.last_handshake.is_some(),
            })
            .collect()
    }

    /// Sends the peer at the overlay `address` one datagram through the link, whichever way its
    /// traffic goes: it is given to GotaTun as if it had come from the utun.
    pub fn probe(&self, address: Ipv4Addr) {
        if self
            .probes
            .try_send(probe_packet(self.address, address))
            .is_err()
        {
            tracing::debug!(utun = %self.utun.0, "a probe was not sent");
        }
    }

    /// Routes the overlay `address` into the link. macOS keeps one route to an address, so a
    /// phone's on the hub's utun goes first.
    ///
    /// # Errors
    /// Returns why the route could not be set; the address stays on the hub's utun then.
    pub async fn go_direct(&mut self, address: Ipv4Addr) -> Result<(), Error> {
        let is_phone = self.phones.contains(&address);
        if is_phone && let Some(hub) = holder_of(self.address)? {
            delete_route(self.phone_route(address, &hub))
                .await
                .map_err(Error::system("taking a phone's route from the hub"))?;
        }
        if let Err(error) = run_route("add", host_route(address, &self.utun.0)).await {
            self.restore_phone(address).await;
            return Err(Error::system("routing a peer to the direct link")(error));
        }
        self.direct.insert(address);
        Ok(())
    }

    /// Takes the route of the overlay `address` out of the link, so the hub's utun carries it.
    ///
    /// # Errors
    /// Returns why the route could not be removed.
    pub async fn go_hub(&mut self, address: Ipv4Addr) -> Result<(), Error> {
        delete_route(host_route(address, &self.utun.0))
            .await
            .map_err(Error::system("routing a peer to the hub"))?;
        self.direct.remove(&address);
        self.restore_phone(address).await;
        Ok(())
    }

    /// Puts a phone's route back on the hub's utun. Without it the phone is still reached by the
    /// overlay's route, at an MTU its packets do not fit.
    async fn restore_phone(&self, address: Ipv4Addr) {
        if !self.phones.contains(&address) {
            return;
        }
        let restored = match holder_of(self.address) {
            Ok(Some(hub)) => run_route("add", self.phone_route(address, &hub)).await,
            // The hub's link is down, and sets its own routes when it is up again.
            Ok(None) => Ok(()),
            Err(error) => Err(io::Error::other(error)),
        };
        if let Err(error) = restored {
            tracing::warn!(%error, "restoring a phone's route on the hub's utun failed");
        }
    }

    fn phone_route(&self, address: Ipv4Addr, hub: &str) -> Route {
        Route {
            mtu: Some(u32::from(self.phone_mtu)),
            ..host_route(address, hub)
        }
    }

    /// Checks that the utun stands. What limits its incoming traffic is this process' own.
    ///
    /// # Errors
    /// Returns that the utun is gone.
    pub fn check(&self) -> Result<(), Error> {
        sys::interface_index(&self.utun.0)
            .map(drop)
            .map_err(Error::system("finding the direct utun"))
    }

    /// Takes every peer back to the hub's utun, then closes the link and its utun.
    ///
    /// # Errors
    /// Returns why a route may be left; it goes with the utun all the same.
    pub async fn close(mut self) -> Result<(), Error> {
        let mut result = Ok(());
        for address in std::mem::take(&mut self.direct) {
            if let Err(error) = self.go_hub(address).await {
                result = Err(error);
            }
        }
        self.device.stop().await;
        result
    }
}

/// A utun with the overlay address as a `/32` pointing at itself, and no routes.
fn open_utun(address: Ipv4Addr, mtu: u16) -> io::Result<SyncDevice> {
    let utun = UtunBuilder::new()
        .ipv4(address, 32, Some(address))
        .mtu(mtu)
        .associate_route(false)
        .build_sync()?;
    utun.set_nonblocking(true)?;
    Ok(utun)
}

fn host_route(address: Ipv4Addr, utun: &str) -> Route {
    Route::on_interface(
        Network {
            address: IpAddr::V4(address),
            prefix_len: 32,
        },
        utun,
    )
}

fn peer(spec: &PeerSpec) -> Result<Peer, Error> {
    let allowed = spec
        .allowed
        .iter()
        .map(|network| network.to_string().parse())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| Error::system("reading a direct peer")(io::Error::other(error)))?;
    Ok(Peer::new(PublicKey::from(*spec.public_key.as_bytes()))
        .with_endpoint(SocketAddr::V4(spec.endpoint))
        .with_allowed_ips(allowed))
}

/// GotaTun's UDP socket on IPv4 alone: the LAN direct path has no IPv6.
struct LanUdp(UdpSocketFactory);

impl UdpTransportFactory for LanUdp {
    type Send = UdpSocket;
    type Recv = UdpSocket;

    async fn bind(
        &mut self,
        params: &UdpTransportFactoryParams,
    ) -> io::Result<(Self::Send, Self::Recv)> {
        let params = UdpTransportFactoryParams {
            addr: Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            ..params.clone()
        };
        self.0.bind(&params).await
    }
}

/// What GotaTun decrypted, into the utun.
struct Incoming {
    utun: Arc<SyncDevice>,
    address: Ipv4Addr,
}

impl IpSend for Incoming {
    /// A packet the utun has no room for is dropped, as a link would.
    async fn send(&mut self, packet: Packet<Ip>) -> io::Result<()> {
        let packet = packet.into_bytes();
        if admits(&packet, self.address)
            && let Err(error) = self.utun.send(&packet)
        {
            tracing::debug!(%error, "a packet from a direct peer was dropped");
        }
        Ok(())
    }
}

/// What this device sends into the utun, and the probes, for GotaTun to encrypt.
struct Outgoing {
    utun: AsyncFd<Arc<SyncDevice>>,
    probes: mpsc::Receiver<Vec<u8>>,
    buffer: Vec<u8>,
    mtu: u16,
}

impl IpRecv for Outgoing {
    async fn recv<'a>(
        &'a mut self,
        _pool: &mut PacketBufPool,
    ) -> io::Result<impl Iterator<Item = Packet<Ip>> + Send + 'a> {
        let mut packets = Vec::new();
        while packets.is_empty() {
            tokio::select! {
                Some(probe) = self.probes.recv() => packets.extend(ip_packet(&probe)),
                ready = self.utun.readable() => {
                    let mut ready = ready?;
                    let buffer = &mut self.buffer;
                    while packets.len() < READ_BATCH {
                        match ready.try_io(|utun| utun.get_ref().recv(buffer)) {
                            Ok(Ok(len)) => packets.extend(ip_packet(&buffer[..len])),
                            Ok(Err(error)) => return Err(error),
                            Err(_would_block) => break,
                        }
                    }
                }
            }
        }
        Ok(packets.into_iter())
    }

    fn mtu(&self) -> MtuWatcher {
        MtuWatcher::new(self.mtu)
    }
}

fn ip_packet(bytes: &[u8]) -> Option<Packet<Ip>> {
    Packet::<[u8]>::copy_from(bytes).try_into_ip().ok()
}

/// Whether a peer's `packet` may enter this device: an IPv4 packet to its overlay address `own`,
/// and no probe, which has done its work when WireGuard counted it.
fn admits(packet: &[u8], own: Ipv4Addr) -> bool {
    let Some(header) = packet.first_chunk::<IPV4_HEADER>() else {
        return false;
    };
    header[0] >> 4 == 4 && header[16..20] == own.octets() && !is_probe(packet)
}

fn is_probe(packet: &[u8]) -> bool {
    packet.len() == PROBE_LEN
        && packet[0] == 0x45
        && packet[9] == UDP
        && packet[22..24] == DISCARD_PORT.to_be_bytes()
}

/// An IPv4 packet with one byte of UDP from `source` to `destination`'s discard port. The UDP
/// checksum is left at zero, which IPv4 allows.
fn probe_packet(source: Ipv4Addr, destination: Ipv4Addr) -> Vec<u8> {
    let mut packet = vec![0_u8; PROBE_LEN];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&(PROBE_LEN as u16).to_be_bytes());
    packet[8] = 64;
    packet[9] = UDP;
    packet[12..16].copy_from_slice(&source.octets());
    packet[16..20].copy_from_slice(&destination.octets());
    let checksum = header_checksum(&packet[..IPV4_HEADER]);
    packet[10..12].copy_from_slice(&checksum.to_be_bytes());
    packet[20..22].copy_from_slice(&DISCARD_PORT.to_be_bytes());
    packet[22..24].copy_from_slice(&DISCARD_PORT.to_be_bytes());
    packet[24..26].copy_from_slice(&((PROBE_LEN - IPV4_HEADER) as u16).to_be_bytes());
    packet
}

fn header_checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = header
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u32::from(u16::from_be_bytes(*pair)))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 22);
    const PEER: Ipv4Addr = Ipv4Addr::new(10, 66, 0, 12);

    /// An IPv4 TCP header from the peer to `destination`.
    fn packet(destination: Ipv4Addr) -> Vec<u8> {
        let mut packet = vec![0_u8; 40];
        packet[0] = 0x45;
        packet[9] = 6;
        packet[12..16].copy_from_slice(&PEER.octets());
        packet[16..20].copy_from_slice(&destination.octets());
        packet
    }

    #[test]
    fn test_only_packets_to_this_devices_own_address_are_admitted() {
        assert!(admits(&packet(OWN), OWN));
        for other in [
            Ipv4Addr::new(10, 66, 0, 1),
            Ipv4Addr::new(192, 168, 1, 20),
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::BROADCAST,
        ] {
            assert!(!admits(&packet(other), OWN), "{other}");
        }
    }

    #[test]
    fn test_ipv6_and_short_packets_are_not_admitted() {
        let mut v6 = packet(OWN);
        v6[0] = 0x60;
        assert!(!admits(&v6, OWN));
        assert!(!admits(&packet(OWN)[..19], OWN));
        assert!(!admits(&[], OWN));
    }

    #[test]
    fn test_a_probe_has_a_valid_header_and_ends_at_the_other_side() {
        let probe = probe_packet(PEER, OWN);

        assert_eq!(header_checksum(&probe[..IPV4_HEADER]), 0);
        assert!(ip_packet(&probe).is_some());
        assert!(!admits(&probe, OWN));
        let mut wake_on_lan = probe.clone();
        wake_on_lan.push(0);
        assert!(admits(&wake_on_lan, OWN), "only the probe itself");
    }

    #[test]
    fn test_a_listed_utun_is_a_direct_link_until_it_goes() {
        let listed = Listed::new("utun4242".to_owned());
        assert!(is_direct_link("utun4242") && any_open());
        drop(listed);
        assert!(!is_direct_link("utun4242"));
    }
}

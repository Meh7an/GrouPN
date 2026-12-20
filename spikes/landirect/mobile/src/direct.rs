//! The direct link beside the agent's hub (v0.3 M0.2): a GotaTun device on the shared TUN with
//! the device's own key and overlay address, listening for LAN peers on a protected UDP socket,
//! one peer per LAN device allowed that device's /32 only. Probes and the tracker are the
//! desktop spike's: a probe packet to each peer every interval goes straight into the direct
//! device, and a peer whose received bytes grow gets its /32 split to the direct device; one
//! whose bytes stop for `dead` goes back to the hub's WireGuard.
//!
//! It is set up from `<state dir>/landirect/`: `self.groupn` (this device's bundle, for its key
//! and address) and `peers.txt`, one setting a line: `peer key=KEY,overlay=ADDR,lan=IP:PORT`,
//! `listen PORT`, `probe SECS`, `dead SECS`.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    os::fd::AsRawFd,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use gotatun::{
    device::{Device, DeviceBuilder, Peer},
    udp::{
        UdpTransportFactory, UdpTransportFactoryParams,
        socket::{UdpSocket, UdpSocketFactory},
    },
    x25519::{PublicKey, StaticSecret},
};
use router::Network;
use shared::{ClientProfile, WgPublicKey};
use tokio::{sync::mpsc, task::JoinHandle};
use tracing::{info, warn};

use crate::{
    platform::Protector,
    tracker::{Promote, Sample, Switch, Tracker},
    tun::{OverlayRx, Tun, TunWriter},
    wireguard::OVERLAY_QUEUE,
};

const DIRECT_PORT: u16 = 51830;
const PROBE_PORT: u16 = 51831;
const PROBE_PAYLOAD: &[u8] = b"landirect probe";
const POLL_EVERY: Duration = Duration::from_secs(1);
const STATUS_EVERY: Duration = Duration::from_secs(5);
const PROMOTE: u32 = 2;

type DirectDevice = Device<(ProtectedUdp, TunWriter, OverlayRx)>;

/// A LAN device as `peers.txt` names it.
#[derive(Debug, Clone)]
struct PeerSpec {
    key: WgPublicKey,
    overlay: Ipv4Addr,
    lan: SocketAddrV4,
}

/// The direct link as `landirect/` describes it.
#[derive(Debug)]
pub struct Config {
    profile: ClientProfile,
    peers: Vec<PeerSpec>,
    listen: u16,
    probe: Duration,
    dead: Duration,
}

impl Config {
    /// Reads `landirect/` in `state_dir`; `None` when it is absent or refused (logged).
    pub fn read(state_dir: &Path) -> Option<Self> {
        let folder = state_dir.join("landirect");
        let bundle = std::fs::read(folder.join("self.groupn")).ok()?;
        let settings = std::fs::read_to_string(folder.join("peers.txt")).ok()?;
        match Self::parse(&bundle, &settings) {
            Ok(config) => Some(config),
            Err(error) => {
                warn!(%error, "the direct link's settings were refused");
                None
            }
        }
    }

    fn parse(bundle: &[u8], settings: &str) -> Result<Self, String> {
        let profile =
            shared::bundle::BundleFile::read(bundle).map_err(|error| error.to_string())?;
        let mut config = Self {
            profile,
            peers: Vec::new(),
            listen: DIRECT_PORT,
            probe: Duration::from_secs(2),
            dead: Duration::from_secs(6),
        };
        let mut dead = None;
        for line in settings
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let value = value.trim();
            match key {
                "peer" => config.peers.push(peer_spec(value)?),
                "listen" => config.listen = value.parse().map_err(|_| "listen needs a port")?,
                "probe" => config.probe = seconds(value)?,
                "dead" => dead = Some(seconds(value)?),
                other => return Err(format!("unknown setting {other:?}")),
            }
        }
        config.dead = dead.unwrap_or(config.probe * 3);
        if config.peers.is_empty() {
            return Err("no peer".to_owned());
        }
        Ok(config)
    }
}

fn seconds(text: &str) -> Result<Duration, String> {
    text.parse::<u64>()
        .ok()
        .filter(|&secs| secs > 0)
        .map(Duration::from_secs)
        .ok_or_else(|| format!("{text:?} is not a number of seconds"))
}

fn peer_spec(text: &str) -> Result<PeerSpec, String> {
    let mut key = None;
    let mut overlay = None;
    let mut lan = None;
    for part in text.split(',') {
        let (name, value) = part
            .split_once('=')
            .ok_or_else(|| format!("{part:?} is not KEY=VALUE"))?;
        match name {
            "key" => key = value.parse().ok(),
            "overlay" => overlay = value.parse().ok(),
            "lan" => lan = value.parse().ok(),
            other => return Err(format!("unknown peer key {other:?}")),
        }
    }
    Ok(PeerSpec {
        key: key.ok_or("a peer needs a valid key=")?,
        overlay: overlay.ok_or("a peer needs a valid overlay=")?,
        lan: lan.ok_or("a peer needs a valid lan=")?,
    })
}

/// GotaTun's own UDP sockets, each handed to the VpnService's `protect` before use: the LAN
/// may sit under the TUN's routes, and the direct link's packets must never enter the VPN.
struct ProtectedUdp {
    inner: UdpSocketFactory,
    protector: Arc<Protector>,
}

impl UdpTransportFactory for ProtectedUdp {
    type Send = UdpSocket;
    type Recv = UdpSocket;

    async fn bind(
        &mut self,
        params: &UdpTransportFactoryParams,
    ) -> io::Result<(Self::Send, Self::Recv)> {
        let (send, receive) = self.inner.bind(params).await?;
        self.protector.protect(send.socket().as_raw_fd())?;
        Ok((send, receive))
    }
}

/// The running direct link.
pub struct Direct {
    device: Arc<DirectDevice>,
    task: JoinHandle<()>,
}

impl std::fmt::Debug for Direct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Direct").finish_non_exhaustive()
    }
}

impl Direct {
    /// Builds the device on a protected socket, splits nothing to it yet, and starts probing.
    ///
    /// # Errors
    /// Returns why GotaTun did not start.
    pub async fn start(
        config: &Config,
        protector: Arc<Protector>,
        tun: &Arc<Tun>,
    ) -> Result<Self, String> {
        let address = config.profile.peer.address();
        let peers = config
            .peers
            .iter()
            .map(|peer| {
                let allowed = format!("{}/32", peer.overlay)
                    .parse()
                    .map_err(|_| format!("{} is not an address GotaTun takes", peer.overlay))?;
                Ok(Peer::new(PublicKey::from(*peer.key.as_bytes()))
                    .with_endpoint(SocketAddr::V4(peer.lan))
                    .with_allowed_ips([allowed]))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let (to_device, packets) = mpsc::channel(OVERLAY_QUEUE);
        let device = DeviceBuilder::new()
            .with_udp(ProtectedUdp {
                inner: UdpSocketFactory::default(),
                protector,
            })
            .with_ip_pair(tun.writer(), OverlayRx(packets))
            .with_private_key(StaticSecret::from(
                *config.profile.wg_private_key.expose_bytes(),
            ))
            .with_listen_port(config.listen)
            .with_peers(peers)
            .build()
            .await
            .map_err(|error| format!("GotaTun did not start the direct link: {error}"))?;
        let device = Arc::new(device);
        tun.set_direct(Some((&[], to_device.clone())));
        info!(%address, port = config.listen, peers = config.peers.len(), "direct link up");
        let task = tokio::spawn(track(
            Arc::clone(&device),
            Arc::clone(tun),
            to_device,
            address,
            config.peers.clone(),
            config.probe,
            config.dead,
        ));
        Ok(Self { device, task })
    }

    /// Stops probing, takes the split back, then stops the device.
    pub async fn stop(self, tun: &Tun) {
        self.task.abort();
        let _ = self.task.await;
        tun.set_direct(None);
        match Arc::try_unwrap(self.device) {
            Ok(device) => device.stop().await,
            Err(_) => warn!("the direct device is still shared; left to drop"),
        }
    }
}

async fn track(
    device: Arc<DirectDevice>,
    tun: Arc<Tun>,
    to_device: mpsc::Sender<Vec<u8>>,
    address: Ipv4Addr,
    peers: Vec<PeerSpec>,
    probe: Duration,
    dead: Duration,
) {
    info!(
        probe_secs = probe.as_secs(),
        dead_secs = dead.as_secs(),
        "tracking"
    );
    let mut tracker = Tracker::new(peers.len(), dead, Promote::Growths(PROMOTE), Instant::now());
    let mut probes = tokio::time::interval(probe);
    let mut polls = tokio::time::interval(POLL_EVERY);
    let mut status = tokio::time::interval(STATUS_EVERY);
    loop {
        tokio::select! {
            _ = probes.tick() => {
                for peer in &peers {
                    let _ = to_device.try_send(probe_packet(address, peer.overlay));
                }
            }
            _ = polls.tick() => {
                let stats = device.peers().await;
                let samples: Vec<Option<Sample>> = peers
                    .iter()
                    .map(|peer| {
                        stats
                            .iter()
                            .find(|stat| stat.peer.public_key.as_bytes() == peer.key.as_bytes())
                            .map(|stat| Sample {
                                received: stat.stats.rx_bytes as u64,
                                handshake_unix: u64::from(stat.stats.last_handshake.is_some()),
                            })
                    })
                    .collect();
                let switches = tracker.observe(&samples, Instant::now());
                if switches.is_empty() {
                    continue;
                }
                for switch in &switches {
                    match *switch {
                        Switch::Direct(index) => {
                            info!(peer = %peers[index].overlay, "SWITCH direct");
                        }
                        Switch::Hub(index) => info!(peer = %peers[index].overlay, "SWITCH hub"),
                    }
                }
                let direct: Vec<Network> = peers
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| tracker.is_direct(*index))
                    .map(|(_, peer)| Network {
                        address: IpAddr::V4(peer.overlay),
                        prefix_len: 32,
                    })
                    .collect();
                tun.set_direct(Some((&direct, to_device.clone())));
            }
            _ = status.tick() => {
                for stat in device.peers().await {
                    info!(
                        endpoint = ?stat.peer.endpoint,
                        handshake = ?stat.stats.last_handshake,
                        rx = stat.stats.rx_bytes,
                        tx = stat.stats.tx_bytes,
                        "direct peer"
                    );
                }
            }
        }
    }
}

/// An IPv4/UDP packet from this device's overlay address to the peer's probe port. The UDP
/// checksum is left at zero, which IPv4 allows.
fn probe_packet(source: Ipv4Addr, destination: Ipv4Addr) -> Vec<u8> {
    let udp_len = 8 + PROBE_PAYLOAD.len();
    let total = 20 + udp_len;
    let mut packet = vec![0u8; total];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&u16::try_from(total).unwrap_or(u16::MAX).to_be_bytes());
    packet[8] = 64;
    packet[9] = 17;
    packet[12..16].copy_from_slice(&source.octets());
    packet[16..20].copy_from_slice(&destination.octets());
    let checksum = header_checksum(&packet[..20]);
    packet[10..12].copy_from_slice(&checksum.to_be_bytes());
    packet[20..22].copy_from_slice(&PROBE_PORT.to_be_bytes());
    packet[22..24].copy_from_slice(&PROBE_PORT.to_be_bytes());
    packet[24..26].copy_from_slice(&u16::try_from(udp_len).unwrap_or(u16::MAX).to_be_bytes());
    packet[28..].copy_from_slice(PROBE_PAYLOAD);
    packet
}

fn header_checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = header
        .chunks(2)
        .map(|pair| u32::from(u16::from_be_bytes([pair[0], pair[1]])))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_probe_packet_has_a_valid_header_checksum() {
        let packet = probe_packet(Ipv4Addr::new(10, 66, 0, 16), Ipv4Addr::new(10, 66, 0, 12));

        assert_eq!(packet.len(), 20 + 8 + PROBE_PAYLOAD.len());
        assert_eq!(header_checksum(&packet[..20]), 0);
        assert_eq!(&packet[16..20], &[10, 66, 0, 12]);
        assert_eq!(u16::from_be_bytes([packet[22], packet[23]]), PROBE_PORT);
    }

    #[test]
    fn test_peer_spec_and_seconds_read_the_settings() {
        let settings = "probe 5\npeer key=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=,\
                        overlay=10.66.0.12,lan=10.211.55.5:51830\n";

        assert_eq!(seconds("5"), Ok(Duration::from_secs(5)));
        assert!(seconds("0").is_err());
        let peer = peer_spec(settings.lines().nth(1).unwrap().trim_start_matches("peer "));
        assert_eq!(peer.unwrap().lan.port(), 51830);
    }
}

//! A LAN direct link on Android (v0.3 M3.2b): a second GotaTun beside a hub's, with the same key
//! and overlay address, whose socket Android keeps out of the VPN. Both are on the one TUN, which
//! gives the direct one the packets of each peer whose traffic was moved.
//!
//! It is there only while the phone is in use ([`while_in_use`]): its probes would keep the radio
//! awake, and a phone that sleeps cannot notice a LAN that went away.

use std::{
    collections::BTreeSet,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::fd::AsRawFd,
    sync::Arc,
    time::Duration,
};

use agent::parts::{BackendError, DirectLink, DirectPeerStats};
use gotatun::{
    device::{Device, DeviceBuilder, Peer},
    udp::{
        UdpTransportFactory, UdpTransportFactoryParams,
        socket::{UdpSocket, UdpSocketFactory},
    },
    x25519::{PublicKey, StaticSecret},
};
use shared::{
    WgPublicKey,
    direct::LanAddress,
    lan_packet,
    tunnel::{LinkSpec, PeerSpec, Slot},
};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep_until},
};
use tracing::debug;

use crate::{
    platform::Protector,
    tun::{DirectWriter, OverlayRx, Tun},
    wireguard::OVERLAY_QUEUE,
};

/// How long the direct links outlast the screen, so that a glance away does not end them.
const SCREEN_OFF_FOR: Duration = Duration::from_secs(60);

/// An open direct link.
pub struct GotaTunDirect {
    tun: Arc<Tun>,
    slot: Slot,
    device: Device<(ProtectedUdp, DirectWriter, OverlayRx)>,
    /// What the device encrypts: the TUN's packets and the probes.
    outgoing: mpsc::Sender<Vec<u8>>,
    address: Ipv4Addr,
    direct: BTreeSet<Ipv4Addr>,
}

impl std::fmt::Debug for GotaTunDirect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GotaTunDirect")
            .field("slot", &self.slot)
            .finish_non_exhaustive()
    }
}

impl GotaTunDirect {
    /// Opens `slot`'s direct link as `link` says, on a socket `protector` keeps out of the VPN.
    ///
    /// # Errors
    /// Returns why GotaTun did not start; nothing of it is left then.
    pub async fn open(
        tun: Arc<Tun>,
        protector: Arc<Protector>,
        slot: Slot,
        link: &LinkSpec,
    ) -> Result<Self, BackendError> {
        let (outgoing, packets) = mpsc::channel(OVERLAY_QUEUE);
        let udp = ProtectedUdp {
            inner: UdpSocketFactory::default(),
            protector,
        };
        let device = DeviceBuilder::new()
            .with_udp(udp)
            .with_ip_pair(DirectWriter(tun.writer(link.address)), OverlayRx(packets))
            .with_private_key(StaticSecret::from(*link.private_key.expose_bytes()))
            .with_listen_port(slot.direct_port().get())
            .with_peers(link.peers.iter().map(peer).collect::<Result<Vec<_>, _>>()?)
            .build()
            .await
            .map_err(|error| failed("the direct link did not start", error))?;
        Ok(Self {
            tun,
            slot,
            device,
            outgoing,
            address: link.address,
            direct: BTreeSet::new(),
        })
    }

    fn split(&self) {
        self.tun
            .set_direct(self.slot, self.direct.clone(), &self.outgoing);
    }
}

impl DirectLink for GotaTunDirect {
    async fn set_peer(&mut self, spec: &PeerSpec) -> Result<(), BackendError> {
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
            .map_err(|error| failed("setting a direct peer failed", error))
    }

    async fn remove_peer(&mut self, key: &WgPublicKey) -> Result<(), BackendError> {
        let key = PublicKey::from(*key.as_bytes());
        self.device
            .write(async |device| {
                device.remove_peer(&key).await;
            })
            .await
            .map_err(|error| failed("removing a direct peer failed", error))
    }

    async fn stats(&self) -> Result<Vec<DirectPeerStats>, BackendError> {
        let peers = self.device.read(async |device| device.peers().await).await;
        Ok(peers
            .into_iter()
            .map(|peer| DirectPeerStats {
                public_key: WgPublicKey::from_bytes(*peer.peer.public_key.as_bytes()),
                received_bytes: u64::try_from(peer.stats.rx_bytes).unwrap_or(u64::MAX),
                shook_hands: peer.stats.last_handshake.is_some(),
            })
            .collect())
    }

    fn probe(&self, address: Ipv4Addr) {
        let probe = lan_packet::probe(self.address, address);
        if self.outgoing.try_send(probe).is_err() {
            debug!(slot = %self.slot, "a probe was not sent");
        }
    }

    async fn go_direct(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        self.direct.insert(address);
        self.split();
        Ok(())
    }

    async fn go_hub(&mut self, address: Ipv4Addr) -> Result<(), BackendError> {
        self.direct.remove(&address);
        self.split();
        Ok(())
    }

    /// The link and what limits its incoming traffic are this process' own.
    async fn check(&mut self) -> Result<(), BackendError> {
        Ok(())
    }

    async fn close(mut self) -> Result<(), BackendError> {
        self.direct.clear();
        self.split();
        self.device.stop().await;
        Ok(())
    }
}

fn peer(spec: &PeerSpec) -> Result<Peer, BackendError> {
    let allowed = spec
        .allowed
        .iter()
        .map(|network| network.to_string().parse())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| failed("reading a direct peer failed", error))?;
    Ok(Peer::new(PublicKey::from(*spec.public_key.as_bytes()))
        .with_endpoint(SocketAddr::V4(spec.endpoint))
        .with_allowed_ips(allowed))
}

fn failed(what: &str, error: impl std::fmt::Display) -> BackendError {
    BackendError::new(format!("{what}: {error}"))
}

/// GotaTun's UDP socket, on IPv4 alone, which Android keeps out of the VPN: the LAN may lie under
/// the VPN's routes, and what the link sends must never enter it.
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
        let params = UdpTransportFactoryParams {
            addr: Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            ..params.clone()
        };
        let (send, receive) = self.inner.bind(&params).await?;
        self.protector.protect(send.socket().as_raw_fd())?;
        Ok((send, receive))
    }
}

/// Since when the phone is not in use.
#[derive(Debug, Default)]
struct Usage {
    /// When the time after the screen went off is over; `None` while the screen is on.
    ends: Option<Instant>,
}

impl Usage {
    /// Whether the phone is out of use `now`, with the screen on or off as `screen_on` says.
    fn is_over(&mut self, screen_on: bool, now: Instant) -> bool {
        if screen_on {
            self.ends = None;
            return false;
        }
        *self.ends.get_or_insert(now + SCREEN_OFF_FOR) <= now
    }
}

/// Passes `lans` on to `in_use` while `screen` is on and for [`SCREEN_OFF_FOR`] after; then the
/// phone has no LAN address, which withdraws it from the hubs and closes the links.
pub async fn while_in_use(
    mut lans: watch::Receiver<Vec<LanAddress>>,
    mut screen: watch::Receiver<bool>,
    in_use: watch::Sender<Vec<LanAddress>>,
) {
    let mut usage = Usage::default();
    loop {
        let is_over = usage.is_over(*screen.borrow_and_update(), Instant::now());
        let lans_now = lans.borrow_and_update().clone();
        let shown = if is_over { Vec::new() } else { lans_now };
        in_use.send_if_modified(|current| {
            let changed = *current != shown;
            *current = shown;
            changed
        });
        let changed = tokio::select! {
            changed = lans.changed() => changed,
            changed = screen.changed() => changed,
            () = async {
                match usage.ends.filter(|_| !is_over) {
                    Some(ends) => sleep_until(ends).await,
                    None => std::future::pending().await,
                }
            } => Ok(()),
        };
        if changed.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        os::{fd::IntoRawFd, unix::net::UnixStream},
        sync::Mutex,
    };

    use shared::{Overlay, WgPrivateKey};
    use tokio::time::timeout;

    use super::*;
    use crate::{Host, LogLevel, TunRequest, tun::OverlayWants};

    #[derive(Default)]
    struct FakeHost {
        protected: Mutex<BTreeSet<i32>>,
        far_ends: Mutex<Vec<UnixStream>>,
    }

    impl Host for FakeHost {
        fn protect(&self, fd: i32) -> bool {
            self.protected.lock().unwrap().insert(fd)
        }

        fn tunnel_index(&self) -> u32 {
            0
        }

        fn open_tun(&self, _request: TunRequest) -> i32 {
            let (near, far) = UnixStream::pair().unwrap();
            far.set_nonblocking(true).unwrap();
            self.far_ends.lock().unwrap().push(far);
            near.into_raw_fd()
        }

        fn log(&self, _level: LogLevel, _target: String, _message: String) {}
    }

    struct Phone {
        host: Arc<FakeHost>,
        tun: Arc<Tun>,
        link: LinkSpec,
        slot: Slot,
        _hub: mpsc::Receiver<Vec<u8>>,
    }

    impl Phone {
        /// The phone `10.66.0.<host>` with its hub up, whose direct port is `slot`'s.
        fn new(host: u8, slot: u8) -> Self {
            let address = Ipv4Addr::new(10, 66, 0, host);
            let app = Arc::new(FakeHost::default());
            let tun = Tun::new(Arc::clone(&app) as Arc<dyn Host>).unwrap();
            let slot = Slot::new(slot).unwrap();
            let overlay = "10.66.0.0/24".parse().unwrap();
            let (to_hub, hub) = mpsc::channel(8);
            let wants = OverlayWants {
                address,
                prefix_len: 24,
                routes: vec![overlay],
                split: vec![overlay],
            };
            tun.set_overlay(slot, Some((wants, to_hub))).unwrap();
            let link = LinkSpec {
                private_key: WgPrivateKey::from_bytes([host; 32]),
                address,
                overlay: Overlay::DEFAULT,
                mtu: 1420,
                peers: Vec::new(),
                subnets: Vec::new(),
                capped: Vec::new(),
                capped_mtu: 1420,
                forwards: false,
            };
            Self {
                host: app,
                tun,
                link,
                slot,
                _hub: hub,
            }
        }

        /// This phone as a peer reached on this machine's loopback.
        fn as_peer(&self) -> PeerSpec {
            let secret = StaticSecret::from(*self.link.private_key.expose_bytes());
            PeerSpec::direct(
                WgPublicKey::from_bytes(*PublicKey::from(&secret).as_bytes()),
                std::net::SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.slot.direct_port().get()),
                self.link.address,
            )
        }

        async fn open(&self, peer: PeerSpec) -> GotaTunDirect {
            let host = Arc::clone(&self.host) as Arc<dyn Host>;
            let protector = Arc::new(Protector::new(host));
            let link = LinkSpec {
                peers: vec![peer],
                ..self.link.clone()
            };
            GotaTunDirect::open(Arc::clone(&self.tun), protector, self.slot, &link)
                .await
                .unwrap()
        }

        fn far_end(&self) -> UnixStream {
            let far_ends = self.host.far_ends.lock().unwrap();
            far_ends.last().unwrap().try_clone().unwrap()
        }
    }

    async fn received(link: &GotaTunDirect) -> u64 {
        link.stats().await.unwrap()[0].received_bytes
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_two_phones_probe_each_other_and_then_talk_past_the_hub() {
        use std::io::{Read, Write};

        // Slots no other test and no agent on this machine listens on.
        let (one, two) = (Phone::new(201, 6), Phone::new(202, 7));
        let mut from = one.open(two.as_peer()).await;
        let mut to = two.open(one.as_peer()).await;
        to.remove_peer(&one.as_peer().public_key).await.unwrap();
        to.set_peer(&one.as_peer()).await.unwrap();
        assert_eq!(one.host.protected.lock().unwrap().len(), 1);

        let heard = async {
            while received(&to).await == 0 || received(&from).await == 0 {
                from.probe(two.link.address);
                to.probe(one.link.address);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(Duration::from_secs(10), heard).await.unwrap();
        assert!(from.stats().await.unwrap()[0].shook_hands);
        assert!(two.far_end().read(&mut [0; 64]).is_err(), "no probe enters");

        from.go_direct(two.link.address).await.unwrap();
        let mut packet = lan_packet::probe(one.link.address, two.link.address);
        packet.push(7);
        packet[3] = 30;
        packet[10..12].copy_from_slice(&[0, 0]);
        one.far_end().write_all(&packet).unwrap();
        let mut buffer = [0; 64];
        let arrives = async {
            loop {
                match two.far_end().read(&mut buffer) {
                    Ok(len) => return len,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        };
        let len = timeout(Duration::from_secs(5), arrives).await.unwrap();
        assert_eq!(buffer[..len], packet);

        from.close().await.unwrap();
        to.close().await.unwrap();
    }

    #[test]
    fn test_the_phone_is_out_of_use_a_minute_after_its_screen_goes_off() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut usage = Usage::default();

        assert!(!usage.is_over(true, at(0)));
        assert!(!usage.is_over(false, at(100)));
        assert!(!usage.is_over(false, at(159)), "asked again, no new minute");
        assert!(usage.is_over(false, at(160)));
        assert!(!usage.is_over(true, at(200)));
        assert!(!usage.is_over(false, at(210)), "a new minute");
        assert!(usage.is_over(false, at(270)));
    }

    #[tokio::test]
    async fn test_a_phone_in_use_shows_its_lan_addresses_until_the_core_ends() {
        let home: Vec<LanAddress> = vec!["192.168.1.20/24".parse().unwrap()];
        let away: Vec<LanAddress> = vec!["192.168.7.20/24".parse().unwrap()];
        let (lans, lans_seen) = watch::channel(home.clone());
        let (screen, screen_seen) = watch::channel(true);
        let (sender, mut in_use) = watch::channel(Vec::new());
        let running = tokio::spawn(while_in_use(lans_seen, screen_seen, sender));
        in_use.changed().await.unwrap();
        assert_eq!(*in_use.borrow_and_update(), home);

        screen.send_replace(false);
        lans.send_replace(away.clone());
        in_use.changed().await.unwrap();
        assert_eq!(*in_use.borrow_and_update(), away, "still in its minute");

        drop(lans);
        running.await.unwrap();
        assert!(
            in_use.changed().await.is_err(),
            "it ends with the phone's core"
        );
    }
}

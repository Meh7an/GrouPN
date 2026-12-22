//! One connected run: the transport with protected sockets, wgframe on loopback, GotaTun on the
//! overlay's packets, and the router on everything else, in that order.

use std::{
    net::{Ipv4Addr, SocketAddr},
    os::fd::AsRawFd,
    sync::{Arc, atomic::Ordering},
};

use anyhow::{Context, Result, bail};
use gotatun::{
    device::{Device, DeviceBuilder, Peer},
    udp::socket::UdpSocketFactory,
    x25519::{PublicKey, StaticSecret},
};
use overlay_core::{Mode, RouterInput, RouterPlan, TransportConfig, TunnelState, WhenDown};
use router::{Network, Router};
use shared::{
    ClientProfile, DomainMatch, Exit, ProfileId, RoutingRule, RuleListKind, RuleLists,
    bundle::BundleFile,
};
use tokio::{
    net::TcpSocket,
    sync::{mpsc, watch},
    task::JoinHandle,
};
use transport::{Bind, Client};
use wgframe::{ClientConfig, StreamStatus};

use crate::{
    Host, Stats,
    platform::{AndroidPlatform, Interface, Protector, WIREGUARD_MTU},
    tun::{Overlay, OverlayRx, TunSlot, TunWriter},
    vpn::{FrameUpstream, VpnExit},
};

const KEEPALIVE_SECS: u16 = 25;
const OVERLAY_QUEUE: usize = 1024;

type Wireguard = Device<(UdpSocketFactory, TunWriter, OverlayRx)>;

/// Everything one start brought up; [`Session::stop`] takes it down in reverse.
pub struct Session {
    transport: Client,
    frame: JoinHandle<()>,
    wireguard: Wireguard,
    router: Router<AndroidPlatform, VpnExit>,
    protector: Arc<Protector>,
    stream: watch::Receiver<StreamStatus>,
    relay: JoinHandle<()>,
}

impl Session {
    /// Connects with the lab bundle's profile and opens the TUN through `host`.
    ///
    /// # Errors
    /// Returns the first step that failed; what was already up is dropped.
    pub async fn start(
        bundle: &str,
        host: Arc<dyn Host>,
        resolvers: &[String],
        direct_names: &[String],
    ) -> Result<Self> {
        let profile = BundleFile::read(bundle.as_bytes()).context("reading the bundle")?;
        let mut rules = RuleLists::new();
        for name in direct_names {
            let rule = RoutingRule::parse(name, DomainMatch::WithSubdomains)
                .with_context(|| format!("reading the direct name {name:?}"))?;
            rules.add(RuleListKind::Never, rule)?;
        }
        let resolvers = resolvers
            .iter()
            .map(|text| {
                text.parse()
                    .map(|address: Ipv4Addr| SocketAddr::from((address, 53)))
            })
            .collect::<Result<Vec<_>, _>>()
            .context("reading the physical network's resolvers")?;
        host.log(format!(
            "physical resolvers {resolvers:?}, direct names {direct_names:?}"
        ));
        let protector = Arc::new(Protector::new(Arc::clone(&host)));

        let (events, transport_events) = mpsc::channel(16);
        let transport = Client::new(Some(events));
        let bind_protector = Arc::clone(&protector);
        let bind: Bind =
            Arc::new(move |socket: &TcpSocket, _| bind_protector.protect(socket.as_raw_fd()));
        transport.set_bind(Some(bind));
        transport
            .connect(&TransportConfig::new(&profile), Exit::Reality)
            .await
            .context("connecting the transport to the hub")?;
        host.log("transport connected".to_owned());

        let loopback = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let frame = wgframe::Client::bind(ClientConfig::new(
            loopback,
            FrameUpstream(transport.clone()),
        ))
        .await
        .context("binding wgframe's endpoint")?;
        let frame_address = frame.local_addr()?;
        let stream = frame.status();
        let frame_host = Arc::clone(&host);
        let frame = tokio::spawn(async move {
            let Err(error) = frame.run().await;
            frame_host.log(format!("wgframe stopped: {error}"));
        });

        let overlay_networks = overlay_networks(&profile)?;
        let (to_wireguard, overlay_packets) = mpsc::channel(OVERLAY_QUEUE);
        let slot = Arc::new(TunSlot::default());
        let wireguard = start_wireguard(
            &profile,
            &overlay_networks,
            frame_address,
            TunWriter(Arc::clone(&slot)),
            OverlayRx {
                packets: overlay_packets,
                mtu: WIREGUARD_MTU,
            },
        )
        .await?;

        let plan = RouterPlan::new(RouterInput {
            lists: &rules,
            mode: Mode::Internet,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: Some(ProfileId::of(&profile)),
            others_up: &[],
            hub_addresses: &[profile.server.address],
            pins: &[],
            apps_capture_all: false,
        });
        let mut routes = plan.tun_routes.clone();
        routes.extend(overlay_networks.iter().map(ToString::to_string));
        let overlay_prefix = overlay_networks
            .first()
            .map_or(32, |network| network.prefix_len);
        let platform = AndroidPlatform::new(
            Arc::clone(&host),
            Arc::clone(&protector),
            Interface {
                overlay_address: (profile.address(), overlay_prefix),
                routes,
            },
            Overlay::new(overlay_networks.iter().filter_map(ipv4_network)),
            to_wireguard,
            slot,
            resolvers,
        );
        let (router_events, router_events_rx) = mpsc::channel(4);
        let router = Router::new(platform, VpnExit(transport.clone()), router_events);
        router.apply(&plan).await.context("opening the TUN")?;
        host.log("router up".to_owned());

        let relay = tokio::spawn(relay_events(host, transport_events, router_events_rx));
        Ok(Self {
            transport,
            frame,
            wireguard,
            router,
            protector,
            stream,
            relay,
        })
    }

    /// Takes the TUN down first, so nothing is left writing into a closed descriptor.
    pub async fn stop(self) {
        let off = RouterPlan::new(RouterInput {
            lists: &RuleLists::new(),
            mode: Mode::Off,
            tunnel: TunnelState::Down,
            when_down: WhenDown::Wait,
            exit: None,
            others_up: &[],
            hub_addresses: &[],
            pins: &[],
            apps_capture_all: false,
        });
        let _ = self.router.apply(&off).await;
        self.wireguard.stop().await;
        self.frame.abort();
        self.relay.abort();
        self.transport.disconnect();
    }

    pub async fn stats(&self) -> Stats {
        let peer = self.wireguard.peers().await.into_iter().next();
        let stream = *self.stream.borrow();
        Stats {
            tun_up: self.router.tun_up().unwrap_or(false),
            last_handshake_secs: peer
                .as_ref()
                .and_then(|peer| peer.stats.last_handshake)
                .map(|age| age.as_secs_f64()),
            wireguard_rx_bytes: peer.as_ref().map_or(0, |peer| peer.stats.rx_bytes as u64),
            wireguard_tx_bytes: peer.as_ref().map_or(0, |peer| peer.stats.tx_bytes as u64),
            stream_open: stream.open,
            streams_opened: stream.opened,
            protected: self.protector.protected.load(Ordering::Relaxed),
            protect_refused: self.protector.refused.load(Ordering::Relaxed),
            ..Stats::default()
        }
    }
}

async fn start_wireguard(
    profile: &ClientProfile,
    overlay_networks: &[Network],
    frame_address: SocketAddr,
    tun_writer: TunWriter,
    overlay_rx: OverlayRx,
) -> Result<Wireguard> {
    let allowed = overlay_networks
        .iter()
        .map(|network| network.to_string().parse())
        .collect::<Result<Vec<_>, _>>()
        .context("reading the overlay's networks for WireGuard")?;
    let mut peer = Peer::new(PublicKey::from(*profile.server.wg_public_key.as_bytes()))
        .with_endpoint(frame_address)
        .with_allowed_ips(allowed);
    peer.keepalive = Some(KEEPALIVE_SECS);
    DeviceBuilder::new()
        .with_default_udp()
        .with_ip_pair(tun_writer, overlay_rx)
        .with_private_key(StaticSecret::from(*profile.wg_private_key.expose_bytes()))
        .with_peer(peer)
        .build()
        .await
        .context("starting GotaTun")
}

fn overlay_networks(profile: &ClientProfile) -> Result<Vec<Network>> {
    let networks = profile
        .lan_routes
        .iter()
        .map(|network| network.to_string().parse())
        .collect::<Result<Vec<Network>, _>>()?;
    if networks.is_empty() {
        bail!("the bundle has no overlay network");
    }
    Ok(networks)
}

fn ipv4_network(network: &Network) -> Option<(Ipv4Addr, u8)> {
    match network.address {
        std::net::IpAddr::V4(address) => Some((address, network.prefix_len)),
        std::net::IpAddr::V6(_) => None,
    }
}

async fn relay_events(
    host: Arc<dyn Host>,
    mut transport: mpsc::Receiver<transport::Event>,
    mut router: mpsc::Receiver<router::Event>,
) {
    loop {
        let line = tokio::select! {
            Some(event) = transport.recv() => format!("transport: {event:?}"),
            Some(event) = router.recv() => format!("router: {event:?}"),
            else => return,
        };
        host.log(line);
    }
}

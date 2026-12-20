//! The hub as this process holds it: its transport, its wgframe bridge on a loopback port, and
//! the WireGuard link whose only peer is the hub. Device-to-device traffic goes this way until a
//! peer's /32 is routed into the direct link.

use std::{
    fmt, io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use anyhow::Context;
use overlay_core::TransportConfig;
use shared::{
    ClientProfile, Exit, Ipv4Network, WgPrivateKey, bundle::BundleFile, method::OVERLAY_PREFIX_LEN,
};
use tokio::{
    io::{ReadHalf, WriteHalf},
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tracing::{info, warn};
use transport::{Client, Event, Stream};
use wgframe::StreamStatus;

use crate::{
    args::HubSpec,
    wireguard::{self, Drivers, LinkConfig, PeerConfig},
};

/// The hub link's name.
pub const LINK: &str = "landirect-hub";

const KEEPALIVE_SECS: u16 = 25;
const CONNECT_TRIES: u32 = 30;
const CONNECT_RETRY: Duration = Duration::from_secs(2);

/// The bundle, read, with the overlay address the command line may replace.
#[derive(Debug)]
pub struct Place {
    pub profile: ClientProfile,
    pub server: SocketAddrV4,
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    pub allowed: Vec<Ipv4Network>,
    pub frame: u16,
}

impl Place {
    /// Reads the bundle and applies `--dial` and `--overlay`.
    ///
    /// # Errors
    /// Returns an unreadable bundle or a malformed overlay.
    pub fn read(spec: &HubSpec) -> anyhow::Result<Self> {
        let bytes = std::fs::read(&spec.bundle)
            .with_context(|| format!("reading {}", spec.bundle.display()))?;
        let profile = BundleFile::read(&bytes)?;
        let reality = TransportConfig::new(&profile).reality;
        let server = spec
            .dial
            .unwrap_or_else(|| SocketAddrV4::new(reality.server, reality.server_port));
        let (address, prefix_len) = spec
            .overlay
            .unwrap_or((profile.peer.address(), OVERLAY_PREFIX_LEN));
        let allowed = match spec.overlay {
            Some(_) => vec![Ipv4Network::new(
                wireguard::mask(address, prefix_len),
                prefix_len,
            )?],
            None => profile.lan_routes.clone(),
        };
        Ok(Self {
            profile,
            server,
            address,
            prefix_len,
            allowed,
            frame: spec.frame,
        })
    }

    pub fn private_key(&self) -> &WgPrivateKey {
        &self.profile.wg_private_key
    }
}

/// The running hub path.
pub struct Hub {
    client: Client,
    frame_status: watch::Receiver<StreamStatus>,
    frame: JoinHandle<()>,
    events: JoinHandle<()>,
    pub link: wireguard::Link,
}

impl fmt::Debug for Hub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hub")
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

impl Hub {
    /// Connects the transport, starts the wgframe bridge, then brings up the hub link; with
    /// `lan`, the link also listens on that port and holds those LAN peers (Windows).
    ///
    /// # Errors
    /// Returns the step that failed.
    pub async fn start(
        place: &Place,
        drivers: &Drivers,
        lan: Option<(u16, &[PeerConfig])>,
    ) -> anyhow::Result<Self> {
        let mut config = TransportConfig::new(&place.profile);
        config.reality.server = *place.server.ip();
        config.reality.server_port = place.server.port();
        let (event_tx, event_rx) = mpsc::channel(64);
        let client = Client::new(Some(event_tx));
        let events = tokio::spawn(log_events(event_rx));
        connect(&client, &config).await?;

        let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, place.frame));
        let frame =
            wgframe::Client::bind(wgframe::ClientConfig::new(listen, Frames(client.clone())))
                .await
                .with_context(|| format!("binding wgframe on {listen}"))?;
        let frame_status = frame.status();
        let frame = tokio::spawn(async move {
            let Err(error) = frame.run().await;
            warn!(%error, "wgframe stopped");
        });

        let mut peers = vec![PeerConfig {
            key: place.profile.server.wg_public_key,
            endpoint: SocketAddrV4::new(Ipv4Addr::LOCALHOST, place.frame),
            keepalive: KEEPALIVE_SECS,
            allowed: place.allowed.clone(),
        }];
        peers.extend(
            lan.iter()
                .flat_map(|(_, lan_peers)| lan_peers.iter().cloned()),
        );
        let link = wireguard::up(
            &LinkConfig {
                name: LINK,
                private_key: place.private_key(),
                listen_port: lan.map(|(port, _)| port),
                address: place.address,
                prefix_len: place.prefix_len,
                peers: &peers,
                routes: &place.allowed,
                mtu: place.profile.node_mtu,
            },
            drivers,
        )
        .await
        .context("bringing up the hub link")?;
        info!(server = %place.server, address = %place.address, link = %link.name, "hub up");
        Ok(Self {
            client,
            frame_status,
            frame,
            events,
            link,
        })
    }

    /// One line for the status log.
    pub async fn status(&self) -> String {
        let frame = *self.frame_status.borrow();
        let wg = wireguard::peers(&self.link).await.first().map_or_else(
            || "no peer".to_owned(),
            |peer| {
                format!(
                    "hs {} rx {} tx {}",
                    wireguard::age(peer.handshake_unix),
                    peer.received,
                    peer.sent
                )
            },
        );
        format!(
            "hub frame open={} opened={} stalls={} wg {wg}",
            frame.open, frame.opened, frame.stalls
        )
    }

    /// Takes the link down, then stops the bridge and the transport.
    pub async fn stop(self) {
        wireguard::down(&self.link).await;
        self.frame.abort();
        self.client.disconnect();
        self.events.abort();
    }
}

async fn connect(client: &Client, config: &TransportConfig) -> anyhow::Result<()> {
    let mut tries = 0;
    loop {
        tries += 1;
        match client.connect(config, Exit::Reality).await {
            Ok(()) => return Ok(()),
            Err(error) if tries < CONNECT_TRIES => {
                warn!(%error, tries, "the hub did not answer; retrying");
                tokio::time::sleep(CONNECT_RETRY).await;
            }
            Err(error) => return Err(error).context("the hub did not answer"),
        }
    }
}

async fn log_events(mut events: mpsc::Receiver<Event>) {
    while let Some(event) = events.recv().await {
        warn!(?event, "transport event");
    }
}

/// wgframe's stream through the hub's transport.
struct Frames(Client);

impl fmt::Display for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the hub's wgframe through its transport")
    }
}

impl wgframe::Upstream for Frames {
    type Reader = ReadHalf<Stream>;
    type Writer = WriteHalf<Stream>;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        Ok(tokio::io::split(self.0.open_frame().await?))
    }
}

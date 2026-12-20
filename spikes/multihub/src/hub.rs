//! One hub as this process holds it: its transport (the exit), its wgframe bridge on its own
//! loopback port, and its own WireGuard link with its own overlay subnet.

use std::{
    fmt, io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::Context;
use overlay_core::TransportConfig;
use shared::{Exit, Ipv4Network, bundle::BundleFile, method::OVERLAY_PREFIX_LEN};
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
    wireguard::{self, Drivers, LinkConfig},
};

const CONNECT_TRIES: u32 = 30;
const CONNECT_RETRY: Duration = Duration::from_secs(2);

/// A running hub.
pub struct Hub {
    pub name: String,
    pub client: Client,
    pub server: SocketAddrV4,
    frame_status: watch::Receiver<StreamStatus>,
    frame: JoinHandle<()>,
    events: JoinHandle<()>,
    failures: Arc<AtomicU64>,
    link: wireguard::Link,
}

impl fmt::Debug for Hub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hub")
            .field("name", &self.name)
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

impl Hub {
    /// Connects the hub's exit, starts its wgframe bridge, then brings up its link.
    ///
    /// # Errors
    /// Returns the step that failed.
    pub async fn start(spec: &HubSpec, drivers: &Drivers) -> anyhow::Result<Self> {
        let bytes = std::fs::read(&spec.bundle)
            .with_context(|| format!("reading {}", spec.bundle.display()))?;
        let profile = BundleFile::read(&bytes)?;
        let mut config = TransportConfig::new(&profile);
        if let Some(dial) = spec.dial {
            config.reality.server = *dial.ip();
            config.reality.server_port = dial.port();
        }
        let server = SocketAddrV4::new(config.reality.server, config.reality.server_port);
        let (event_tx, event_rx) = mpsc::channel(64);
        let client = Client::new(Some(event_tx));
        let failures = Arc::new(AtomicU64::new(0));
        let events = tokio::spawn(log_events(
            spec.name.clone(),
            event_rx,
            Arc::clone(&failures),
        ));
        connect(&spec.name, &client, &config).await?;

        let listen = SocketAddr::from((Ipv4Addr::LOCALHOST, spec.frame_port));
        let frame =
            wgframe::Client::bind(wgframe::ClientConfig::new(listen, Frames(client.clone())))
                .await
                .with_context(|| format!("binding wgframe on {listen}"))?;
        let frame_status = frame.status();
        let name = spec.name.clone();
        let frame = tokio::spawn(async move {
            let Err(error) = frame.run().await;
            warn!(hub = %name, %error, "wgframe stopped");
        });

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
        let link = wireguard::up(
            &LinkConfig {
                name: &spec.link,
                private_key: &profile.wg_private_key,
                hub_key: &profile.server.wg_public_key,
                frame_port: spec.frame_port,
                address,
                prefix_len,
                allowed: &allowed,
                mtu: profile.node_mtu,
            },
            drivers,
        )
        .await
        .with_context(|| format!("bringing up link {}", spec.link))?;
        info!(hub = %spec.name, %server, %address, prefix_len, link = %spec.link, "hub up");
        Ok(Self {
            name: spec.name.clone(),
            client,
            server,
            frame_status,
            frame,
            events,
            failures,
            link,
        })
    }

    /// One line for the status log.
    pub async fn status(&self) -> String {
        let frame = *self.frame_status.borrow();
        format!(
            "{} exit-failures {} frame open={} opened={} stalls={} failing={} wg {}",
            self.name,
            self.failures.load(Ordering::Relaxed),
            frame.open,
            frame.opened,
            frame.stalls,
            frame.failures,
            wireguard::stats(&self.link).await
        )
    }

    /// Takes the link down, then stops the bridge and the exit.
    pub async fn stop(self) {
        wireguard::down(&self.link).await;
        self.frame.abort();
        self.client.disconnect();
        self.events.abort();
    }
}

async fn connect(name: &str, client: &Client, config: &TransportConfig) -> anyhow::Result<()> {
    let mut tries = 0;
    loop {
        tries += 1;
        match client.connect(config, Exit::Reality).await {
            Ok(()) => return Ok(()),
            Err(error) if tries < CONNECT_TRIES => {
                warn!(hub = %name, %error, tries, "the exit did not answer; retrying");
                tokio::time::sleep(CONNECT_RETRY).await;
            }
            Err(error) => return Err(error).context("the exit did not answer"),
        }
    }
}

async fn log_events(name: String, mut events: mpsc::Receiver<Event>, failures: Arc<AtomicU64>) {
    while let Some(event) = events.recv().await {
        if matches!(event, Event::ExitFailed(_)) {
            failures.fetch_add(1, Ordering::Relaxed);
        }
        warn!(hub = %name, ?event, "exit event");
    }
}

/// wgframe's stream through one hub's exit.
struct Frames(Client);

impl fmt::Display for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the hub's wgframe through its exit")
    }
}

impl wgframe::Upstream for Frames {
    type Reader = ReadHalf<Stream>;
    type Writer = WriteHalf<Stream>;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        Ok(tokio::io::split(self.0.open_frame().await?))
    }
}

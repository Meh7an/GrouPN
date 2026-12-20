//! The second hub beside the agent's: its own protected transport, its wgframe bridge on its own
//! loopback port, and its own GotaTun device on the shared TUN, with its own overlay subnet.
//!
//! It is set up from `<state dir>/multihub/`: `second.groupn` (the hub's bundle) and `hub.txt`,
//! one setting a line: `dial IP:PORT`, `overlay ADDR/LEN`, `frame PORT`, `via RULE` (sent
//! through this hub's exit) and `keep RULE` (captured, left with the agent's hub).

use std::{
    fmt, io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    os::fd::AsRawFd,
    path::Path,
    sync::Arc,
    time::Duration,
};

use overlay_core::TransportConfig;
use router::Network;
use shared::{ClientProfile, DomainMatch, Exit, RoutingRule, RuleListKind, RuleLists};
use tokio::{
    io::{ReadHalf, WriteHalf},
    net::TcpSocket,
    sync::mpsc,
    task::JoinHandle,
};
use tracing::{info, warn};
use transport::{Bind, Client, Stream};

use crate::{
    platform::Protector,
    tun::{OverlayRx, OverlayWants, Tun},
    wireguard::{OVERLAY_QUEUE, Wireguard, build},
};

const CONNECT_TRIES: u32 = 15;
const CONNECT_RETRY: Duration = Duration::from_secs(2);
const STATUS_EVERY: Duration = Duration::from_secs(5);

/// The second hub as `multihub/` describes it.
#[derive(Debug)]
pub struct Config {
    profile: ClientProfile,
    dial: Option<SocketAddrV4>,
    address: Ipv4Addr,
    prefix_len: u8,
    frame_port: u16,
    pub via: Vec<String>,
    keep: Vec<String>,
}

impl Config {
    /// Reads `multihub/` in `state_dir`; `None` when it is absent or unreadable (logged).
    pub fn read(state_dir: &Path) -> Option<Self> {
        let folder = state_dir.join("multihub");
        let bundle = std::fs::read(folder.join("second.groupn")).ok()?;
        let settings = std::fs::read_to_string(folder.join("hub.txt")).ok()?;
        match Self::parse(&bundle, &settings) {
            Ok(config) => Some(config),
            Err(error) => {
                warn!(%error, "the second hub's settings were refused");
                None
            }
        }
    }

    fn parse(bundle: &[u8], settings: &str) -> Result<Self, String> {
        let profile =
            shared::bundle::BundleFile::read(bundle).map_err(|error| error.to_string())?;
        let mut config = Self {
            address: profile.peer.address(),
            prefix_len: shared::method::OVERLAY_PREFIX_LEN,
            profile,
            dial: None,
            frame_port: 51822,
            via: Vec::new(),
            keep: Vec::new(),
        };
        for line in settings
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let (key, value) = line
                .split_once(' ')
                .ok_or_else(|| format!("{line:?} is not KEY VALUE"))?;
            let value = value.trim();
            match key {
                "dial" => config.dial = Some(value.parse().map_err(|_| "dial needs IP:PORT")?),
                "overlay" => {
                    let (address, prefix_len) =
                        value.split_once('/').ok_or("overlay needs ADDR/LEN")?;
                    config.address = address.parse().map_err(|_| "a bad overlay address")?;
                    config.prefix_len = prefix_len.parse().map_err(|_| "a bad prefix")?;
                }
                "frame" => config.frame_port = value.parse().map_err(|_| "frame needs a port")?,
                "via" => config.via.push(value.to_owned()),
                "keep" => config.keep.push(value.to_owned()),
                other => return Err(format!("unknown setting {other:?}")),
            }
        }
        Ok(config)
    }

    /// Adds every `via` and `keep` rule to the *always* list, so the router captures them.
    pub fn add_rules(&self, lists: &mut RuleLists) {
        for rule in self.via.iter().chain(&self.keep) {
            match RoutingRule::parse(rule, DomainMatch::WithSubdomains) {
                Ok(parsed) => {
                    if let Err(error) = lists.add(RuleListKind::Always, parsed) {
                        warn!(%rule, %error, "the rule was not added");
                    }
                }
                Err(error) => warn!(%rule, %error, "the rule was refused"),
            }
        }
    }

    fn network(&self) -> Network {
        let mask = u32::MAX
            .checked_shl(32 - u32::from(self.prefix_len))
            .unwrap_or(0);
        Network {
            address: IpAddr::V4(Ipv4Addr::from(u32::from(self.address) & mask)),
            prefix_len: self.prefix_len,
        }
    }
}

/// The running second hub.
pub struct Second {
    client: Client,
    frame: JoinHandle<()>,
    status: JoinHandle<()>,
    device: Wireguard,
}

impl fmt::Debug for Second {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Second").finish_non_exhaustive()
    }
}

/// Keeps `client`'s dials outside the VPN, as the agent's transport is.
pub fn protect(client: &Client, protector: Arc<Protector>) {
    let bind: Bind = Arc::new(move |socket: &TcpSocket, _| protector.protect(socket.as_raw_fd()));
    client.set_bind(Some(bind));
}

impl Second {
    /// Connects the exit, starts wgframe, then the GotaTun device and its share of the TUN.
    ///
    /// # Errors
    /// Returns the step that failed.
    pub async fn start(config: &Config, client: Client, tun: &Arc<Tun>) -> Result<Self, String> {
        let mut transport = TransportConfig::new(&config.profile);
        if let Some(dial) = config.dial {
            transport.reality.server = *dial.ip();
            transport.reality.server_port = dial.port();
        }
        connect(&client, &transport).await?;

        let frame_listen = SocketAddr::from((Ipv4Addr::LOCALHOST, config.frame_port));
        let frame = wgframe::Client::bind(wgframe::ClientConfig::new(
            frame_listen,
            Frames(client.clone()),
        ))
        .await
        .map_err(|error| format!("binding wgframe on {frame_listen}: {error}"))?;
        let mut frame_status = frame.status();
        let frame = tokio::spawn(async move {
            let Err(error) = frame.run().await;
            warn!(%error, "the second hub's wgframe stopped");
        });

        let network = config.network();
        let (to_wireguard, packets) = mpsc::channel(OVERLAY_QUEUE);
        let wants = OverlayWants {
            address: config.address,
            prefix_len: config.prefix_len,
            routes: vec![network],
            split: vec![network],
        };
        tun.set_second_overlay(Some((wants, to_wireguard)))
            .map_err(|error| format!("the TUN refused the second overlay: {error}"))?;
        let writer = match tun.second_nat() {
            Some(nat) => tun.writer_translating(nat),
            None => tun.writer(),
        };
        let device = match build(
            &config.profile,
            &[network],
            frame_listen,
            writer,
            OverlayRx(packets),
        )
        .await
        {
            Ok(device) => device,
            Err(error) => {
                let _ = tun.set_second_overlay(None);
                return Err(error.to_string());
            }
        };
        let status = tokio::spawn(async move {
            loop {
                tokio::time::sleep(STATUS_EVERY).await;
                let stream = *frame_status.borrow_and_update();
                info!(
                    frame_open = stream.open,
                    opened = stream.opened,
                    stalls = stream.stalls,
                    failing = stream.failures,
                    "second hub"
                );
            }
        });
        info!(address = %config.address, prefix_len = config.prefix_len, "second hub up");
        Ok(Self {
            client,
            frame,
            status,
            device,
        })
    }

    /// Stops the device, gives the TUN its share back, then stops wgframe and the exit.
    pub async fn stop(self, tun: &Tun) {
        self.status.abort();
        self.device.stop().await;
        if let Err(error) = tun.set_second_overlay(None) {
            warn!(%error, "the TUN refused to drop the second overlay");
        }
        self.frame.abort();
        self.client.disconnect();
    }
}

async fn connect(client: &Client, config: &TransportConfig) -> Result<(), String> {
    let mut tries = 0;
    loop {
        tries += 1;
        match client.connect(config, Exit::Reality).await {
            Ok(()) => return Ok(()),
            Err(error) if tries < CONNECT_TRIES => {
                warn!(%error, tries, "the second hub's exit did not answer; retrying");
                tokio::time::sleep(CONNECT_RETRY).await;
            }
            Err(error) => return Err(format!("the second hub's exit did not answer: {error}")),
        }
    }
}

/// wgframe's stream through the second hub's exit.
struct Frames(Client);

impl fmt::Display for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the second hub's wgframe through its exit")
    }
}

impl wgframe::Upstream for Frames {
    type Reader = ReadHalf<Stream>;
    type Writer = WriteHalf<Stream>;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        Ok(tokio::io::split(self.0.open_frame().await?))
    }
}

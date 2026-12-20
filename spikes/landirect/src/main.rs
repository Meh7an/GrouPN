//! Research prototype for v0.3's M0.2: two devices on one LAN talk over a direct WireGuard peer
//! instead of through the hub. The hub link stays up and carries the whole overlay; a second
//! link with the same key listens on the LAN and holds one peer per LAN device, allowed that
//! device's /32 only. Both sides probe each other over the direct link; a peer whose probes
//! arrive gets its /32 routed into the direct link, and a peer whose probes stop loses the route
//! and is back on the hub. Throwaway: M3.2 builds the real thing from what this shows.

mod args;
mod hub;
mod probe;
mod tracker;
mod wireguard;

use std::{
    net::{Ipv4Addr, UdpSocket},
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::Context;
use shared::{Ipv4Network, WgPublicKey};
use tracing::{error, info, level_filters::LevelFilter, warn};

use crate::{
    args::{Command, HubSpec, RunArgs},
    hub::{Hub, Place},
    probe::Probes,
    tracker::{Promote, Sample, Switch, Tracker},
    wireguard::{Drivers, LinkConfig, PeerConfig},
};

const DIRECT_LINK: &str = "landirect";
const DIRECT_MTU: u16 = 1420;
const POLL_EVERY: Duration = Duration::from_secs(1);
const STATUS_EVERY: Duration = Duration::from_secs(5);
/// A file in the state directory whose appearance stops the run, for hosts without signals
/// (Windows through `prlctl exec`).
const STOP_FILE: &str = "stop";
/// Windows refuses one IPv4 address on two adapters, so its LAN peers join the hub's adapter
/// and a switch moves the peer's /32 into the LAN peer's allowed IPs instead of a route.
const SHARED_LINK: bool = cfg!(windows);

/// A LAN peer as its link holds it, and the /32 that goes direct.
#[derive(Debug, Clone)]
struct LanPeer {
    config: PeerConfig,
    network: Ipv4Network,
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let command = match args::parse(&words) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{error:#}\n\n{}", args::USAGE);
            return ExitCode::FAILURE;
        }
    };
    let result = match command {
        Command::Announce(spec) => announce(&spec),
        Command::Run(args) => start(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            error!("{error:#}");
            eprintln!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Prints the `--peer` line another device needs: the key, the overlay address, and the LAN
/// address the OS would send from toward the hub, with the direct port.
fn announce(spec: &HubSpec) -> anyhow::Result<()> {
    let place = Place::read(spec)?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).context("binding a UDP socket")?;
    socket
        .connect(place.server)
        .with_context(|| format!("routing toward {}", place.server))?;
    let lan = socket.local_addr()?.ip();
    let key = WgPublicKey::from_bytes(overlay_core::x25519_public_key(
        place.private_key().expose_bytes(),
    ));
    println!(
        "--peer key={},overlay={},lan={lan}:{}",
        key.to_text(),
        place.address,
        spec.listen
    );
    Ok(())
}

fn start(args: RunArgs) -> anyhow::Result<()> {
    let level = if args.debug {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    tracing_subscriber::fmt().with_max_level(level).init();
    tokio::runtime::Runtime::new()
        .context("starting the runtime")?
        .block_on(run(args))
}

async fn run(args: RunArgs) -> anyhow::Result<()> {
    std::fs::create_dir_all(&args.state_dir)
        .with_context(|| format!("creating {}", args.state_dir.display()))?;
    let _ = std::fs::remove_file(args.state_dir.join(STOP_FILE));
    let drivers = Drivers {
        wireguard_go: args.wireguard_go.clone(),
        dll_dir: args.dll_dir.clone(),
        state_dir: args.state_dir.clone(),
    };
    let place = Place::read(&args.hub)?;
    let peers: Vec<LanPeer> = args
        .peers
        .iter()
        .map(|peer| {
            let network = Ipv4Network::new(peer.overlay, 32)?;
            Ok(LanPeer {
                config: PeerConfig {
                    key: peer.key,
                    endpoint: peer.lan,
                    keepalive: if SHARED_LINK { args.probe } else { 0 },
                    allowed: if SHARED_LINK {
                        Vec::new()
                    } else {
                        vec![network]
                    },
                },
                network,
            })
        })
        .collect::<anyhow::Result<_>>()?;
    let configs: Vec<PeerConfig> = peers.iter().map(|peer| peer.config.clone()).collect();
    let lan = SHARED_LINK.then_some((args.hub.listen, configs.as_slice()));
    let hub = Hub::start(&place, &drivers, lan).await?;
    let own = if SHARED_LINK {
        None
    } else {
        match wireguard::up(
            &LinkConfig {
                name: DIRECT_LINK,
                private_key: place.private_key(),
                listen_port: Some(args.hub.listen),
                address: place.address,
                prefix_len: 32,
                peers: &configs,
                routes: &[],
                mtu: DIRECT_MTU,
            },
            &drivers,
        )
        .await
        {
            Ok(link) => Some(link),
            Err(error) => {
                hub.stop().await;
                return Err(error.context("bringing up the direct link"));
            }
        }
    };
    let direct = own.as_ref().unwrap_or(&hub.link);
    info!(link = %direct.name, port = args.hub.listen, peers = peers.len(), "direct link up");
    let guard = match &own {
        Some(link) if args.guard => match wireguard::guard(link).await {
            Ok(guard) => Some(guard),
            Err(error) => {
                warn!(%error, "the forward guard failed; going on without it");
                None
            }
        },
        _ => None,
    };

    let result = probe_and_track(&args, &place, &hub, direct, &peers).await;

    info!("stopping");
    if let Some(guard) = guard {
        guard.remove().await;
    }
    if let Some(link) = &own {
        wireguard::down(link).await;
    }
    hub.stop().await;
    result
}

/// Prepares each peer's routes, opens the probes, then tracks until stopped. The links' routes go
/// with the links, so nothing here is undone.
async fn probe_and_track(
    args: &RunArgs,
    place: &Place,
    hub: &Hub,
    direct: &wireguard::Link,
    peers: &[LanPeer],
) -> anyhow::Result<()> {
    for peer in peers {
        wireguard::prepare(direct, &hub.link, peer.network)
            .await
            .with_context(|| format!("preparing the routes for {}", peer.network))?;
    }
    let addresses: Vec<Ipv4Addr> = peers.iter().map(|peer| peer.network.network()).collect();
    let probes = Probes::open(direct, &addresses)?;
    let promote = if SHARED_LINK {
        Promote::Handshake
    } else {
        Promote::Growths(args.promote)
    };
    let mut tracker = Tracker::new(peers.len(), args.dead, promote, Instant::now());
    let result = track(args, place, hub, direct, peers, &probes, &mut tracker).await;
    probes.close();
    result
}

async fn track(
    args: &RunArgs,
    place: &Place,
    hub: &Hub,
    direct: &wireguard::Link,
    peers: &[LanPeer],
    probes: &Probes,
    tracker: &mut Tracker,
) -> anyhow::Result<()> {
    info!(
        probe_secs = args.probe,
        dead_secs = args.dead.as_secs(),
        promote = args.promote,
        shared_link = SHARED_LINK,
        "tracking"
    );
    let mut polls = tokio::time::interval(POLL_EVERY);
    let mut probe_ticks = tokio::time::interval(Duration::from_secs(u64::from(args.probe)));
    let mut status = tokio::time::interval(STATUS_EVERY);
    let stop = stop_signal();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => return Ok(()),
            _ = probe_ticks.tick() => probes.send().await,
            _ = polls.tick() => {
                if args.state_dir.join(STOP_FILE).exists() {
                    return Ok(());
                }
                let stats = wireguard::peers(direct).await;
                let samples: Vec<Option<Sample>> = peers
                    .iter()
                    .map(|peer| {
                        stats.iter().find(|stat| stat.key == peer.config.key).map(|stat| Sample {
                            received: stat.received,
                            handshake_unix: stat.handshake_unix,
                        })
                    })
                    .collect();
                for switch in tracker.observe(&samples, Instant::now()) {
                    apply(switch, place, &hub.link, direct, peers).await;
                }
            }
            _ = status.tick() => {
                info!("{}", hub.status().await);
                for stat in wireguard::peers(direct).await {
                    let index = peers.iter().position(|peer| peer.config.key == stat.key);
                    let overlay = index.map(|index| peers[index].network.network());
                    let way = match index {
                        Some(index) if tracker.is_direct(index) => "direct",
                        _ => "hub",
                    };
                    info!(
                        peer = ?overlay,
                        way,
                        hs = %wireguard::age(stat.handshake_unix),
                        rx = stat.received,
                        tx = stat.sent,
                        "direct peer"
                    );
                }
            }
        }
    }
}

async fn apply(
    switch: Switch,
    place: &Place,
    hub: &wireguard::Link,
    direct: &wireguard::Link,
    peers: &[LanPeer],
) {
    let (index, to_direct) = match switch {
        Switch::Direct(index) => (index, true),
        Switch::Hub(index) => (index, false),
    };
    let Some(peer) = peers.get(index) else {
        return;
    };
    let network = peer.network;
    let key = &peer.config.key;
    match wireguard::switch(direct, hub, key, network, place.address, to_direct).await {
        Ok(()) if to_direct => {
            info!(peer = %network, endpoint = %peer.config.endpoint, "SWITCH direct");
        }
        Ok(()) => info!(peer = %network, "SWITCH hub"),
        Err(error) => warn!(peer = %network, to_direct, %error, "the switch failed"),
    }
}

/// Completes on Ctrl+C, or on SIGTERM.
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

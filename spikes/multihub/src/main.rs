//! Research prototype for v0.3's M0.1: one process holds several hubs at once. Each hub gets its
//! own transport, wgframe bridge and OS WireGuard link with its own overlay subnet; one router TUN
//! captures the `--via` destinations and hands each flow to the hub it is assigned to. Throwaway:
//! M2.1 builds the real thing from what this shows.

mod args;
mod exit;
mod hub;
mod wireguard;

use std::{process::ExitCode, sync::atomic::AtomicU64, time::Duration};

use anyhow::Context;
use overlay_core::{Mode, RouterInput, RouterPlan, TunnelState, WhenDown};
use shared::{DomainMatch, ProfileId, RoutingRule, RuleListKind, RuleLists, WgPublicKey};
use tokio::sync::mpsc;
use tracing::{error, info, level_filters::LevelFilter, warn};

use crate::{
    args::Args,
    exit::{Dispatch, Matcher, Way},
    hub::Hub,
    wireguard::Drivers,
};

const STATUS_EVERY: Duration = Duration::from_secs(5);

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let args = match args::parse(&words) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error:#}\n\n{}", args::USAGE);
            return ExitCode::FAILURE;
        }
    };
    let level = if args.debug {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    tracing_subscriber::fmt().with_max_level(level).init();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            error!("cannot start the runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            error!("{error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> anyhow::Result<()> {
    std::fs::create_dir_all(&args.state_dir)
        .with_context(|| format!("creating {}", args.state_dir.display()))?;
    let drivers = Drivers {
        wireguard_go: args.wireguard_go.clone(),
        dll_dir: args.dll_dir.clone(),
        state_dir: args.state_dir.clone(),
    };
    let mut hubs = Vec::new();
    for spec in &args.hubs {
        match Hub::start(spec, &drivers).await {
            Ok(hub) => hubs.push(hub),
            Err(error) => {
                stop_all(hubs).await;
                return Err(error.context(format!("starting hub {}", spec.name)));
            }
        }
    }
    let result = route(&args, &hubs).await;
    stop_all(hubs).await;
    result
}

async fn route(args: &Args, hubs: &[Hub]) -> anyhow::Result<()> {
    let ways = hubs
        .iter()
        .map(|hub| Way {
            name: hub.name.clone(),
            client: hub.client.clone(),
            flows: AtomicU64::new(0),
        })
        .collect();
    let rules = args
        .vias
        .iter()
        .map(|via| {
            let index = hubs.iter().position(|hub| hub.name == via.hub).unwrap_or(0);
            (Matcher::parse(&via.rule), index)
        })
        .collect();
    let dispatch = Dispatch::new(ways, rules, args.selected);
    let (router_events, mut router_rx) = mpsc::channel(8);
    let router = router::Router::new(platform(args).await?, dispatch.clone(), router_events);
    let selected = &hubs[args.selected];
    router
        .apply(&plan(args, selected, args.mode)?)
        .await
        .context("applying the router plan")?;
    info!(selected = %selected.name, mode = ?args.mode, "router up");

    let mut ticks = tokio::time::interval(STATUS_EVERY);
    let stop = stop_signal();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            event = router_rx.recv() => warn!(?event, "router event"),
            _ = ticks.tick() => {
                for hub in hubs {
                    info!("{}", hub.status().await);
                }
                info!(flows = ?dispatch.counts(), "dispatch");
            }
        }
    }
    info!("stopping");
    let empty = RouterInput {
        lists: &RuleLists::new(),
        mode: Mode::Off,
        tunnel: TunnelState::Up,
        when_down: WhenDown::Wait,
        exit: Some(DISPATCHED),
        others_up: &[],
        hub_addresses: &[*selected.server.ip()],
        pins: &[],
        apps_capture_all: false,
    };
    if let Err(error) = router.apply(&RouterPlan::new(empty)).await {
        warn!(%error, "taking the router down failed");
    }
    Ok(())
}

/// Every `--via` rule in the *always* list, in the selected profile's mode. The server address
/// kept out of the capture is the selected hub's; in the lab every hub is dialled at one address.
fn plan(args: &Args, selected: &Hub, mode: Mode) -> anyhow::Result<RouterPlan> {
    let mut lists = RuleLists::new();
    for via in &args.vias {
        let rule = RoutingRule::parse(&via.rule, DomainMatch::WithSubdomains)
            .with_context(|| format!("rule {:?}", via.rule))?;
        lists
            .add(RuleListKind::Always, rule)
            .with_context(|| format!("rule {:?}", via.rule))?;
    }
    Ok(RouterPlan::new(RouterInput {
        lists: &lists,
        mode,
        tunnel: TunnelState::Up,
        when_down: WhenDown::Wait,
        exit: Some(DISPATCHED),
        others_up: &[],
        hub_addresses: &[*selected.server.ip()],
        pins: &[],
        apps_capture_all: false,
    }))
}

/// The profile every VPN flow names: the spike's one exit dispatches by its own rules, and the
/// router sets no exit per profile, so the id is never looked up.
const DISPATCHED: ProfileId = ProfileId::from_hub_key(WgPublicKey::from_bytes([0; 32]));

#[cfg(target_os = "linux")]
async fn platform(args: &Args) -> anyhow::Result<backend::linux::TunPlatform> {
    Ok(backend::linux::TunPlatform::new(backend::linux::Settings {
        state_file: args.state_dir.join("routes"),
        peer_naming: router::PeerNaming::Unsupported,
    })
    .await?)
}

#[cfg(target_os = "macos")]
async fn platform(args: &Args) -> anyhow::Result<backend::macos::TunPlatform> {
    Ok(backend::macos::TunPlatform::new(backend::macos::Settings {
        state_file: args.state_dir.join("routes"),
    })
    .await?)
}

#[cfg(windows)]
async fn platform(args: &Args) -> anyhow::Result<backend::windows::TunPlatform> {
    let dll_dir = args.dll_dir.clone().context("Windows needs --dll-dir")?;
    Ok(backend::windows::TunPlatform::new(
        backend::windows::Settings {
            wintun: dll_dir.join("wintun.dll"),
            state_file: args.state_dir.join("routes"),
            keeper: None,
        },
    )?)
}

async fn stop_all(hubs: Vec<Hub>) {
    for hub in hubs {
        hub.stop().await;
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

//! `groupn-hub`: serves REALITY, and the CDN origin when the config has one, on the hub from the
//! companion's `hub.json`; SIGHUP reloads it.

use std::{fs, net::SocketAddr, path::PathBuf, process::ExitCode, sync::Arc};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hub::{Server, Settings};
use shared::hub::{HUB_CONFIG_PATH, HubConfig};
use tokio::{net::TcpListener, task::JoinHandle};
use tracing::{error, info, warn};

#[derive(Debug, Parser)]
#[command(name = "groupn-hub", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serves REALITY on the config's listener, and the CDN origin on its own when the config
    /// has a `cdn` section, until stopped. SIGHUP reloads the config and the CDN's certificate
    /// and key files: new connections use them at once, and live ones of removed users close.
    Run {
        #[arg(long, default_value = HUB_CONFIG_PATH)]
        config: PathBuf,
        /// Also logs relayed probes and each exit stream's destination.
        #[arg(long)]
        verbose: bool,
    },
    /// Checks the config as `run` would load it, CDN certificate and key files included, without
    /// resolving the target or binding. Prints nothing from the file.
    Check {
        #[arg(long, default_value = HUB_CONFIG_PATH)]
        config: PathBuf,
    },
}

fn read_config(path: &PathBuf) -> anyhow::Result<HubConfig> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    HubConfig::from_json(&text).with_context(|| format!("parsing {}", path.display()))
}

async fn load(path: &PathBuf) -> anyhow::Result<Settings> {
    let config = read_config(path)?;
    Settings::new(&config)
        .await
        .with_context(|| format!("loading {}", path.display()))
}

/// The CDN origin's listener and the task accepting on it.
struct CdnListener {
    listen: SocketAddr,
    task: JoinHandle<()>,
}

/// Makes the CDN origin listen on `wanted`: binds a new listener before the old one is dropped, so
/// a failed bind leaves the old one serving. Connections already open are not touched.
async fn sync_cdn(
    server: &Arc<Server>,
    wanted: Option<SocketAddr>,
    current: &mut Option<CdnListener>,
) -> anyhow::Result<()> {
    if current.as_ref().map(|cdn| cdn.listen) == wanted {
        return Ok(());
    }
    let bound = match wanted {
        Some(listen) => Some((
            listen,
            TcpListener::bind(listen)
                .await
                .with_context(|| format!("binding {listen}"))?,
        )),
        None => None,
    };
    if let Some(old) = current.take() {
        old.task.abort();
        info!(listen = %old.listen, "the CDN origin stopped listening");
    }
    *current = bound.map(|(listen, listener)| {
        info!(%listen, "serving the CDN origin");
        CdnListener {
            listen,
            task: tokio::spawn(Arc::clone(server).run_cdn(listener)),
        }
    });
    Ok(())
}

async fn run(path: PathBuf) -> anyhow::Result<()> {
    let settings = load(&path).await?;
    let listen = settings.listen();
    let cdn_listen = settings.cdn_listen();
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("binding {listen}"))?;
    info!(%listen, users = settings.user_count(), "serving REALITY");
    if cfg!(feature = "bench") {
        warn!("built for the bench: loopback destinations are allowed");
    }
    let server = Arc::new(Server::new(settings)?);
    let mut cdn = None;
    sync_cdn(&server, cdn_listen, &mut cdn).await?;
    let serving = tokio::spawn(Arc::clone(&server).run(listener));
    wait_for_signals(&server, &path, listen, &mut cdn).await?;
    serving.abort();
    if let Some(cdn) = cdn {
        cdn.task.abort();
    }
    info!("stopped");
    Ok(())
}

#[cfg(unix)]
async fn wait_for_signals(
    server: &Arc<Server>,
    path: &PathBuf,
    listen: SocketAddr,
    cdn: &mut Option<CdnListener>,
) -> anyhow::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut hangup = signal(SignalKind::hangup()).context("listening for SIGHUP")?;
    let mut terminate = signal(SignalKind::terminate()).context("listening for SIGTERM")?;
    loop {
        tokio::select! {
            _ = hangup.recv() => match load(path).await {
                Ok(settings) => {
                    if settings.listen() != listen {
                        warn!(%listen, "the listener moved in the config; restart to move it");
                    }
                    let wanted = settings.cdn_listen();
                    info!(users = settings.user_count(), cdn = wanted.is_some(), "reloaded");
                    server.reload(settings);
                    if let Err(failure) = sync_cdn(server, wanted, cdn).await {
                        error!(error = format!("{failure:#}"), "the CDN listener did not move; kept the old one");
                    }
                }
                Err(failure) => error!(error = format!("{failure:#}"), "reload failed; kept the old config"),
            },
            _ = terminate.recv() => return Ok(()),
            result = tokio::signal::ctrl_c() => return result.context("waiting for Ctrl-C"),
        }
    }
}

#[cfg(not(unix))]
async fn wait_for_signals(
    _server: &Arc<Server>,
    _path: &PathBuf,
    _listen: SocketAddr,
    _cdn: &mut Option<CdnListener>,
) -> anyhow::Result<()> {
    tokio::signal::ctrl_c().await.context("waiting for Ctrl-C")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let verbose = matches!(cli.command, Command::Run { verbose: true, .. });
    tracing_subscriber::fmt()
        .with_max_level(if verbose {
            tracing::Level::DEBUG
        } else {
            tracing::Level::INFO
        })
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .without_time()
        .with_target(false)
        .init();
    let result = match cli.command {
        Command::Check { config } => read_config(&config).and_then(|config| {
            hub::check(&config)?;
            match &config.cdn {
                Some(cdn) => println!(
                    "config ok: {} users, CDN origin on {}",
                    config.users.len(),
                    cdn.listen
                ),
                None => println!("config ok: {} users, no CDN origin", config.users.len()),
            }
            Ok(())
        }),
        Command::Run { config, .. } => match tokio::runtime::Runtime::new() {
            Ok(runtime) => runtime.block_on(run(config)),
            Err(failure) => Err(failure).context("starting the runtime"),
        },
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            error!(error = format!("{failure:#}"), "groupn-hub failed");
            ExitCode::FAILURE
        }
    }
}

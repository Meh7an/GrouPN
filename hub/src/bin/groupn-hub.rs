//! `groupn-hub`: serves REALITY on the hub from the companion's `hub.json`; SIGHUP reloads it.

use std::{fs, path::PathBuf, process::ExitCode, sync::Arc};

use anyhow::Context;
use clap::{Parser, Subcommand};
use hub::{Server, Settings};
use shared::hub::{HUB_CONFIG_PATH, HubConfig};
use tokio::net::TcpListener;
use tracing::{error, info, warn};

#[derive(Debug, Parser)]
#[command(name = "groupn-hub", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serves REALITY on the config's listener until stopped. SIGHUP reloads the config: new
    /// connections use it at once, and live ones of removed users close.
    Run {
        #[arg(long, default_value = HUB_CONFIG_PATH)]
        config: PathBuf,
        /// Also logs relayed probes and each exit stream's destination.
        #[arg(long)]
        verbose: bool,
    },
    /// Checks the config as `run` would load it, without resolving the target. Prints nothing
    /// from the file.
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

async fn run(path: PathBuf) -> anyhow::Result<()> {
    let settings = load(&path).await?;
    let listen = settings.listen();
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("binding {listen}"))?;
    info!(%listen, users = settings.user_count(), "serving REALITY");
    if cfg!(feature = "bench") {
        warn!("built for the bench: loopback destinations are allowed");
    }
    let server = Arc::new(Server::new(settings)?);
    let serving = tokio::spawn(Arc::clone(&server).run(listener));
    wait_for_signals(&server, &path, listen).await?;
    serving.abort();
    info!("stopped");
    Ok(())
}

#[cfg(unix)]
async fn wait_for_signals(
    server: &Server,
    path: &PathBuf,
    listen: std::net::SocketAddr,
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
                    info!(users = settings.user_count(), "reloaded");
                    server.reload(settings);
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
    _server: &Server,
    _path: &PathBuf,
    _listen: std::net::SocketAddr,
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
        .without_time()
        .with_target(false)
        .init();
    let result = match cli.command {
        Command::Check { config } => read_config(&config).and_then(|config| {
            hub::check(&config)?;
            println!("config ok: {} users", config.users.len());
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

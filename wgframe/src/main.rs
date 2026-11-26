//! The `wgframe` command, a drop-in for the Go tool.
//!
//! Logs go to stderr; `RUST_LOG` sets the level (default `info`). A usage error exits with 2,
//! a runtime failure with 1.

mod cli;

use std::{convert::Infallible, io::IsTerminal, net::SocketAddr, process::ExitCode};

use anyhow::{Context, Result};
use tokio::net::lookup_host;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;
use wgframe::{Client, ClientConfig, Server, ServerConfig};

use crate::cli::{Command, Mode, USAGE};

const USAGE_EXIT: u8 = 2;

#[tokio::main]
async fn main() -> ExitCode {
    let mode = match cli::parse(std::env::args().skip(1)) {
        Ok(Command::Run(mode)) => mode,
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(usage) => {
            eprintln!("wgframe: {usage}\n{USAGE}");
            return ExitCode::from(USAGE_EXIT);
        }
    };
    init_logging();
    match run(mode).await {
        Ok(never) => match never {},
        Err(failure) => {
            error!("{failure:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(mode: Mode) -> Result<Infallible> {
    match mode {
        Mode::Client { udp, tcp } => {
            let config =
                ClientConfig::new(resolve("udp", &udp).await?, resolve("tcp", &tcp).await?);
            let client = Client::bind(config.clone()).await?;
            info!(udp = %config.udp_listen, tcp = %config.tcp_upstream, "client started");
            client.run().await.map_err(anyhow::Error::from)
        }
        Mode::Server { tcp, udp } => {
            let config =
                ServerConfig::new(resolve("tcp", &tcp).await?, resolve("udp", &udp).await?);
            let server = Server::bind(config.clone()).await?;
            info!(tcp = %config.tcp_listen, udp = %config.udp_target, "server started");
            match server.run().await {}
        }
    }
}

/// Resolves a flag's `host:port` once at startup, taking the first address.
async fn resolve(flag: &str, addr: &str) -> Result<SocketAddr> {
    lookup_host(addr)
        .await
        .with_context(|| format!("resolving -{flag} {addr:?}"))?
        .next()
        .with_context(|| format!("-{flag} {addr:?} resolved to no address"))
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .init();
}

//! M0.4 spike: adapter failover for the tunnel's outer socket, and pinned services. Throwaway;
//! findings go to NOTES.md and PROGRESS.md.
//!
//! - `adapters [--watch <s>] [--prefer a,b]`: the adapter table, then each change as it comes.
//! - `bind --adapter <id|name> --to <ip:port> [--order host]`: one connect bound to an adapter.
//! - `run` (Linux, Windows): a small agent with WireGuard, the transport on the preferred usable
//!   adapter, wgframe, failover, and the router with a control file's profile and pins.

mod adapters;
mod args;
mod bind;
// Only `run` uses it, but its tests hold on every OS.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
mod pin;
#[cfg(any(target_os = "linux", windows))]
mod run;
#[cfg(any(target_os = "linux", windows))]
mod vpn;

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::sync::mpsc;

use crate::args::Args;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .init();
    let mut args = Args::from_env();
    let Some(command) = args.command() else {
        bail!("usage: adapter-spike adapters|bind|run [--option value]...");
    };
    match command.as_str() {
        "adapters" => list(&args),
        "bind" => bind::check(&args),
        #[cfg(any(target_os = "linux", windows))]
        "run" => run::run(&args),
        other => bail!("unknown command {other:?}"),
    }
}

/// Splits `--name a,b` into its parts.
pub fn list_option(args: &Args, name: &str) -> Vec<String> {
    args.text(name)
        .map(|text| {
            text.split(',')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The table and the choice, then for `--watch` seconds every change: how long after the OS's
/// notice the table showed it.
fn list(args: &Args) -> Result<()> {
    let seconds: u64 = args.or("watch", 0)?;
    let prefer = list_option(args, "prefer");
    let mut last = adapters::read().context("reading the adapters failed")?;
    println!("{}", adapters::table(&last));
    println!("{}", adapters::choices(&last, &prefer));
    if seconds == 0 {
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (changes, mut changed) = mpsc::unbounded_channel();
        adapters::watch(changes).context("watching for changes failed")?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        tracing::info!(seconds, "watching");
        loop {
            let notice = tokio::time::timeout_at(deadline, changed.recv()).await;
            if !matches!(notice, Ok(Some(()))) {
                return anyhow::Ok(());
            }
            let noticed = Instant::now();
            let mut notices = 1;
            while changed.try_recv().is_ok() {
                notices += 1;
            }
            let now = adapters::read().context("reading the adapters failed")?;
            let read_ms = noticed.elapsed().as_secs_f64() * 1000.0;
            let lines = adapters::diff(&last, &now);
            if lines.is_empty() {
                tracing::info!(notices, read_ms, "notice, no change in the table");
            } else {
                tracing::info!(notices, read_ms, "changed:\n{}", lines.join("\n"));
                let before = adapters::choices(&last, &prefer);
                let after = adapters::choices(&now, &prefer);
                if before != after {
                    tracing::info!("{after}");
                }
            }
            last = now;
        }
    })
}

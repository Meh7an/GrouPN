//! M0.3 spike: which app owns a flow the router has just seen on its TUN, and what sending a
//! captured flow out direct costs. Throwaway; findings go to NOTES.md and PROGRESS.md.
//!
//! - `tap`: the production router on its own TUN, every flow direct, each new flow looked up.
//! - `flows`: short TCP, UDP and DNS flows to a far side, for the miss rate.
//! - `echo`: the far side of `flows`.
//! - `blast`: bulk TCP through the TUN or around it, for the re-origination cost.
//! - `bench`: the cost of one lookup with the sockets open now.

mod args;
mod exit;
mod flow;
mod lookup;
mod platform;
mod tap;
mod tools;

use anyhow::{Result, bail};

use crate::args::Args;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .init();
    let mut args = Args::from_env();
    let Some(command) = args.command() else {
        bail!("usage: per-app-spike tap|flows|echo|blast|bench [--option value]...");
    };
    match command.as_str() {
        "tap" => tap::run(&mut args),
        "flows" => tools::flows(&mut args),
        "echo" => tools::echo(&mut args),
        "blast" => tools::blast(&mut args),
        "bench" => lookup::bench(&mut args),
        other => bail!("unknown command {other:?}"),
    }
}

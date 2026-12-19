//! M6.0's lab censor, Linux only: `dpi` judges the packets an NFQUEUE rule hands it, and `proxy`
//! is the terminating mode of the normalising NAT in front of it.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod censor;
mod hello;
mod packet;
#[cfg(target_os = "linux")]
mod proxy;
#[cfg(target_os = "linux")]
mod queue;

use anyhow::{Result, anyhow, bail};

use crate::censor::{Action, Policy};

const USAGE: &str = "usage:
  desync-tools dpi --queue N --allow NAME[,NAME] --action rst|drop
                   [--seq] [--reasm] [--ttl] [--every] [--pass-without-name] [--port 443]
  desync-tools proxy --listen IP:PORT";

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("dpi") => {
            let (queue, policy) = dpi_args(&args[1..])?;
            run_dpi(queue, policy)
        }
        Some("proxy") => match args.get(1..) {
            Some([flag, listen]) if flag == "--listen" => run_proxy(listen),
            _ => bail!("{USAGE}"),
        },
        _ => bail!("{USAGE}"),
    }
}

fn dpi_args(args: &[String]) -> Result<(u16, Policy)> {
    let mut queue = None;
    let mut policy = Policy {
        port: 443,
        allow: Vec::new(),
        action: Action::Reset,
        track_sequence: false,
        reassemble: false,
        compare_ttl: false,
        every_hello: false,
        pass_without_name: false,
    };
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = || {
            rest.next()
                .ok_or_else(|| anyhow!("{flag} needs a value\n{USAGE}"))
        };
        match flag.as_str() {
            "--queue" => queue = Some(value()?.parse()?),
            "--port" => policy.port = value()?.parse()?,
            "--allow" => policy.allow = value()?.split(',').map(str::to_owned).collect(),
            "--action" => {
                policy.action = match value()?.as_str() {
                    "rst" => Action::Reset,
                    "drop" => Action::Drop,
                    other => bail!("--action {other}: rst or drop\n{USAGE}"),
                }
            }
            "--seq" => policy.track_sequence = true,
            "--reasm" => policy.reassemble = true,
            "--ttl" => policy.compare_ttl = true,
            "--every" => policy.every_hello = true,
            "--pass-without-name" => policy.pass_without_name = true,
            other => bail!("unknown flag {other}\n{USAGE}"),
        }
    }
    let queue = queue.ok_or_else(|| anyhow!("--queue is required\n{USAGE}"))?;
    Ok((queue, policy))
}

#[cfg(target_os = "linux")]
fn run_dpi(queue: u16, policy: Policy) -> Result<()> {
    queue::run(queue, policy)
}

#[cfg(target_os = "linux")]
fn run_proxy(listen: &str) -> Result<()> {
    proxy::run(listen.parse()?)
}

#[cfg(not(target_os = "linux"))]
fn run_dpi(_queue: u16, _policy: Policy) -> Result<()> {
    bail!("the lab censor runs on Linux only")
}

#[cfg(not(target_os = "linux"))]
fn run_proxy(_listen: &str) -> Result<()> {
    bail!("the lab censor runs on Linux only")
}

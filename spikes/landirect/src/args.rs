//! The command line: the hub to hold, the direct port, and the LAN peers to try.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    time::Duration,
};

use anyhow::{Context, bail};
use shared::WgPublicKey;

pub const USAGE: &str = "\
usage: landirect announce --bundle FILE [--dial IP:PORT] [--listen PORT] [--overlay ADDR/LEN]
       landirect run --bundle FILE [--dial IP:PORT] [--overlay ADDR/LEN] [--listen PORT]
                     [--frame PORT] --peer key=KEY,overlay=ADDR,lan=IP:PORT [--peer ...]
                     [--probe SECS] [--dead SECS] [--promote N] [--no-guard]
                     [--state-dir DIR] [--wireguard-go PATH] [--dll-dir DIR] [--debug]
  announce    prints this device's --peer line: its key, overlay address, and the LAN address
              the OS picks toward the hub with the direct port
  --dial      the hub address to dial instead of the bundle's (host:443 by default)
  --overlay   an overlay address and prefix that replace the bundle's
  --listen    the direct link's UDP port (51830)
  --frame     wgframe's loopback UDP port (51821; another beside a running agent)
  --peer      a LAN device to try: its key, overlay address and announced LAN endpoint
  --probe     seconds between probes to each peer over the direct link (2)
  --dead      seconds without a received byte before a peer falls back to the hub (3 x probe)
  --promote   received-byte increases before a peer goes direct (2)
  --no-guard  leaves out the Linux forward drop on the direct link";

/// The direct link's UDP port unless `--listen` names another.
pub const DIRECT_PORT: u16 = 51830;
/// wgframe's loopback port unless `--frame` names another (the agent's own is 51821).
pub const FRAME_PORT: u16 = 51821;

const DEFAULT_PROBE: u16 = 2;
const DEFAULT_PROMOTE: u32 = 2;

/// A LAN device as its announcement names it.
#[derive(Debug, Clone)]
pub struct PeerSpec {
    pub key: WgPublicKey,
    pub overlay: Ipv4Addr,
    pub lan: SocketAddrV4,
}

/// What both commands share: the hub and this device's place on the overlay.
#[derive(Debug, Clone)]
pub struct HubSpec {
    pub bundle: PathBuf,
    pub dial: Option<SocketAddrV4>,
    pub overlay: Option<(Ipv4Addr, u8)>,
    pub listen: u16,
    pub frame: u16,
}

/// Everything `landirect run` was given.
#[derive(Debug, Clone)]
pub struct RunArgs {
    pub hub: HubSpec,
    pub peers: Vec<PeerSpec>,
    pub probe: u16,
    pub dead: Duration,
    pub promote: u32,
    pub guard: bool,
    pub state_dir: PathBuf,
    pub wireguard_go: Option<PathBuf>,
    pub dll_dir: Option<PathBuf>,
    pub debug: bool,
}

/// The command and its options.
#[derive(Debug, Clone)]
pub enum Command {
    Announce(HubSpec),
    Run(RunArgs),
}

/// Reads `landirect announce ...` or `landirect run ...`.
///
/// # Errors
/// Returns what is missing or malformed.
pub fn parse(words: &[String]) -> anyhow::Result<Command> {
    let Some((command, options)) = words.split_first() else {
        bail!("no command");
    };
    let announce = match command.as_str() {
        "announce" => true,
        "run" => false,
        other => bail!("unknown command {other:?}"),
    };
    let mut bundle = None;
    let mut dial = None;
    let mut overlay = None;
    let mut listen = DIRECT_PORT;
    let mut frame = FRAME_PORT;
    let mut peers = Vec::new();
    let mut probe = DEFAULT_PROBE;
    let mut dead = None;
    let mut promote = DEFAULT_PROMOTE;
    let mut guard = true;
    let mut state_dir = std::env::temp_dir().join("landirect");
    let mut wireguard_go = None;
    let mut dll_dir = None;
    let mut debug = false;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let mut value = || {
            options
                .next()
                .with_context(|| format!("{option} needs a value"))
        };
        match option.as_str() {
            "--bundle" => bundle = Some(PathBuf::from(value()?)),
            "--dial" => dial = Some(value()?.parse().context("--dial needs IP:PORT")?),
            "--overlay" => overlay = Some(parse_address(value()?)?),
            "--listen" => listen = value()?.parse().context("--listen needs a port")?,
            "--frame" => frame = value()?.parse().context("--frame needs a port")?,
            "--peer" => peers.push(peer_spec(value()?)?),
            "--probe" => probe = value()?.parse().context("--probe needs seconds")?,
            "--dead" => dead = Some(value()?.parse::<u64>().context("--dead needs seconds")?),
            "--promote" => promote = value()?.parse().context("--promote needs a count")?,
            "--no-guard" => guard = false,
            "--state-dir" => state_dir = PathBuf::from(value()?),
            "--wireguard-go" => wireguard_go = Some(PathBuf::from(value()?)),
            "--dll-dir" => dll_dir = Some(PathBuf::from(value()?)),
            "--debug" => debug = true,
            other => bail!("unknown option {other:?}"),
        }
    }
    let hub = HubSpec {
        bundle: bundle.context("--bundle is needed")?,
        dial,
        overlay,
        listen,
        frame,
    };
    if announce {
        return Ok(Command::Announce(hub));
    }
    if peers.is_empty() {
        bail!("at least one --peer is needed");
    }
    if probe == 0 {
        bail!("--probe must be at least 1");
    }
    let dead = Duration::from_secs(dead.unwrap_or(3 * u64::from(probe)));
    Ok(Command::Run(RunArgs {
        hub,
        peers,
        probe,
        dead,
        promote: promote.max(1),
        guard,
        state_dir,
        wireguard_go,
        dll_dir,
        debug,
    }))
}

fn peer_spec(text: &str) -> anyhow::Result<PeerSpec> {
    let mut key = None;
    let mut overlay = None;
    let mut lan = None;
    for part in text.split(',') {
        let (name, value) = part
            .split_once('=')
            .with_context(|| format!("{part:?} is not KEY=VALUE"))?;
        match name {
            "key" => key = Some(value.parse().context("key needs a WireGuard public key")?),
            "overlay" => overlay = Some(value.parse().context("overlay needs an IPv4 address")?),
            "lan" => lan = Some(value.parse().context("lan needs IP:PORT")?),
            other => bail!("unknown peer key {other:?}"),
        }
    }
    Ok(PeerSpec {
        key: key.context("a peer needs key=")?,
        overlay: overlay.context("a peer needs overlay=")?,
        lan: lan.context("a peer needs lan=")?,
    })
}

fn parse_address(text: &str) -> anyhow::Result<(Ipv4Addr, u8)> {
    let (address, prefix_len) = text
        .split_once('/')
        .with_context(|| format!("{text:?} is not ADDR/LEN"))?;
    let prefix_len: u8 = prefix_len.parse()?;
    if prefix_len > 32 {
        bail!("{text:?} has a prefix longer than 32");
    }
    Ok((address.parse()?, prefix_len))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn test_parse_run_reads_peers_and_derives_dead_from_probe() {
        let line = format!(
            "run --bundle /a.groupn --dial 10.211.55.2:8443 --probe 5 \
             --peer key={KEY},overlay=10.66.0.13,lan=10.211.55.6:51830"
        );
        let Command::Run(args) = parse(&words(&line)).unwrap() else {
            panic!("not a run");
        };

        assert_eq!(args.hub.listen, DIRECT_PORT);
        assert_eq!(args.peers[0].overlay, Ipv4Addr::new(10, 66, 0, 13));
        assert_eq!(args.peers[0].lan.port(), 51830);
        assert_eq!(args.dead, Duration::from_secs(15));
        assert!(args.guard);
    }

    #[test]
    fn test_parse_run_without_peer_is_refused() {
        assert!(parse(&words("run --bundle /a.groupn")).is_err());
        assert!(parse(&words("announce")).is_err());
        assert!(matches!(
            parse(&words("announce --bundle /a.groupn")).unwrap(),
            Command::Announce(_)
        ));
    }
}

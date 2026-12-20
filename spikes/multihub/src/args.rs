//! The command line: which hubs to hold, and which destinations each one carries.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
};

use anyhow::{Context, anyhow, bail};
use overlay_core::Mode;

pub const USAGE: &str = "\
usage: multihub run --hub NAME=BUNDLE[,dial=IP:PORT][,frame=PORT][,link=NAME][,overlay=ADDR/LEN]
                    [--hub ...] [--via NAME=RULE ...] [--selected NAME] [--mode off|lan|full]
                    [--state-dir DIR] [--wireguard-go PATH] [--dll-dir DIR] [--debug]
  --hub       a hub to hold: its bundle, the address to dial instead of the bundle's
              (host:443 by default), wgframe's loopback UDP port (51821 + index), the
              WireGuard link's name, and an overlay address that replaces the bundle's
  --via       sends RULE (an IPv4 address, a network or a domain) through hub NAME's exit
  --selected  the hub that carries every captured flow no --via names (the first by default)
  --mode      the selected profile's mode; off captures the --via rules only (default)";

/// One hub as the command line names it.
#[derive(Debug, Clone)]
pub struct HubSpec {
    pub name: String,
    pub bundle: PathBuf,
    pub dial: Option<SocketAddrV4>,
    pub frame_port: u16,
    pub link: String,
    pub overlay: Option<(Ipv4Addr, u8)>,
}

/// A destination sent through one hub's exit.
#[derive(Debug, Clone)]
pub struct Via {
    pub hub: String,
    pub rule: String,
}

/// Everything `multihub run` was given.
#[derive(Debug, Clone)]
pub struct Args {
    pub hubs: Vec<HubSpec>,
    pub vias: Vec<Via>,
    pub selected: usize,
    pub mode: Mode,
    pub state_dir: PathBuf,
    pub wireguard_go: Option<PathBuf>,
    pub dll_dir: Option<PathBuf>,
    pub debug: bool,
}

/// Reads `multihub run ...`.
///
/// # Errors
/// Returns what is missing or malformed.
pub fn parse(words: &[String]) -> anyhow::Result<Args> {
    let Some((command, options)) = words.split_first() else {
        bail!("no command");
    };
    if command != "run" {
        bail!("unknown command {command:?}");
    }
    let mut hubs = Vec::new();
    let mut vias = Vec::new();
    let mut selected = None;
    let mut mode = Mode::Off;
    let mut state_dir = std::env::temp_dir().join("multihub");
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
            "--hub" => {
                let index = u16::try_from(hubs.len())?;
                hubs.push(hub_spec(value()?, index)?);
            }
            "--via" => {
                let (hub, rule) = split_pair(value()?)?;
                vias.push(Via { hub, rule });
            }
            "--selected" => selected = Some(value()?.clone()),
            "--mode" => mode = parse_mode(value()?)?,
            "--state-dir" => state_dir = PathBuf::from(value()?),
            "--wireguard-go" => wireguard_go = Some(PathBuf::from(value()?)),
            "--dll-dir" => dll_dir = Some(PathBuf::from(value()?)),
            "--debug" => debug = true,
            other => bail!("unknown option {other:?}"),
        }
    }
    if hubs.is_empty() {
        bail!("at least one --hub is needed");
    }
    let index_of = |name: &str| {
        hubs.iter()
            .position(|hub| hub.name == name)
            .ok_or_else(|| anyhow!("no hub is named {name:?}"))
    };
    for via in &vias {
        index_of(&via.hub)?;
    }
    let selected = selected.as_deref().map_or(Ok(0), index_of)?;
    Ok(Args {
        hubs,
        vias,
        selected,
        mode,
        state_dir,
        wireguard_go,
        dll_dir,
        debug,
    })
}

fn hub_spec(text: &str, index: u16) -> anyhow::Result<HubSpec> {
    let mut parts = text.split(',');
    let (name, bundle) = split_pair(parts.next().unwrap_or_default())?;
    let mut spec = HubSpec {
        link: format!("multihub-{name}"),
        name,
        bundle: PathBuf::from(bundle),
        dial: None,
        frame_port: 51821 + index,
        overlay: None,
    };
    for part in parts {
        let (key, value) = split_pair(part)?;
        match key.as_str() {
            "dial" => spec.dial = Some(value.parse().context("dial needs IP:PORT")?),
            "frame" => spec.frame_port = value.parse().context("frame needs a port")?,
            "link" => spec.link = value,
            "overlay" => spec.overlay = Some(parse_address(&value)?),
            other => bail!("unknown hub key {other:?}"),
        }
    }
    Ok(spec)
}

fn split_pair(text: &str) -> anyhow::Result<(String, String)> {
    let (key, value) = text
        .split_once('=')
        .with_context(|| format!("{text:?} is not KEY=VALUE"))?;
    Ok((key.to_owned(), value.to_owned()))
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

fn parse_mode(text: &str) -> anyhow::Result<Mode> {
    match text {
        "off" => Ok(Mode::Off),
        "lan" => Ok(Mode::Lan),
        "full" => Ok(Mode::Full),
        other => bail!("unknown mode {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn test_parse_two_hubs_gives_each_its_own_port_and_link() {
        let args = parse(&words(
            "run --hub a=/a.groupn,dial=10.211.55.2:8443 \
             --hub b=/b.groupn,dial=10.211.55.2:9443,overlay=10.67.0.12/24 \
             --via b=b.multihub.test --selected a",
        ))
        .unwrap();

        assert_eq!(args.hubs[0].frame_port, 51821);
        assert_eq!(args.hubs[1].frame_port, 51822);
        assert_eq!(args.hubs[1].link, "multihub-b");
        assert_eq!(
            args.hubs[1].overlay,
            Some((Ipv4Addr::new(10, 67, 0, 12), 24))
        );
        assert_eq!(args.selected, 0);
        assert_eq!(args.vias[0].hub, "b");
    }

    #[test]
    fn test_parse_via_to_an_unknown_hub_is_refused() {
        assert!(parse(&words("run --hub a=/a.groupn --via c=example.com")).is_err());
        assert!(parse(&words("run")).is_err());
    }
}

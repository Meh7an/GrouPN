//! M6.0's lab client: writes the lab hub's config and times plain REALITY dials through the toy
//! censor with GrouPN's own transport.

use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    str::FromStr,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use overlay_core::{RealityExit, TransportConfig, reality_keypair, short_id, vless_uuid};
use serde_json::{Value, json};
use shared::{
    DomainName, Exit, Host, PeerName, RealityPublicKey, ShortId, VlessUuid,
    hub::{HubConfig, HubTarget, HubUser},
};
use transport::Client;

const VISION_FLOW: &str = "xtls-rprx-vision";
const LAB_USER: &str = "lab-dial";
const LAB_WIREGUARD: &str = "127.0.0.1:51820";

const USAGE: &str = "usage:
  desync-dial keys --dir DIR --listen IP:PORT --name SNI --target HOST:PORT
  desync-dial run --lab DIR/client.json --label TEXT --count N [--gap-ms MS] [--csv FILE]";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keys") => keys(&Flags::parse(&args[1..])?),
        Some("run") => run(&Flags::parse(&args[1..])?).await,
        _ => bail!("{USAGE}"),
    }
}

/// `--name value` pairs, in any order.
#[derive(Debug)]
struct Flags(Vec<(String, String)>);

impl Flags {
    fn parse(args: &[String]) -> Result<Self> {
        let mut pairs = Vec::new();
        let mut rest = args.iter();
        while let Some(flag) = rest.next() {
            let name = flag
                .strip_prefix("--")
                .ok_or_else(|| anyhow!("expected a --flag, got {flag}\n{USAGE}"))?;
            let value = rest
                .next()
                .ok_or_else(|| anyhow!("--{name} needs a value\n{USAGE}"))?;
            pairs.push((name.to_owned(), value.clone()));
        }
        Ok(Self(pairs))
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn require(&self, name: &str) -> Result<&str> {
        self.get(name)
            .ok_or_else(|| anyhow!("--{name} is required\n{USAGE}"))
    }
}

/// Writes `hub.json` for `groupn-hub run --config` and `client.json` for `run`, with fresh keys.
fn keys(flags: &Flags) -> Result<()> {
    let dir = PathBuf::from(flags.require("dir")?);
    let listen: SocketAddr = flags.require("listen")?.parse()?;
    let name = flags.require("name")?;
    let (target_host, target_port) = flags
        .require("target")?
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("--target must be HOST:PORT"))?;

    let (private_key, public_key) = reality_keypair().map_err(|error| anyhow!("{error}"))?;
    let short_id = short_id().map_err(|error| anyhow!("{error}"))?;
    let uuid = vless_uuid().map_err(|error| anyhow!("{error}"))?;

    let hub = HubConfig {
        listen,
        server_name: DomainName::from_str(name)?,
        target: HubTarget {
            host: Host::from_str(target_host)?,
            port: target_port.parse()?,
        },
        private_key,
        short_ids: vec![short_id.clone()],
        max_time_difference_secs: None,
        wireguard: LAB_WIREGUARD.parse()?,
        users: vec![HubUser {
            name: PeerName::from_str(LAB_USER)?,
            uuid: uuid.clone(),
        }],
        cdn: None,
    };
    let client = json!({
        "server": listen.ip().to_string(),
        "port": listen.port(),
        "name": name,
        "public_key": public_key.to_text(),
        "short_id": short_id.expose_text().as_str(),
        "uuid": uuid.expose_text().as_str(),
    });

    fs::create_dir_all(&dir)?;
    write_private(&dir.join("hub.json"), &serde_json::to_string_pretty(&hub)?)?;
    write_private(
        &dir.join("client.json"),
        &serde_json::to_string_pretty(&client)?,
    )?;
    println!("wrote {}/hub.json and client.json", dir.display());
    Ok(())
}

/// Lab keys only, but still kept out of other users' reach like the hub's own files.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .open(path)
        .with_context(|| format!("open {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
}

fn lab_config(path: &str) -> Result<TransportConfig> {
    let lab: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let text = |key: &str| {
        lab[key]
            .as_str()
            .ok_or_else(|| anyhow!("{path}: {key} is missing"))
    };
    let port = lab["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .ok_or_else(|| anyhow!("{path}: port is missing"))?;
    Ok(TransportConfig {
        reality: RealityExit {
            server: Ipv4Addr::from_str(text("server")?)?,
            server_port: port,
            server_name: DomainName::from_str(text("name")?)?,
            public_key: RealityPublicKey::from_str(text("public_key")?)?,
            short_id: ShortId::from_str(text("short_id")?)?,
            uuid: VlessUuid::from_str(text("uuid")?)?,
            flow: VISION_FLOW,
        },
        cdn: None,
    })
}

/// One fresh REALITY handshake per dial, one after another, each timed from the TCP connect to
/// the server's verified certificate.
async fn run(flags: &Flags) -> Result<()> {
    let config = lab_config(flags.require("lab")?)?;
    let label = flags.require("label")?;
    let count: u32 = flags.require("count")?.parse()?;
    let gap = Duration::from_millis(flags.get("gap-ms").unwrap_or("200").parse()?);
    let mut csv = match flags.get("csv") {
        Some(path) => Some(OpenOptions::new().create(true).append(true).open(path)?),
        None => None,
    };

    let client = Client::new(None);
    let mut times = Vec::new();
    for dial in 1..=count {
        let started = Instant::now();
        let outcome = client.check(&config, Exit::Reality).await;
        let millis = started.elapsed().as_secs_f64() * 1000.0;
        let error = outcome.as_ref().err().map(ToString::to_string);
        if outcome.is_ok() {
            times.push(millis);
        }
        let error_text = error.as_deref().unwrap_or("");
        if let Some(file) = csv.as_mut() {
            writeln!(
                file,
                "{label},{dial},{},{millis:.1},{}",
                outcome.is_ok(),
                error_text.replace(',', ";")
            )?;
        }
        println!(
            "{label} {dial}/{count} ok={} {millis:.1} ms {error_text}",
            outcome.is_ok()
        );
        tokio::time::sleep(gap).await;
    }
    print_summary(label, count, &mut times);
    Ok(())
}

fn print_summary(label: &str, count: u32, times: &mut [f64]) {
    times.sort_by(f64::total_cmp);
    let at = |share: f64| {
        let index = ((times.len() as f64 - 1.0) * share).round() as usize;
        times.get(index).copied().unwrap_or(f64::NAN)
    };
    println!(
        "summary {label}: {}/{count} ok, p50 {:.1} ms, p90 {:.1} ms, max {:.1} ms",
        times.len(),
        at(0.5),
        at(0.9),
        at(1.0)
    );
}

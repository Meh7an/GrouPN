//! wireguard-go on a utun the OS names, configured over its UAPI socket, as the agent runs it.
//! The address and routes go through `ifconfig` and `route`.

use std::{
    fmt::Write as _,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::{Child, Command},
    sync::Mutex,
};

use super::{Drivers, KEEPALIVE_SECS, LinkConfig};

const UAPI_DIR: &str = "/var/run/wireguard";
const START_WAIT: Duration = Duration::from_secs(5);

/// A utun this process started wireguard-go on; [`down`] stops it.
#[derive(Debug)]
pub struct Link {
    utun: String,
    child: Mutex<Child>,
    routes: Vec<String>,
}

/// Starts wireguard-go, sends it the key and the hub as its peer, then sets the address and
/// routes.
///
/// # Errors
/// Returns the step that failed; wireguard-go is stopped then.
pub async fn up(config: &LinkConfig<'_>, drivers: &Drivers) -> anyhow::Result<Link> {
    let program = drivers
        .wireguard_go
        .clone()
        .context("macOS needs --wireguard-go")?;
    let name_file = drivers.state_dir.join(format!("{}.utun", config.name));
    let _ = std::fs::remove_file(&name_file);
    let child = Command::new(&program)
        .args(["-f", "utun"])
        .env("WG_TUN_NAME_FILE", &name_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    let utun = wait_for_name(&name_file).await?;
    let link = Link {
        utun,
        child: Mutex::new(child),
        routes: config.extra_routes().map(ToString::to_string).collect(),
    };
    if let Err(error) = configure(&link, config).await {
        down(&link).await;
        return Err(error);
    }
    Ok(link)
}

async fn wait_for_name(file: &PathBuf) -> anyhow::Result<String> {
    let started = Instant::now();
    loop {
        if let Ok(name) = std::fs::read_to_string(file) {
            let name = name.trim();
            if !name.is_empty() {
                return Ok(name.to_owned());
            }
        }
        if started.elapsed() > START_WAIT {
            bail!("wireguard-go did not name its utun within {START_WAIT:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn configure(link: &Link, config: &LinkConfig<'_>) -> anyhow::Result<()> {
    let mut request = String::from("set=1\n");
    let _ = writeln!(
        request,
        "private_key={}",
        hex(config.private_key.expose_bytes())
    );
    request.push_str("replace_peers=true\n");
    let _ = writeln!(request, "public_key={}", hex(config.hub_key.as_bytes()));
    let _ = writeln!(request, "endpoint=127.0.0.1:{}", config.frame_port);
    let _ = writeln!(request, "persistent_keepalive_interval={KEEPALIVE_SECS}");
    request.push_str("replace_allowed_ips=true\n");
    for network in config.allowed {
        let _ = writeln!(request, "allowed_ip={network}");
    }
    request.push('\n');
    let reply = uapi(&link.utun, &request).await?;
    if !reply.contains("errno=0") {
        bail!("wireguard-go refused the configuration: {}", reply.trim());
    }
    let address = config.address.to_string();
    let mtu = config.mtu.to_string();
    run(
        "ifconfig",
        &[
            &link.utun,
            "inet",
            &address,
            &address,
            "netmask",
            "255.255.255.255",
            "mtu",
            &mtu,
            "up",
        ],
    )
    .await?;
    let own = format!(
        "{}/{}",
        super::mask(config.address, config.prefix_len),
        config.prefix_len
    );
    for network in std::iter::once(&own).chain(&link.routes) {
        run(
            "route",
            &[
                "-q",
                "-n",
                "add",
                "-inet",
                network,
                "-interface",
                &link.utun,
            ],
        )
        .await?;
    }
    Ok(())
}

/// Stops wireguard-go, which takes the utun and its routes with it.
pub async fn down(link: &Link) {
    let mut child = link.child.lock().await;
    if let Err(error) = child.kill().await {
        tracing::warn!(utun = %link.utun, %error, "stopping wireguard-go failed");
    }
}

/// The hub peer's latest handshake and counters, from a UAPI `get`.
pub async fn stats(link: &Link) -> String {
    let Ok(reply) = uapi(&link.utun, "get=1\n\n").await else {
        return "uapi get failed".to_owned();
    };
    let field = |key: &str| {
        reply
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or("?")
            .to_owned()
    };
    let handshake: u64 = field("last_handshake_time_sec").parse().unwrap_or(0);
    let age = if handshake == 0 {
        "never".to_owned()
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        format!("{}s ago", now.saturating_sub(handshake))
    };
    format!(
        "{} hs {age} rx {} tx {}",
        link.utun,
        field("rx_bytes"),
        field("tx_bytes")
    )
}

async fn uapi(utun: &str, request: &str) -> anyhow::Result<String> {
    let path = format!("{UAPI_DIR}/{utun}.sock");
    let started = Instant::now();
    let mut stream = loop {
        match UnixStream::connect(&path).await {
            Ok(stream) => break stream,
            Err(_) if started.elapsed() < START_WAIT => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => return Err(error).with_context(|| format!("connecting {path}")),
        }
    };
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        reply.extend_from_slice(&buffer[..read]);
        if reply.ends_with(b"\n\n") {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

async fn run(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let output = Command::new(program).args(args).output().await?;
    if !output.status.success() {
        bail!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

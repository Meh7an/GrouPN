//! Kernel WireGuard through `ip` and `wg`. The agent drives the same kernel module over netlink;
//! the commands keep the spike small. The private key reaches `wg` on its stdin only.

use std::process::Stdio;

use anyhow::{Context, bail};
use tokio::{io::AsyncWriteExt, process::Command};

use super::{Drivers, KEEPALIVE_SECS, LinkConfig};

/// A link this process made; [`down`] deletes it.
#[derive(Debug)]
pub struct Link {
    name: String,
}

/// Makes the link, gives it the key and the hub as its peer at wgframe's port, its address and
/// its routes, and sets it up.
///
/// # Errors
/// Returns the first command that failed; the link is deleted then.
pub async fn up(config: &LinkConfig<'_>, _drivers: &Drivers) -> anyhow::Result<Link> {
    let name = config.name;
    let _ = run("ip", &["link", "del", "dev", name]).await;
    run("ip", &["link", "add", "dev", name, "type", "wireguard"]).await?;
    let link = Link {
        name: name.to_owned(),
    };
    if let Err(error) = configure(config).await {
        down(&link).await;
        return Err(error);
    }
    Ok(link)
}

async fn configure(config: &LinkConfig<'_>) -> anyhow::Result<()> {
    let name = config.name;
    let allowed = config
        .allowed
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let hub = config.hub_key.to_text();
    let endpoint = format!("127.0.0.1:{}", config.frame_port);
    let keepalive = KEEPALIVE_SECS.to_string();
    let mut key = config.private_key.expose_text().to_string();
    key.push('\n');
    run_with_input(
        "wg",
        &[
            "set",
            name,
            "private-key",
            "/dev/stdin",
            "peer",
            &hub,
            "endpoint",
            &endpoint,
            "allowed-ips",
            &allowed,
            "persistent-keepalive",
            &keepalive,
        ],
        key.as_bytes(),
    )
    .await?;
    let address = format!("{}/{}", config.address, config.prefix_len);
    run("ip", &["address", "add", &address, "dev", name]).await?;
    let mtu = config.mtu.to_string();
    run("ip", &["link", "set", "dev", name, "mtu", &mtu, "up"]).await?;
    for network in config.extra_routes() {
        let network = network.to_string();
        run("ip", &["route", "replace", &network, "dev", name]).await?;
    }
    Ok(())
}

/// Deletes the link, its address and routes with it.
pub async fn down(link: &Link) {
    if let Err(error) = run("ip", &["link", "del", "dev", &link.name]).await {
        tracing::warn!(link = %link.name, %error, "deleting the link failed");
    }
}

/// The hub peer's latest handshake and counters, from `wg show <link> dump`.
pub async fn stats(link: &Link) -> String {
    let output = Command::new("wg")
        .args(["show", &link.name, "dump"])
        .output()
        .await;
    let Ok(output) = output else {
        return "wg show failed".to_owned();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let Some(peer) = text.lines().nth(1) else {
        return "no peer".to_owned();
    };
    let fields: Vec<&str> = peer.split('\t').collect();
    match (fields.get(4), fields.get(5), fields.get(6)) {
        (Some(handshake), Some(received), Some(sent)) => {
            format!(
                "hs {} rx {received} tx {sent}",
                handshake_age(handshake.parse().unwrap_or(0))
            )
        }
        _ => "unreadable dump".to_owned(),
    }
}

fn handshake_age(unix_seconds: u64) -> String {
    if unix_seconds == 0 {
        return "never".to_owned();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    format!("{}s ago", now.saturating_sub(unix_seconds))
}

async fn run(program: &str, args: &[&str]) -> anyhow::Result<()> {
    run_with_input(program, args, &[]).await
}

async fn run_with_input(program: &str, args: &[&str], input: &[u8]) -> anyhow::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {program}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input).await?;
    }
    let output = child.wait_with_output().await?;
    if !output.status.success() {
        bail!(
            "{program} {}: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

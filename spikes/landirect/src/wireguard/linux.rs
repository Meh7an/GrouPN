//! Kernel WireGuard through `ip`, `wg` and `nft`. The agent drives the same kernel module over
//! netlink; the commands keep the spike small. The private key reaches `wg` on its stdin only.

use std::{io, net::Ipv4Addr, process::Stdio};

use anyhow::{Context, bail};
use shared::{Ipv4Network, WgPublicKey};
use socket2::Socket;
use tokio::{io::AsyncWriteExt, process::Command};

use super::{Drivers, LinkConfig, PeerStats};

const GUARD_TABLE: &str = "landirect";
const LOOSE_RP_FILTER: &[u8] = b"2\n";

/// A link this process made; [`down`] deletes it.
#[derive(Debug)]
pub struct Link {
    pub name: String,
}

/// The nftables table that keeps the direct link from forwarding; [`Guard::remove`] deletes it.
#[derive(Debug)]
pub struct Guard;

/// Makes the link, gives it the key, port and peers, its address and routes, sets it up, and
/// makes its reverse-path filter loose: a peer's packets may come in by either link while the
/// two sides switch.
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
    let mut args: Vec<String> = ["set", name, "private-key", "/dev/stdin"]
        .map(str::to_owned)
        .into();
    if let Some(port) = config.listen_port {
        args.extend(["listen-port".to_owned(), port.to_string()]);
    }
    for peer in config.peers {
        args.extend([
            "peer".to_owned(),
            peer.key.to_text(),
            "endpoint".to_owned(),
            peer.endpoint.to_string(),
            "persistent-keepalive".to_owned(),
            peer.keepalive.to_string(),
        ]);
        if !peer.allowed.is_empty() {
            let allowed = peer
                .allowed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            args.extend(["allowed-ips".to_owned(), allowed]);
        }
    }
    let mut key = config.private_key.expose_text().to_string();
    key.push('\n');
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_with_input("wg", &args, key.as_bytes()).await?;
    let address = format!("{}/{}", config.address, config.prefix_len);
    run("ip", &["address", "add", &address, "dev", name]).await?;
    let mtu = config.mtu.to_string();
    run("ip", &["link", "set", "dev", name, "mtu", &mtu, "up"]).await?;
    for network in config.extra_routes() {
        let network = network.to_string();
        run("ip", &["route", "replace", &network, "dev", name]).await?;
    }
    let rp_filter = format!("/proc/sys/net/ipv4/conf/{name}/rp_filter");
    std::fs::write(&rp_filter, LOOSE_RP_FILTER).with_context(|| format!("writing {rp_filter}"))?;
    Ok(())
}

/// Deletes the link, its address and routes with it.
pub async fn down(link: &Link) {
    if let Err(error) = run("ip", &["link", "del", "dev", &link.name]).await {
        tracing::warn!(link = %link.name, %error, "deleting the link failed");
    }
}

/// Nothing to prepare: a socket bound to the direct link reaches a peer with no route there.
///
/// # Errors
/// Never fails; the signature matches Windows'.
pub async fn prepare(_direct: &Link, _hub: &Link, _network: Ipv4Network) -> anyhow::Result<()> {
    Ok(())
}

/// Routes `network` into the direct link, from `source`, or takes that route out so the hub
/// link's subnet route carries it again.
///
/// # Errors
/// Returns the failed `ip` command.
pub async fn switch(
    direct: &Link,
    _hub: &Link,
    _key: &WgPublicKey,
    network: Ipv4Network,
    source: Ipv4Addr,
    to_direct: bool,
) -> anyhow::Result<()> {
    let network = network.to_string();
    if to_direct {
        let source = source.to_string();
        run(
            "ip",
            &[
                "route",
                "replace",
                &network,
                "dev",
                &direct.name,
                "src",
                &source,
            ],
        )
        .await
    } else {
        run("ip", &["route", "del", &network, "dev", &direct.name]).await
    }
}

/// Keeps a probe socket on the direct link (`SO_BINDTODEVICE`); the kernel treats a destination
/// with no route on the bound device as on-link there.
///
/// # Errors
/// Returns why the kernel refused the option.
pub fn bind_probe(link: &Link, socket: &Socket) -> io::Result<()> {
    socket.bind_device(Some(link.name.as_bytes()))
}

/// Every peer's counters, from `wg show <link> dump`.
pub async fn peers(link: &Link) -> Vec<PeerStats> {
    let Ok(output) = Command::new("wg")
        .args(["show", &link.name, "dump"])
        .output()
        .await
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .skip(1)
        .filter_map(parse_dump_line)
        .collect()
}

fn parse_dump_line(line: &str) -> Option<PeerStats> {
    let fields: Vec<&str> = line.split('\t').collect();
    Some(PeerStats {
        key: fields.first()?.parse().ok()?,
        handshake_unix: fields.get(4)?.parse().ok()?,
        received: fields.get(5)?.parse().ok()?,
        sent: fields.get(6)?.parse().ok()?,
    })
}

/// Drops whatever would be forwarded in from the direct link: a direct peer reaches this
/// device's overlay address and nothing behind it (Decision 4).
///
/// # Errors
/// Returns the failed `nft` command.
pub async fn guard(link: &Link) -> anyhow::Result<Guard> {
    let rules = format!(
        "table inet {GUARD_TABLE} {{\n\
         \tchain forward {{\n\
         \t\ttype filter hook forward priority filter; policy accept;\n\
         \t\tiifname \"{}\" counter drop\n\
         \t}}\n\
         }}\n",
        link.name
    );
    let _ = run("nft", &["delete", "table", "inet", GUARD_TABLE]).await;
    run_with_input("nft", &["-f", "-"], rules.as_bytes()).await?;
    Ok(Guard)
}

impl Guard {
    /// Deletes the table.
    pub async fn remove(self) {
        if let Err(error) = run("nft", &["delete", "table", "inet", GUARD_TABLE]).await {
            tracing::warn!(%error, "deleting the guard table failed");
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dump_line_reads_handshake_and_counters() {
        let line = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\t(none)\t10.211.55.6:51830\t\
                    10.66.0.13/32\t1766230000\t1480\t920\t2";

        let stats = parse_dump_line(line).unwrap();

        assert_eq!(stats.handshake_unix, 1_766_230_000);
        assert_eq!(stats.received, 1480);
        assert_eq!(stats.sent, 920);
    }
}

//! wireguard-go on a utun the OS names, configured over its UAPI socket, as the agent runs it.
//! The address and routes go through `ifconfig` and `route`.

use std::{
    ffi::CString,
    fmt::Write as _,
    io,
    net::Ipv4Addr,
    num::NonZeroU32,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use shared::{Ipv4Network, WgPublicKey};
use socket2::Socket;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    process::{Child, Command},
    sync::Mutex,
};

use super::{Drivers, LinkConfig, PeerStats};

const UAPI_DIR: &str = "/var/run/wireguard";
const START_WAIT: Duration = Duration::from_secs(5);

/// A utun this process started wireguard-go on; [`down`] stops it.
#[derive(Debug)]
pub struct Link {
    pub name: String,
    child: Mutex<Child>,
}

/// Nothing to keep: macOS forwards nothing unless `net.inet.ip.forwarding` is on.
#[derive(Debug)]
pub struct Guard;

/// Starts wireguard-go, sends it the key, port and peers, then sets the address and routes.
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
        name: utun,
        child: Mutex::new(child),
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
    if let Some(port) = config.listen_port {
        let _ = writeln!(request, "listen_port={port}");
    }
    request.push_str("replace_peers=true\n");
    for peer in config.peers {
        let _ = writeln!(request, "public_key={}", hex(peer.key.as_bytes()));
        let _ = writeln!(request, "endpoint={}", peer.endpoint);
        let _ = writeln!(request, "persistent_keepalive_interval={}", peer.keepalive);
        request.push_str("replace_allowed_ips=true\n");
        for network in &peer.allowed {
            let _ = writeln!(request, "allowed_ip={network}");
        }
    }
    request.push('\n');
    let reply = uapi(&link.name, &request).await?;
    if !reply.contains("errno=0") {
        bail!("wireguard-go refused the configuration: {}", reply.trim());
    }
    let address = config.address.to_string();
    let mtu = config.mtu.to_string();
    run(
        "ifconfig",
        &[
            &link.name,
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
    let own = (config.prefix_len < 32)
        .then(|| {
            Ipv4Network::new(
                super::mask(config.address, config.prefix_len),
                config.prefix_len,
            )
        })
        .transpose()?;
    for network in own.iter().chain(config.extra_routes()) {
        route(link, "add", *network).await?;
    }
    Ok(())
}

/// Stops wireguard-go, which takes the utun and its routes with it.
pub async fn down(link: &Link) {
    let mut child = link.child.lock().await;
    if let Err(error) = child.kill().await {
        tracing::warn!(utun = %link.name, %error, "stopping wireguard-go failed");
    }
}

/// Adds `network` as a route scoped to the direct utun, which only sockets bound there use: the
/// probes find it, everything else still takes the hub utun's subnet route.
///
/// # Errors
/// Returns the failed `route` command.
pub async fn prepare(direct: &Link, _hub: &Link, network: Ipv4Network) -> anyhow::Result<()> {
    let network = network.to_string();
    run(
        "route",
        &[
            "-q",
            "-n",
            "add",
            "-inet",
            &network,
            "-interface",
            &direct.name,
            "-ifscope",
            &direct.name,
        ],
    )
    .await
}

/// Routes `network` into the direct utun, or takes that route out so the hub utun's subnet
/// route carries it again. The source is the direct utun's address, the same overlay address.
///
/// # Errors
/// Returns the failed `route` command.
pub async fn switch(
    direct: &Link,
    _hub: &Link,
    _key: &WgPublicKey,
    network: Ipv4Network,
    _source: Ipv4Addr,
    to_direct: bool,
) -> anyhow::Result<()> {
    route(direct, if to_direct { "add" } else { "delete" }, network).await
}

async fn route(link: &Link, verb: &str, network: Ipv4Network) -> anyhow::Result<()> {
    let network = network.to_string();
    run(
        "route",
        &[
            "-q",
            "-n",
            verb,
            "-inet",
            &network,
            "-interface",
            &link.name,
        ],
    )
    .await
}

unsafe extern "C" {
    fn if_nametoindex(name: *const std::ffi::c_char) -> u32;
}

/// Keeps a probe socket on the direct utun (`IP_BOUND_IF`).
///
/// # Errors
/// Returns an unknown utun, or why the kernel refused the option.
pub fn bind_probe(link: &Link, socket: &Socket) -> io::Result<()> {
    let name = CString::new(link.name.as_str()).map_err(io::Error::other)?;
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let index = unsafe { if_nametoindex(name.as_ptr()) };
    socket.bind_device_by_index_v4(Some(
        NonZeroU32::new(index).ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?,
    ))
}

/// Every peer's counters, from a UAPI `get`.
pub async fn peers(link: &Link) -> Vec<PeerStats> {
    let Ok(reply) = uapi(&link.name, "get=1\n\n").await else {
        return Vec::new();
    };
    parse_get(&reply)
}

fn parse_get(reply: &str) -> Vec<PeerStats> {
    let mut peers = Vec::new();
    let mut current: Option<PeerStats> = None;
    for line in reply.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "public_key" => {
                peers.extend(current.take());
                current = unhex(value).map(|bytes| PeerStats {
                    key: WgPublicKey::from_bytes(bytes),
                    handshake_unix: 0,
                    received: 0,
                    sent: 0,
                });
            }
            "last_handshake_time_sec" => {
                if let Some(peer) = current.as_mut() {
                    peer.handshake_unix = value.parse().unwrap_or(0);
                }
            }
            "rx_bytes" => {
                if let Some(peer) = current.as_mut() {
                    peer.received = value.parse().unwrap_or(0);
                }
            }
            "tx_bytes" => {
                if let Some(peer) = current.as_mut() {
                    peer.sent = value.parse().unwrap_or(0);
                }
            }
            _ => {}
        }
    }
    peers.extend(current);
    peers
}

/// Nothing to set up on macOS.
///
/// # Errors
/// Never fails; the signature matches Linux's.
pub async fn guard(_link: &Link) -> anyhow::Result<Guard> {
    Ok(Guard)
}

impl Guard {
    /// Nothing to remove.
    pub async fn remove(self) {}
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

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0u8; 32];
    if text.len() != 64 {
        return None;
    }
    for (slot, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_get_reads_each_peer() {
        let one = "01".repeat(32);
        let two = "02".repeat(32);
        let reply = format!(
            "private_key=00\nlisten_port=51830\npublic_key={one}\nrx_bytes=148\ntx_bytes=92\n\
             last_handshake_time_sec=1766230000\npublic_key={two}\nrx_bytes=0\nerrno=0\n\n"
        );

        let peers = parse_get(&reply);

        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].key.as_bytes(), &[1u8; 32]);
        assert_eq!(peers[0].received, 148);
        assert_eq!(peers[0].handshake_unix, 1_766_230_000);
        assert_eq!(peers[1].handshake_unix, 0);
    }
}

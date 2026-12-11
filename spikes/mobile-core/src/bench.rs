//! Checks run from inside the app, so their sockets enter the VPN like any app's: a TCP
//! throughput run against `lab/bench_peer.py`, a connect time, and a name lookup.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

const CHUNK: usize = 64 * 1024;
const STALL: Duration = Duration::from_secs(5);

/// Sends (`upload`) or receives for `length`, returning megabits per second.
///
/// # Errors
/// Returns why the connection failed before any data moved.
pub async fn throughput(peer: SocketAddr, upload: bool, length: Duration) -> Result<f64> {
    let mut stream = timeout(STALL, TcpStream::connect(peer))
        .await
        .with_context(|| format!("connecting to the bench peer {peer} timed out"))?
        .with_context(|| format!("connecting to the bench peer {peer}"))?;
    stream.set_nodelay(true)?;
    stream.write_all(if upload { b"u" } else { b"d" }).await?;
    let mut buf = vec![0u8; CHUNK];
    let mut bytes = 0u64;
    let started = Instant::now();
    while started.elapsed() < length {
        let moved = if upload {
            timeout(STALL, stream.write_all(&buf))
                .await
                .map(|written| written.map(|()| CHUNK))
        } else {
            timeout(STALL, stream.read(&mut buf)).await
        };
        match moved {
            Ok(Ok(moved)) if moved > 0 => bytes += moved as u64,
            Ok(Ok(_) | Err(_)) => break,
            Err(_) => bail!("the stream stalled for {} s", STALL.as_secs()),
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    Ok(bytes as f64 * 8.0 / seconds / 1_000_000.0)
}

/// Returns how long a TCP connect to `target` takes, in milliseconds.
///
/// # Errors
/// Returns why the connect failed.
pub async fn connect_time(target: SocketAddr) -> Result<f64> {
    let started = Instant::now();
    TcpStream::connect(target)
        .await
        .with_context(|| format!("connecting to {target}"))?;
    Ok(started.elapsed().as_secs_f64() * 1000.0)
}

/// Resolves `name` through the system resolver, which the VpnService points at the router.
///
/// # Errors
/// Returns why the lookup failed.
pub async fn lookup(name: &str) -> Result<Vec<String>> {
    let addresses = tokio::net::lookup_host((name, 443))
        .await
        .with_context(|| format!("looking up {name}"))?;
    Ok(addresses.map(|address| address.ip().to_string()).collect())
}

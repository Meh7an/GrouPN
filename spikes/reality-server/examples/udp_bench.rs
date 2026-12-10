//! Drives WireGuard-sized datagrams through the frame path for the in-process against loopback
//! comparison: `udp_bench up|down NODE_SIDE HUB_SIDE SECS [MBPS]`. NODE_SIDE is wgframe's client
//! UDP address (where a node's WireGuard sends); HUB_SIDE is where the hub's wgframe delivers
//! (WireGuard's address on the hub), bound here. Prints the delivered rate in Mbps.

use std::{
    env,
    net::SocketAddr,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::{net::UdpSocket, runtime::Builder, time::sleep};

const DATAGRAM: usize = 1420;
const WARMUP: Duration = Duration::from_secs(1);

type Error = Box<dyn std::error::Error>;

/// Sends datagrams on the connected `socket` until `stop`, at most `mbps` when it is not zero.
async fn flood(socket: Arc<UdpSocket>, mbps: u64, stop: Arc<AtomicBool>) {
    let datagram = [0x5a; DATAGRAM];
    let started = Instant::now();
    let mut sent: u64 = 0;
    while !stop.load(Ordering::Relaxed) {
        if mbps > 0 {
            let allowed = started.elapsed().as_secs_f64() * mbps as f64 * 1e6 / 8.0;
            if sent as f64 > allowed {
                tokio::task::yield_now().await;
                continue;
            }
        }
        if socket.send(&datagram).await.is_ok() {
            sent += DATAGRAM as u64;
        }
    }
}

/// Counts bytes received after the warm-up, until `stop`.
async fn count(socket: Arc<UdpSocket>, counted: Arc<AtomicU64>, stop: Arc<AtomicBool>) {
    let mut buffer = [0; 2048];
    let started = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let received = tokio::time::timeout(Duration::from_millis(100), socket.recv(&mut buffer));
        if let Ok(Ok(len)) = received.await
            && started.elapsed() >= WARMUP
        {
            counted.fetch_add(len as u64, Ordering::Relaxed);
        }
    }
}

async fn run(
    up: bool,
    node_side: SocketAddr,
    hub_side: SocketAddr,
    secs: u64,
    mbps: u64,
) -> Result<f64, Error> {
    let node = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let hub = Arc::new(UdpSocket::bind(hub_side).await?);
    // The hub side learns wgframe's socket from a first datagram, as WireGuard would.
    node.send_to(b"hello", node_side).await?;
    let mut buffer = [0; 64];
    let (_, hub_peer) = tokio::time::timeout(Duration::from_secs(5), hub.recv_from(&mut buffer))
        .await
        .map_err(|_| "no datagram reached the hub side")??;
    hub.connect(hub_peer).await?;
    node.connect(node_side).await?;
    let (sender, receiver) = if up {
        (Arc::clone(&node), Arc::clone(&hub))
    } else {
        (Arc::clone(&hub), Arc::clone(&node))
    };
    let stop = Arc::new(AtomicBool::new(false));
    let counted = Arc::new(AtomicU64::new(0));
    let flooding = tokio::spawn(flood(sender, mbps, Arc::clone(&stop)));
    let counting = tokio::spawn(count(receiver, Arc::clone(&counted), Arc::clone(&stop)));
    sleep(WARMUP + Duration::from_secs(secs)).await;
    stop.store(true, Ordering::Relaxed);
    flooding.await?;
    counting.await?;
    Ok(counted.load(Ordering::Relaxed) as f64 * 8.0 / secs as f64 / 1e6)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let parsed = match arguments.as_slice() {
        [direction, node, hub, secs, rest @ ..] if rest.len() <= 1 => (|| {
            let up = match direction.as_str() {
                "up" => true,
                "down" => false,
                _ => return None,
            };
            let mbps = rest.first().map_or(Some(0), |mbps| mbps.parse().ok())?;
            Some((
                up,
                node.parse().ok()?,
                hub.parse().ok()?,
                secs.parse().ok()?,
                mbps,
            ))
        })(),
        _ => None,
    };
    let Some((up, node, hub, secs, mbps)) = parsed else {
        eprintln!("usage: udp_bench up|down NODE_SIDE HUB_SIDE SECS [MBPS]");
        return ExitCode::FAILURE;
    };
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("no runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(up, node, hub, secs, mbps)) {
        Ok(rate) => {
            println!("{rate:.0}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("udp_bench: {error}");
            ExitCode::FAILURE
        }
    }
}

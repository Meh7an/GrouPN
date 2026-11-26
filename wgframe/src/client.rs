//! The node side: WireGuard's UDP endpoint, carried over one reconnecting TCP stream.

use std::{convert::Infallible, io, mem, net::SocketAddr, sync::Arc, time::Duration};

use tokio::{
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    time::{Instant, sleep_until, timeout},
};
use tracing::{debug, info, warn};

use crate::{
    error::Error,
    pump::{BufferPool, Delivery, LatestSource, QUEUE_LEN, StreamEnd, downlink, enqueue, uplink},
    socket::{bind_udp, tune_tcp},
    stall::StallWatch,
    task::Scoped,
};

const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_REDIAL_INTERVAL: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// While the upstream stays down, one failed attempt in this many is logged as a warning.
const FAILURES_PER_WARNING: u32 = 60;

/// Settings for a [`Client`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClientConfig {
    /// Where WireGuard sends its datagrams, its peer endpoint: `127.0.0.1:51821` on a node.
    pub udp_listen: SocketAddr,
    /// The stream's far end, the local proxy's inbound: `127.0.0.1:7000` on a node.
    pub tcp_upstream: SocketAddr,
    /// How long a WireGuard handshake initiation may go unanswered, with nothing at all coming
    /// back, before the stream counts as dead and is replaced.
    pub stall_timeout: Duration,
    /// The shortest time between two connection attempts.
    pub redial_interval: Duration,
}

impl ClientConfig {
    /// Creates settings with a 15 s stall timeout and a 1 s redial interval.
    pub fn new(udp_listen: SocketAddr, tcp_upstream: SocketAddr) -> Self {
        Self {
            udp_listen,
            tcp_upstream,
            stall_timeout: DEFAULT_STALL_TIMEOUT,
            redial_interval: DEFAULT_REDIAL_INTERVAL,
        }
    }
}

/// A client with WireGuard's endpoint bound, ready to [`run`](Self::run).
#[derive(Debug)]
pub struct Client {
    config: ClientConfig,
    socket: Arc<UdpSocket>,
}

impl Client {
    /// Binds WireGuard's UDP endpoint. Must be called inside a Tokio runtime.
    ///
    /// # Errors
    /// Returns [`Error::BindUdp`] when the address cannot be bound.
    pub async fn bind(config: ClientConfig) -> Result<Self, Error> {
        let addr = config.udp_listen;
        let socket = bind_udp(addr).map_err(|source| Error::BindUdp { addr, source })?;
        Ok(Self {
            config,
            socket: Arc::new(socket),
        })
    }

    /// Returns the bound UDP address.
    ///
    /// # Errors
    /// Returns the OS error from querying the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Carries WireGuard's datagrams over one TCP stream until the UDP socket fails.
    ///
    /// The stream is replaced when it closes, fails or stalls, with at most one connection
    /// attempt per redial interval. Datagrams queue up while no stream is open, and a full
    /// queue drops new ones.
    ///
    /// # Errors
    /// Returns [`Error::UdpReceive`] when receiving from WireGuard fails.
    pub async fn run(self) -> Result<Infallible, Error> {
        let source = Arc::new(LatestSource::default());
        let pool = Arc::new(BufferPool::default());
        let (queue, mut queued) = mpsc::channel(QUEUE_LEN);
        let reader = Scoped::spawn(read_wireguard(
            Arc::clone(&self.socket),
            Arc::clone(&source),
            queue,
            Arc::clone(&pool),
        ));
        tokio::select! {
            stopped = reader => Err(Error::UdpReceive(stopped.unwrap_or_else(io::Error::other))),
            never = self.keep_connected(&mut queued, &source, &pool) => match never {},
        }
    }

    async fn keep_connected(
        &self,
        queued: &mut mpsc::Receiver<Vec<u8>>,
        source: &Arc<LatestSource>,
        pool: &BufferPool,
    ) -> Infallible {
        let upstream = self.config.tcp_upstream;
        let mut failures: u32 = 0;
        loop {
            let attempt = Instant::now();
            match connect(upstream).await {
                Ok(stream) => {
                    info!(%upstream, "connected");
                    failures = 0;
                    match self.carry(stream, queued, source, pool).await {
                        end @ StreamEnd::Stalled(_) => {
                            warn!(%upstream, reason = %end, "replacing a stalled stream");
                        }
                        end => info!(%upstream, reason = %end, "stream closed, reconnecting"),
                    }
                }
                Err(error) => {
                    failures = failures.saturating_add(1);
                    if failures == 1 || failures.is_multiple_of(FAILURES_PER_WARNING) {
                        warn!(%upstream, %error, failures, "connecting failed");
                    } else {
                        debug!(%upstream, %error, failures, "connecting failed");
                    }
                }
            }
            sleep_until(attempt + self.config.redial_interval).await;
        }
    }

    async fn carry(
        &self,
        stream: TcpStream,
        queued: &mut mpsc::Receiver<Vec<u8>>,
        source: &Arc<LatestSource>,
        pool: &BufferPool,
    ) -> StreamEnd {
        let (read, write) = stream.into_split();
        let watch = Arc::new(StallWatch::new(Instant::now()));
        let delivery = Delivery::LatestSource {
            socket: Arc::clone(&self.socket),
            source: Arc::clone(source),
        };
        let down = Scoped::spawn(downlink(read, delivery, Some(Arc::clone(&watch))));
        tokio::select! {
            end = uplink(write, queued, pool, Some(&watch)) => end,
            waited = watch.stalled(self.config.stall_timeout) => StreamEnd::Stalled(waited),
            end = down => end.unwrap_or_else(StreamEnd::Task),
        }
    }
}

async fn connect(upstream: SocketAddr) -> io::Result<TcpStream> {
    let stream = timeout(CONNECT_TIMEOUT, TcpStream::connect(upstream))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "connecting timed out"))??;
    tune_tcp(&stream);
    Ok(stream)
}

/// Queues WireGuard's datagrams and remembers where they came from, until the socket fails.
async fn read_wireguard(
    socket: Arc<UdpSocket>,
    source: Arc<LatestSource>,
    queue: mpsc::Sender<Vec<u8>>,
    pool: Arc<BufferPool>,
) -> io::Error {
    let mut buffer = pool.take();
    loop {
        match socket.recv_buf_from(&mut buffer).await {
            Ok((_, from)) => {
                source.set(from);
                enqueue(&queue, &pool, mem::replace(&mut buffer, pool.take()));
            }
            Err(error) if is_icmp_report(&error) => {
                debug!(%error, "WireGuard's address was unreachable for an earlier datagram");
            }
            Err(error) => return error,
        }
    }
}

/// Reports whether a receive error is an ICMP error left by an earlier send rather than a
/// failure of the socket. Windows reports port-unreachable this way on the next receive
/// (WSAECONNRESET); Go's runtime turns that report off, Rust's does not.
fn is_icmp_report(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused
    )
}

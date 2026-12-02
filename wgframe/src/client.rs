//! The node side: WireGuard's UDP endpoint, carried over one reconnecting stream.

use std::{convert::Infallible, io, mem, net::SocketAddr, sync::Arc, time::Duration};

use tokio::{
    net::UdpSocket,
    sync::{mpsc, watch},
    time::{Instant, sleep_until, timeout},
};
use tracing::{debug, info, warn};

use crate::{
    error::Error,
    pump::{BufferPool, Delivery, LatestSource, QUEUE_LEN, StreamEnd, downlink, enqueue, uplink},
    socket::bind_udp,
    stall::StallWatch,
    task::Scoped,
    upstream::Upstream,
};

const DEFAULT_STALL_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_REDIAL_INTERVAL: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// While the upstream stays down, one failed attempt in this many is logged as a warning.
const FAILURES_PER_WARNING: u32 = 60;

/// Settings for a [`Client`]. The upstream is a TCP address for the command line, or the
/// embedding program's own [`Upstream`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ClientConfig<U = SocketAddr> {
    /// Where WireGuard sends its datagrams, its peer endpoint: `127.0.0.1:51821` on a node.
    pub udp_listen: SocketAddr,
    /// The stream's far end: a local proxy's inbound, or the agent's in-process transport.
    pub upstream: U,
    /// How long a WireGuard handshake initiation may go unanswered, with nothing at all coming
    /// back, before the stream counts as dead and is replaced.
    pub stall_timeout: Duration,
    /// The shortest time between two connection attempts.
    pub redial_interval: Duration,
}

impl<U> ClientConfig<U> {
    /// Creates settings with a 15 s stall timeout and a 1 s redial interval.
    pub fn new(udp_listen: SocketAddr, upstream: U) -> Self {
        Self {
            udp_listen,
            upstream,
            stall_timeout: DEFAULT_STALL_TIMEOUT,
            redial_interval: DEFAULT_REDIAL_INTERVAL,
        }
    }
}

/// What a client's stream has done so far, for a supervisor's health checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamStatus {
    /// Whether a stream is open now.
    pub open: bool,
    /// Streams opened since the client started.
    pub opened: u64,
    /// Streams replaced because WireGuard's handshakes went unanswered: the one-way stream.
    pub stalls: u64,
    /// Failed attempts in a row to open a stream; zero once one opens.
    pub failures: u32,
}

/// A client with WireGuard's endpoint bound, ready to [`run`](Self::run).
#[derive(Debug)]
pub struct Client<U = SocketAddr> {
    config: ClientConfig<U>,
    socket: Arc<UdpSocket>,
    status: watch::Sender<StreamStatus>,
}

impl<U: Upstream> Client<U> {
    /// Binds WireGuard's UDP endpoint. Must be called inside a Tokio runtime.
    ///
    /// # Errors
    /// Returns [`Error::BindUdp`] when the address cannot be bound.
    pub async fn bind(config: ClientConfig<U>) -> Result<Self, Error> {
        let addr = config.udp_listen;
        let socket = bind_udp(addr).map_err(|source| Error::BindUdp { addr, source })?;
        Ok(Self {
            config,
            socket: Arc::new(socket),
            status: watch::Sender::new(StreamStatus::default()),
        })
    }

    /// Returns a receiver that sees every change to the stream's status.
    pub fn status(&self) -> watch::Receiver<StreamStatus> {
        self.status.subscribe()
    }

    /// Returns the bound UDP address.
    ///
    /// # Errors
    /// Returns the OS error from querying the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Carries WireGuard's datagrams over one stream until the UDP socket fails.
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
        let upstream = &self.config.upstream;
        loop {
            let attempt = Instant::now();
            match open(upstream).await {
                Ok(halves) => {
                    info!(%upstream, "connected");
                    self.status.send_modify(|status| {
                        status.open = true;
                        status.opened = status.opened.saturating_add(1);
                        status.failures = 0;
                    });
                    let end = self.carry(halves, queued, source, pool).await;
                    let stalled = matches!(end, StreamEnd::Stalled(_));
                    self.status.send_modify(|status| {
                        status.open = false;
                        if stalled {
                            status.stalls = status.stalls.saturating_add(1);
                        }
                    });
                    if stalled {
                        warn!(%upstream, reason = %end, "replacing a stalled stream");
                    } else {
                        info!(%upstream, reason = %end, "stream closed, reconnecting");
                    }
                }
                Err(error) => {
                    let mut failures = 0;
                    self.status.send_modify(|status| {
                        status.failures = status.failures.saturating_add(1);
                        failures = status.failures;
                    });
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
        (read, write): (U::Reader, U::Writer),
        queued: &mut mpsc::Receiver<Vec<u8>>,
        source: &Arc<LatestSource>,
        pool: &BufferPool,
    ) -> StreamEnd {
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

async fn open<U: Upstream>(upstream: &U) -> io::Result<(U::Reader, U::Writer)> {
    timeout(CONNECT_TIMEOUT, upstream.open())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "connecting timed out"))?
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

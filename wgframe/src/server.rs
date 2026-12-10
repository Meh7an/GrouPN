//! The hub side: each TCP stream gets its own connected UDP socket to WireGuard.

use std::{convert::Infallible, io, mem, net::SocketAddr, sync::Arc, time::Duration};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinSet,
    time::{Instant, sleep},
};
use tracing::{error, info, warn};

use crate::{
    error::Error,
    pump::{BufferPool, Delivery, QUEUE_LEN, StreamEnd, downlink, enqueue, uplink},
    socket::{connect_udp, tune_tcp},
    task::Scoped,
};

const DEFAULT_UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

/// Settings for a [`Server`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ServerConfig {
    /// Where the proxy delivers the streams: `127.0.0.1:7001` on the hub.
    pub tcp_listen: SocketAddr,
    /// WireGuard's UDP endpoint: `127.0.0.1:51820` on the hub.
    pub udp_target: SocketAddr,
    /// How long a stream's WireGuard socket may receive nothing before the whole stream is
    /// closed. The client then reconnects and gets a fresh socket.
    pub udp_idle_timeout: Duration,
}

impl ServerConfig {
    /// Creates settings with the Go tool's 5-minute idle timeout.
    pub fn new(tcp_listen: SocketAddr, udp_target: SocketAddr) -> Self {
        Self {
            tcp_listen,
            udp_target,
            udp_idle_timeout: DEFAULT_UDP_IDLE_TIMEOUT,
        }
    }
}

/// A server with its TCP listener bound, ready to [`run`](Self::run).
#[derive(Debug)]
pub struct Server {
    config: ServerConfig,
    listener: TcpListener,
}

impl Server {
    /// Listens for TCP streams. Must be called inside a Tokio runtime.
    ///
    /// # Errors
    /// Returns [`Error::ListenTcp`] when the address cannot be bound.
    pub async fn bind(config: ServerConfig) -> Result<Self, Error> {
        let addr = config.tcp_listen;
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|source| Error::ListenTcp { addr, source })?;
        Ok(Self { config, listener })
    }

    /// Returns the bound TCP address.
    ///
    /// # Errors
    /// Returns the OS error from querying the socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Serves streams until dropped. A failed accept is logged and retried, and each stream
    /// closes as a whole when either of its directions ends.
    pub async fn run(self) -> Infallible {
        let mut streams = JoinSet::new();
        loop {
            tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, from)) => {
                        streams.spawn(serve(stream, from, self.config.clone()));
                    }
                    Err(error) => {
                        warn!(%error, "accepting a stream failed");
                        sleep(ACCEPT_RETRY).await;
                    }
                },
                Some(finished) = streams.join_next(), if !streams.is_empty() => {
                    if let Err(failure) = finished {
                        error!(%failure, "a stream task failed");
                    }
                }
            }
        }
    }
}

/// Carries one stream that is already open, such as a proxy's decrypted stream in the same
/// process, as [`Server::run`] carries each accepted one. `from` names it in the logs.
pub async fn serve_stream<S>(stream: S, from: SocketAddr, config: &ServerConfig)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (read, write) = tokio::io::split(stream);
    serve_halves(read, write, from, config).await;
}

async fn serve(stream: TcpStream, from: SocketAddr, config: ServerConfig) {
    tune_tcp(&stream);
    let (read, write) = stream.into_split();
    serve_halves(read, write, from, &config).await;
}

async fn serve_halves<R, W>(read: R, write: W, from: SocketAddr, config: &ServerConfig)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let socket = match connect_udp(config.udp_target) {
        Ok(socket) => Arc::new(socket),
        Err(error) => {
            warn!(%from, %error, "opening the WireGuard socket failed");
            return;
        }
    };
    info!(%from, "stream opened");
    let end = carry(read, write, socket, config.udp_idle_timeout).await;
    info!(%from, reason = %end, "stream closed");
}

async fn carry<R, W>(read: R, write: W, socket: Arc<UdpSocket>, idle_timeout: Duration) -> StreamEnd
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let pool = Arc::new(BufferPool::default());
    let (queue, mut queued) = mpsc::channel(QUEUE_LEN);
    let mut reader = Scoped::spawn(read_wireguard(
        Arc::clone(&socket),
        queue,
        Arc::clone(&pool),
        idle_timeout,
    ));
    let down = Scoped::spawn(downlink(read, Delivery::Connected(socket), None));
    tokio::select! {
        // The reader closes the queue as it ends, so the uplink can see that first; the
        // reader's own result says why.
        end = uplink(write, &mut queued, &pool, None) => match end {
            StreamEnd::QueueClosed => (&mut reader).await.unwrap_or_else(StreamEnd::Task),
            end => end,
        },
        end = &mut reader => end.unwrap_or_else(StreamEnd::Task),
        end = down => end.unwrap_or_else(StreamEnd::Task),
    }
}

/// Queues WireGuard's datagrams for one stream until the socket fails or stays silent for
/// `idle_timeout`.
async fn read_wireguard(
    socket: Arc<UdpSocket>,
    queue: mpsc::Sender<Vec<u8>>,
    pool: Arc<BufferPool>,
    idle_timeout: Duration,
) -> StreamEnd {
    // The timer is re-armed only when it fires, not once per datagram.
    let idle = sleep(idle_timeout);
    tokio::pin!(idle);
    let mut last_received = Instant::now();
    let mut buffer = pool.take();
    loop {
        tokio::select! {
            biased;
            received = socket.recv_buf(&mut buffer) => match received {
                Ok(_) => {
                    last_received = Instant::now();
                    enqueue(&queue, &pool, mem::replace(&mut buffer, pool.take()));
                }
                Err(error) => return StreamEnd::Udp(error),
            },
            () = &mut idle => {
                if last_received.elapsed() >= idle_timeout {
                    return StreamEnd::Idle(idle_timeout);
                }
                idle.as_mut().reset(last_received + idle_timeout);
            }
        }
    }
}

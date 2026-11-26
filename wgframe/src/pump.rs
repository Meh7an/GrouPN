//! The two directions of a stream, and where each one hands its datagrams.

use std::{
    io,
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::UdpSocket,
    sync::mpsc,
    task::JoinError,
    time::Instant,
};
use tracing::trace;

use crate::{
    frame::{FrameReader, FrameWriter, MAX_DATAGRAM},
    stall::{StallWatch, is_handshake_initiation},
};

/// Datagrams waiting for the stream, as in the Go tool.
pub(crate) const QUEUE_LEN: usize = 4096;
/// The most datagrams the uplink takes from the queue at once.
const UPLINK_BATCH: usize = 64;
/// Spare buffers kept for reuse. Steady traffic cycles only a few; a drained backlog frees the
/// rest.
const POOL_LIMIT: usize = 64;

/// Why a stream ended.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StreamEnd {
    #[error("the other end closed the stream")]
    Closed,
    #[error("stream error: {0}")]
    Tcp(io::Error),
    #[error("WireGuard socket error: {0}")]
    Udp(io::Error),
    #[error("nothing from WireGuard for {0:?}")]
    Idle(Duration),
    #[error("WireGuard handshakes unanswered for {0:?}")]
    Stalled(Duration),
    #[error("the datagram queue closed")]
    QueueClosed,
    #[error("a stream task failed: {0}")]
    Task(JoinError),
}

/// Datagram buffers that the uplink hands back to the reader once written, as the Go tool's
/// `sync.Pool` does, so steady traffic allocates nothing per datagram.
#[derive(Debug, Default)]
pub(crate) struct BufferPool(Mutex<Vec<Vec<u8>>>);

impl BufferPool {
    /// Returns an empty buffer with room for any datagram.
    pub(crate) fn take(&self) -> Vec<u8> {
        lock(&self.0)
            .pop()
            .unwrap_or_else(|| Vec::with_capacity(MAX_DATAGRAM))
    }

    /// Takes `buffer` back for reuse, or frees it when the pool is full.
    pub(crate) fn give(&self, mut buffer: Vec<u8>) {
        buffer.clear();
        let mut spare = lock(&self.0);
        if spare.len() < POOL_LIMIT {
            spare.push(buffer);
        }
    }
}

/// Queues a datagram for the uplink. A full queue drops it, as a congested link would, and a
/// closed queue means its stream is closing; either way the buffer goes back to the pool.
pub(crate) fn enqueue(queue: &mpsc::Sender<Vec<u8>>, pool: &BufferPool, datagram: Vec<u8>) {
    match queue.try_reserve() {
        Ok(permit) => permit.send(datagram),
        Err(_) => pool.give(datagram),
    }
}

/// Writes queued datagrams up the stream. It flushes whenever the queue runs dry, so a burst
/// goes out in large writes and a lone datagram is never held back.
pub(crate) async fn uplink<W: AsyncWrite + Unpin>(
    stream: W,
    queue: &mut mpsc::Receiver<Vec<u8>>,
    pool: &BufferPool,
    watch: Option<&StallWatch>,
) -> StreamEnd {
    let mut writer = FrameWriter::new(stream);
    let mut batch = Vec::with_capacity(UPLINK_BATCH);
    while queue.recv_many(&mut batch, UPLINK_BATCH).await > 0 {
        for datagram in batch.drain(..) {
            if let Some(watch) = watch
                && is_handshake_initiation(&datagram)
            {
                watch.initiation_sent(Instant::now());
            }
            let written = writer.write(&datagram).await;
            pool.give(datagram);
            if let Err(error) = written {
                return StreamEnd::Tcp(error);
            }
        }
        if queue.is_empty()
            && let Err(error) = writer.flush().await
        {
            return StreamEnd::Tcp(error);
        }
    }
    StreamEnd::QueueClosed
}

/// Delivers the datagrams that come down the stream until it ends.
pub(crate) async fn downlink<R: AsyncRead + Unpin>(
    stream: R,
    delivery: Delivery,
    watch: Option<Arc<StallWatch>>,
) -> StreamEnd {
    let mut reader = FrameReader::new(stream);
    loop {
        let datagram = match reader.read().await {
            Ok(Some(datagram)) => datagram,
            Ok(None) => return StreamEnd::Closed,
            Err(error) => return StreamEnd::Tcp(error),
        };
        if let Some(watch) = &watch {
            watch.received();
        }
        if let Err(error) = delivery.send(datagram).await {
            return StreamEnd::Udp(error);
        }
    }
}

/// Where the downlink hands its datagrams.
#[derive(Debug)]
pub(crate) enum Delivery {
    /// The server's socket, connected to WireGuard. A failed send ends the stream, as in the
    /// Go tool.
    Connected(Arc<UdpSocket>),
    /// The client's socket, answering WireGuard's latest source address. Sends are best effort,
    /// like a lossy link, and nothing goes out before WireGuard has sent once.
    LatestSource {
        socket: Arc<UdpSocket>,
        source: Arc<LatestSource>,
    },
}

impl Delivery {
    async fn send(&self, datagram: &[u8]) -> io::Result<()> {
        match self {
            Self::Connected(socket) => socket.send(datagram).await.map(drop),
            Self::LatestSource { socket, source } => {
                if let Some(to) = source.get()
                    && let Err(error) = socket.send_to(datagram, to).await
                {
                    trace!(%error, %to, "dropped a datagram for WireGuard");
                }
                Ok(())
            }
        }
    }
}

/// The address WireGuard last sent from, which the client answers.
#[derive(Debug, Default)]
pub(crate) struct LatestSource(Mutex<Option<SocketAddr>>);

impl LatestSource {
    pub(crate) fn set(&self, addr: SocketAddr) {
        *lock(&self.0) = Some(addr);
    }

    pub(crate) fn get(&self) -> Option<SocketAddr> {
        *lock(&self.0)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every guarded value here changes in one step (a pushed or popped buffer, a replaced
    // address), so a panic while holding the lock cannot leave it half-written.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use tokio::{io::duplex, time::timeout};

    use super::*;
    use crate::socket::bind_udp;

    const WAIT: Duration = Duration::from_secs(5);

    fn initiation() -> Vec<u8> {
        let mut datagram = vec![0; 148];
        datagram[0] = 1;
        datagram
    }

    #[test]
    fn test_buffer_pool_reuses_a_returned_buffer_emptied() {
        let pool = BufferPool::default();
        let mut buffer = pool.take();
        buffer.extend_from_slice(b"used");
        let address = buffer.as_ptr();
        pool.give(buffer);
        let reused = pool.take();
        assert_eq!(reused.as_ptr(), address);
        assert!(reused.is_empty());
        assert!(reused.capacity() >= MAX_DATAGRAM);
    }

    #[tokio::test]
    async fn test_enqueue_full_queue_drops_the_datagram_into_the_pool() {
        let pool = BufferPool::default();
        let (queue, mut queued) = mpsc::channel(1);
        enqueue(&queue, &pool, b"first".to_vec());
        enqueue(&queue, &pool, b"second".to_vec());
        assert_eq!(queued.try_recv().expect("first datagram"), b"first");
        assert!(queued.try_recv().is_err());
        assert_eq!(lock(&pool.0).len(), 1);
    }

    #[tokio::test]
    async fn test_uplink_lone_datagram_is_flushed_without_waiting_for_more() {
        let pool = Arc::new(BufferPool::default());
        let (near, far) = duplex(1 << 20);
        let (queue, mut queued) = mpsc::channel(QUEUE_LEN);
        let uplink_pool = Arc::clone(&pool);
        let uplink =
            tokio::spawn(async move { uplink(near, &mut queued, &uplink_pool, None).await });
        enqueue(&queue, &pool, b"lone".to_vec());
        let mut reader = FrameReader::new(far);
        let datagram = timeout(WAIT, reader.read()).await.expect("flushed in time");
        assert_eq!(datagram.expect("read a frame"), Some(&b"lone"[..]));
        uplink.abort();
    }

    #[tokio::test]
    async fn test_uplink_closed_queue_writes_everything_then_ends() {
        let pool = BufferPool::default();
        let (queue, mut queued) = mpsc::channel(QUEUE_LEN);
        for datagram in [&b"a"[..], b"bb", b"ccc"] {
            enqueue(&queue, &pool, datagram.to_vec());
        }
        drop(queue);
        let mut wire = Vec::new();
        let end = uplink(&mut wire, &mut queued, &pool, None).await;
        assert!(matches!(end, StreamEnd::QueueClosed), "{end}");
        assert_eq!(wire, [0, 1, b'a', 0, 2, b'b', b'b', 0, 3, b'c', b'c', b'c']);
        assert_eq!(lock(&pool.0).len(), 3, "written buffers return to the pool");
    }

    #[tokio::test]
    async fn test_uplink_handshake_initiation_starts_the_stall_watch() {
        let pool = BufferPool::default();
        let watch = StallWatch::new(Instant::now());
        let (queue, mut queued) = mpsc::channel(QUEUE_LEN);
        enqueue(&queue, &pool, initiation());
        drop(queue);
        uplink(&mut Vec::new(), &mut queued, &pool, Some(&watch)).await;
        assert!(watch.unanswered_for(Instant::now()).is_some());
    }

    #[tokio::test]
    async fn test_downlink_end_of_stream_closes_and_clears_the_stall_watch() {
        let watch = Arc::new(StallWatch::new(Instant::now()));
        watch.initiation_sent(Instant::now());
        let socket = Arc::new(bind_udp((Ipv4Addr::LOCALHOST, 0).into()).expect("bind UDP"));
        let delivery = Delivery::LatestSource {
            socket,
            source: Arc::new(LatestSource::default()),
        };
        let wire = [0, 2, b'h', b'i'];
        let end = downlink(&wire[..], delivery, Some(Arc::clone(&watch))).await;
        assert!(matches!(end, StreamEnd::Closed), "{end}");
        assert_eq!(watch.unanswered_for(Instant::now()), None);
    }
}

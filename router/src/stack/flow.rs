use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
};

use crate::platform::Wake;

/// The largest piece of a stream moved through a channel at once.
static CHUNK: AtomicUsize = AtomicUsize::new(128 * 1024);

/// Pieces in flight per direction; with [`CHUNK`] this bounds a flow's buffering at 1 MiB.
static CHANNEL_DEPTH: AtomicUsize = AtomicUsize::new(8);

pub fn chunk() -> usize {
    CHUNK.load(Ordering::Relaxed)
}

/// The iOS trial (v0.3 M7.2) only: sets both for every later connection of this process.
pub fn set_flow_buffers(chunk: usize, depth: usize) {
    CHUNK.store(chunk.max(1024), Ordering::Relaxed);
    CHANNEL_DEPTH.store(depth.max(1), Ordering::Relaxed);
}

/// The stack thread's end of one flow's channels.
#[derive(Debug)]
pub struct Bridge {
    /// Bytes the TUN's client sent, on their way to the target; `None` once its FIN went on.
    pub up: Option<mpsc::Sender<Vec<u8>>>,
    /// Set by the stack thread when `up` is full, so the task wakes it once there is room.
    pub up_blocked: Arc<AtomicBool>,
    /// Bytes the target sent, on their way to the TUN's client.
    pub down: mpsc::Receiver<Vec<u8>>,
    /// A piece from `down` that the socket has only partly taken, and how far it got.
    pub pending: Option<(Vec<u8>, usize)>,
    /// The target's side has ended and the socket's FIN is queued.
    pub down_closed: bool,
    /// Set by the task to have the client reset instead of closed.
    pub reset: Arc<AtomicBool>,
}

/// The task's end of one flow's channels. Dropping it ends the flow on the stack's side.
pub struct Ends {
    up: mpsc::Receiver<Vec<u8>>,
    down: Option<mpsc::Sender<Vec<u8>>>,
    up_blocked: Arc<AtomicBool>,
    reset: Arc<AtomicBool>,
    waker: Arc<dyn Wake>,
}

impl std::fmt::Debug for Ends {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ends").finish_non_exhaustive()
    }
}

pub fn pair(waker: &Arc<dyn Wake>) -> (Bridge, Ends) {
    let depth = CHANNEL_DEPTH.load(Ordering::Relaxed);
    let (up_tx, up_rx) = mpsc::channel(depth);
    let (down_tx, down_rx) = mpsc::channel(depth);
    let up_blocked = Arc::new(AtomicBool::new(false));
    let reset = Arc::new(AtomicBool::new(false));
    let bridge = Bridge {
        up: Some(up_tx),
        up_blocked: Arc::clone(&up_blocked),
        down: down_rx,
        pending: None,
        down_closed: false,
        reset: Arc::clone(&reset),
    };
    let ends = Ends {
        up: up_rx,
        down: Some(down_tx),
        up_blocked,
        reset,
        waker: Arc::clone(waker),
    };
    (bridge, ends)
}

/// Resets one flow's client, also while a task carries the flow.
#[derive(Clone)]
pub struct Resetter {
    reset: Arc<AtomicBool>,
    waker: Arc<dyn Wake>,
}

impl Resetter {
    pub fn reset(&self) {
        self.reset.store(true, Ordering::SeqCst);
        self.waker.wake();
    }
}

impl Ends {
    pub fn resetter(&self) -> Resetter {
        Resetter {
            reset: Arc::clone(&self.reset),
            waker: Arc::clone(&self.waker),
        }
    }

    /// Sends the client `chunk`; `false` when the flow has ended.
    pub async fn send(&self, chunk: Vec<u8>) -> bool {
        let Some(down) = &self.down else {
            return false;
        };
        let sent = down.send(chunk).await.is_ok();
        self.waker.wake();
        sent
    }

    /// The client's next piece of upload; `None` once it sent its FIN.
    pub async fn recv(&mut self) -> Option<Vec<u8>> {
        let chunk = self.up.recv().await;
        // The stack sets the flag before rechecking for room, so a wake is never lost.
        if self.up_blocked.swap(false, Ordering::SeqCst) {
            self.waker.wake();
        }
        chunk
    }

    /// Resets the client's connection.
    pub fn refuse(self) {
        self.reset.store(true, Ordering::SeqCst);
    }

    /// Carries the flow over `stream` until both sides end, sending `first` ahead of the rest
    /// of the client's upload. A stream that fails resets the client, so a cut-off transfer does
    /// not look whole.
    ///
    /// # Errors
    ///
    /// The first read or write error on `stream`.
    pub async fn carry<S>(mut self, stream: S, first: Vec<u8>) -> io::Result<()>
    where
        S: AsyncRead + AsyncWrite,
    {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let Some(down) = self.down.take() else {
            return Ok(());
        };
        let waker = Arc::clone(&self.waker);
        let up_resetter = self.resetter();
        let down_resetter = self.resetter();
        let upload = async {
            let sent = async {
                writer.write_all(&first).await?;
                while let Some(chunk) = self.recv().await {
                    writer.write_all(&chunk).await?;
                    // Transports buffer, so an idle client's last bytes must be pushed out.
                    if self.up.is_empty() {
                        writer.flush().await?;
                    }
                }
                writer.shutdown().await
            };
            sent.await.inspect_err(|_| up_resetter.reset())
        };
        // The download owns its channel so the target's end reaches the client at once, even
        // while the client keeps its own side open and the upload waits on it.
        let download = async move {
            loop {
                let mut chunk = Vec::with_capacity(chunk());
                // The reset is set while the channel is open, or the stack could send a FIN first.
                let read = reader.read_buf(&mut chunk).await;
                if read.inspect_err(|_| down_resetter.reset())? == 0
                    || down.send(chunk).await.is_err()
                {
                    break;
                }
                waker.wake();
            }
            drop(down);
            waker.wake();
            Ok(())
        };
        tokio::try_join!(upload, download).map(|_| ())
    }
}

impl Drop for Ends {
    fn drop(&mut self) {
        // Closing both channels before the wake means the stack sees the flow's end when it
        // looks.
        self.up.close();
        self.down.take();
        self.waker.wake();
    }
}

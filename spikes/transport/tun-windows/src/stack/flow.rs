use std::{
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpSocket,
    sync::mpsc,
};

use super::Wake;

/// The largest piece of a stream moved through a channel at once.
pub const CHUNK: usize = 128 * 1024;

/// Pieces in flight per direction; with [`CHUNK`] this bounds a flow's buffering at 1 MiB.
pub const CHANNEL_DEPTH: usize = 8;

/// Send buffer of each socket to a target on Windows, which leaves a non-blocking socket at
/// 64 KiB and readies it again only every few milliseconds; that held uploads into shoes to
/// about 400 Mbps (M0.10). Linux and macOS tune the buffer themselves, and a fixed size would
/// turn that off.
const SEND_BUFFER: u32 = 4 * 1024 * 1024;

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
}

/// Opens a bridge and spawns the task that connects it to `target`.
pub fn open(target: SocketAddr, runtime: &tokio::runtime::Handle, waker: &Arc<dyn Wake>) -> Bridge {
    let (up_tx, up_rx) = mpsc::channel(CHANNEL_DEPTH);
    let (down_tx, down_rx) = mpsc::channel(CHANNEL_DEPTH);
    let up_blocked = Arc::new(AtomicBool::new(false));
    runtime.spawn(forward(
        target,
        up_rx,
        down_tx,
        Arc::clone(&up_blocked),
        Arc::clone(waker),
    ));
    Bridge {
        up: Some(up_tx),
        up_blocked,
        down: down_rx,
        pending: None,
        down_closed: false,
    }
}

async fn forward(
    target: SocketAddr,
    mut up: mpsc::Receiver<Vec<u8>>,
    down: mpsc::Sender<Vec<u8>>,
    up_blocked: Arc<AtomicBool>,
    waker: Arc<dyn Wake>,
) {
    let result = copy_both_ways(target, &mut up, down, &up_blocked, &waker).await;
    if let Err(error) = result {
        eprintln!("flow to {target}: {error}");
    }
    // Closing the upload channel tells the stack thread the flow is over on this side.
    drop(up);
    waker.wake();
}

async fn copy_both_ways(
    target: SocketAddr,
    up: &mut mpsc::Receiver<Vec<u8>>,
    down: mpsc::Sender<Vec<u8>>,
    up_blocked: &AtomicBool,
    waker: &Arc<dyn Wake>,
) -> io::Result<()> {
    let stream = target_socket(target)?.connect(target).await?;
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let upload = async {
        while let Some(chunk) = up.recv().await {
            // The stack sets the flag before rechecking for room, so a wake is never lost.
            if up_blocked.swap(false, Ordering::SeqCst) {
                waker.wake();
            }
            writer.write_all(&chunk).await?;
        }
        writer.shutdown().await
    };
    // The download owns its channel so the target's end reaches the client at once, even
    // while the client keeps its own side open and the upload waits on it.
    let download = async move {
        loop {
            let mut chunk = Vec::with_capacity(CHUNK);
            if reader.read_buf(&mut chunk).await? == 0 || down.send(chunk).await.is_err() {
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

fn target_socket(target: SocketAddr) -> io::Result<TcpSocket> {
    let socket = match target {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    if cfg!(windows) {
        socket.set_send_buffer_size(SEND_BUFFER)?;
    }
    Ok(socket)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_target_socket_has_large_send_buffer() {
        let socket = target_socket("127.0.0.1:7001".parse().unwrap()).unwrap();

        assert!(socket.send_buffer_size().unwrap() >= SEND_BUFFER);
    }
}

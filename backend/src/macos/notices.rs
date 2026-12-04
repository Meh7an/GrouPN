//! The routing socket's messages (`PF_ROUTE`), read on a thread of its own: every route, address
//! or interface change wakes the platform, which then reads the network again.

use std::{io, thread};

use tokio::sync::mpsc;

/// Messages are only counted, so a small buffer is enough.
const BUFFER: usize = 2048;

/// Starts the reader. The receiver gets one wake per message; the thread ends at the first
/// message after the receiver is dropped.
///
/// # Errors
/// Returns why the routing socket could not be opened.
pub fn listen() -> io::Result<mpsc::Receiver<()>> {
    // SAFETY: socket has no memory effects; the result is checked.
    let fd = unsafe { libc::socket(libc::PF_ROUTE, libc::SOCK_RAW, libc::AF_UNSPEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let (wakes, received) = mpsc::channel(1);
    thread::Builder::new()
        .name("groupn-route-notices".to_owned())
        .spawn(move || read_messages(fd, &wakes))
        .inspect_err(|_| {
            // SAFETY: `fd` is ours and not shared yet.
            unsafe { libc::close(fd) };
        })?;
    Ok(received)
}

fn read_messages(fd: i32, wakes: &mpsc::Sender<()>) {
    let mut buffer = [0_u8; BUFFER];
    loop {
        // SAFETY: `buffer` is writable for its length.
        let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        if read < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            tracing::warn!(%error, "reading the routing socket failed; polling only");
            break;
        }
        match wakes.try_send(()) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(())) => {}
            Err(mpsc::error::TrySendError::Closed(())) => break,
        }
    }
    // SAFETY: the thread owns `fd`.
    unsafe { libc::close(fd) };
}

//! gRPC over a Windows named pipe.
//!
//! The accept loop always keeps one instance listening: it creates the next instance as soon
//! as a client takes the current one, so a new client never finds the name missing.

use std::{io, os::windows::io::AsRawHandle, thread, time::Duration};

use hyper_util::rt::TokioIo;
use tokio::{
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    sync::mpsc,
    task,
};
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Channel, Endpoint, Uri};
use tower::service_fn;
use tracing::{info, warn};
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

use crate::{
    peer::PeerConn,
    win_security::{self, SecurityDescriptor},
};

const BUSY_RETRIES: u32 = 20;
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(50);
const INCOMING_BUFFER: usize = 16;

/// A connected server pipe instance with its caller's identity.
pub type PipeConn = PeerConn<NamedPipeServer>;

/// The connections the server takes, as the accept loop hands them over.
pub type Incoming = ReceiverStream<io::Result<PipeConn>>;

/// Starts accepting clients on the pipe `name` (a full `\\.\pipe\` path), with the DACL of
/// [`win_security::pipe_sddl`] for this process's own account.
///
/// # Errors
/// Fails when the first instance cannot be created, including when another process already
/// holds the name: `first_pipe_instance` refuses to join a pipe that someone else created, so
/// a squatter makes the agent fail loudly instead of sharing its clients.
pub fn incoming(name: &str) -> io::Result<Incoming> {
    let sddl = win_security::pipe_sddl(&win_security::current_user_sid()?);
    incoming_with(name, &sddl)
}

/// As [`incoming`], with the pipe's security given as SDDL.
///
/// # Errors
/// As [`incoming`], and when the SDDL is malformed.
pub fn incoming_with(name: &str, sddl: &str) -> io::Result<Incoming> {
    let descriptor = SecurityDescriptor::from_sddl(sddl)?;
    let mut options = ServerOptions::new();
    let first = create(options.first_pipe_instance(true), name, &descriptor)?;
    options.first_pipe_instance(false);
    let (sender, receiver) = mpsc::channel(INCOMING_BUFFER);
    tokio::spawn(accept_loop(
        name.to_owned(),
        options,
        descriptor,
        first,
        sender,
    ));
    Ok(ReceiverStream::new(receiver))
}

/// Opens the pipe as a client, retrying while every instance is busy.
///
/// tokio asks for `GENERIC_READ | GENERIC_WRITE` and identification-level impersonation only,
/// so the server may read the caller's token but not act as the caller. A client open is not
/// checked for `FILE_CREATE_PIPE_INSTANCE`, so INTERACTIVE's [`win_security::CLIENT_RIGHTS`]
/// suffice. Blocks while retrying; call it from a tokio blocking thread.
///
/// # Errors
/// Fails when the pipe does not exist, the DACL refuses the caller, or every instance stays
/// busy for about a second.
pub fn open(name: &str) -> io::Result<NamedPipeClient> {
    for _ in 0..BUSY_RETRIES {
        match ClientOptions::new().open(name) {
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                thread::sleep(BUSY_RETRY_DELAY);
            }
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "every pipe instance stayed busy",
    ))
}

/// Connects a tonic channel over the pipe, opening it with [`open`].
///
/// # Errors
/// Fails when the pipe cannot be opened or the HTTP/2 handshake fails.
pub async fn channel(name: &str) -> Result<Channel, tonic::transport::Error> {
    let name = name.to_owned();
    channel_with(move || open(&name)).await
}

/// Connects a tonic channel whose connections come from `opener`, run on a tokio blocking
/// thread. Tests use it to open the pipe while impersonating a restricted token.
///
/// # Errors
/// Fails when `opener` fails or the HTTP/2 handshake fails.
pub async fn channel_with<F>(opener: F) -> Result<Channel, tonic::transport::Error>
where
    F: Fn() -> io::Result<NamedPipeClient> + Clone + Send + 'static,
{
    Endpoint::from_static("http://localhost")
        .connect_with_connector(service_fn(move |_: Uri| {
            let opener = opener.clone();
            async move {
                let client = task::spawn_blocking(opener)
                    .await
                    .map_err(io::Error::other)??;
                Ok::<_, io::Error>(TokioIo::new(client))
            }
        }))
        .await
}

async fn accept_loop(
    name: String,
    options: ServerOptions,
    descriptor: SecurityDescriptor,
    mut listening: NamedPipeServer,
    sender: mpsc::Sender<io::Result<PipeConn>>,
) {
    loop {
        let connected = listening.connect().await;
        let next = match create(&options, &name, &descriptor) {
            Ok(next) => next,
            Err(error) => {
                // Ending the loop ends the stream, which stops the server; the error is sent
                // first so it is traced. A send fails only once the server is gone.
                let _ = sender.send(Err(error)).await;
                return;
            }
        };
        let pipe = std::mem::replace(&mut listening, next);
        if let Err(error) = connected {
            warn!("a client left {name} while connecting: {error}");
            continue;
        }
        match win_security::identify_client(pipe.as_raw_handle()) {
            Ok(peer) => {
                info!("caller connected: {peer}");
                if sender.send(Ok(PeerConn::new(pipe, peer))).await.is_err() {
                    return;
                }
            }
            Err(error) => warn!("refused a client of {name} that gave no identity: {error}"),
        }
    }
}

fn create(
    options: &ServerOptions,
    name: &str,
    descriptor: &SecurityDescriptor,
) -> io::Result<NamedPipeServer> {
    let mut attributes = descriptor.attributes();
    // SAFETY: `attributes` points at a live security descriptor for the whole call, and
    // CreateNamedPipeW copies what it keeps.
    unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) }
}

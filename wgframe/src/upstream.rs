//! Where a client's stream goes: a TCP address for the command line, or a stream the embedding
//! program opens itself (the agent's in-process transport).

use std::{fmt, io, net::SocketAddr};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
};

use crate::socket::tune_tcp;

/// Opens the client's stream to the far side, one at a time.
///
/// The halves are returned apart, so a TCP stream splits without a lock between its directions.
pub trait Upstream: fmt::Display + Send + Sync + 'static {
    type Reader: AsyncRead + Send + Unpin + 'static;
    type Writer: AsyncWrite + Send + Unpin + 'static;

    /// Opens a new stream. The client bounds the wait with its own connect timeout.
    ///
    /// # Errors
    /// Returns the error that kept the stream from opening.
    fn open(&self) -> impl Future<Output = io::Result<(Self::Reader, Self::Writer)>> + Send;
}

impl Upstream for SocketAddr {
    type Reader = OwnedReadHalf;
    type Writer = OwnedWriteHalf;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        let stream = TcpStream::connect(*self).await?;
        tune_tcp(&stream);
        Ok(stream.into_split())
    }
}

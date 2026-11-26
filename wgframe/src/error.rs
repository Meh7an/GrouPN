use std::{io, net::SocketAddr};

/// Why a [`Client`](crate::Client) or [`Server`](crate::Server) could not start, or had to
/// stop.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The client could not bind WireGuard's UDP endpoint.
    #[error("binding UDP {addr}")]
    BindUdp {
        addr: SocketAddr,
        #[source]
        source: io::Error,
    },
    /// The server could not listen for TCP streams.
    #[error("listening on TCP {addr}")]
    ListenTcp {
        addr: SocketAddr,
        #[source]
        source: io::Error,
    },
    /// The client's UDP socket failed while receiving from WireGuard.
    #[error("receiving from WireGuard's UDP socket")]
    UdpReceive(#[source] io::Error),
}

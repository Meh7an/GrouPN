//! The VPN side of the router: the agent implements it over the in-process transport.

use std::{io, net::SocketAddrV4};

use tokio::io::{AsyncRead, AsyncWrite};

use crate::net::Target;

/// The exit the router sends VPN flows through.
pub trait Exit: Clone + Send + Sync + 'static {
    /// A TCP stream through the exit.
    type Stream: AsyncRead + AsyncWrite + Send + 'static;
    /// TLS to a target, inside a stream through the exit.
    type Tls: AsyncRead + AsyncWrite + Send + Unpin + 'static;
    /// The sending half of a UDP association.
    type Sender: DatagramSender;
    /// The receiving half of a UDP association.
    type Receiver: DatagramReceiver;

    /// The longest datagram the exit carries.
    const MAX_DATAGRAM: usize;

    /// Opens a TCP stream to `target`.
    ///
    /// # Errors
    /// Any error means the exit is down for this flow.
    fn connect_tcp(&self, target: &Target)
    -> impl Future<Output = io::Result<Self::Stream>> + Send;

    /// Opens TLS to `target`, checking its certificate for `name`.
    ///
    /// # Errors
    /// Returns why the dial or the handshake failed.
    fn connect_tls(
        &self,
        target: SocketAddrV4,
        name: &str,
    ) -> impl Future<Output = io::Result<Self::Tls>> + Send;

    /// Opens a UDP association to `target`.
    ///
    /// # Errors
    /// Any error means the exit is down for this flow.
    fn connect_udp(
        &self,
        target: &Target,
    ) -> impl Future<Output = io::Result<(Self::Sender, Self::Receiver)>> + Send;
}

/// Sends an association's datagrams.
pub trait DatagramSender: Send + 'static {
    /// Sends one datagram of at most [`Exit::MAX_DATAGRAM`] bytes. Not cancel safe.
    ///
    /// # Errors
    /// Any error ends the association.
    fn send(&mut self, payload: &[u8]) -> impl Future<Output = io::Result<()>> + Send;
}

/// Receives an association's datagrams.
pub trait DatagramReceiver: Send + 'static {
    /// Receives one datagram into `out`; `None` when the association ended. Not cancel safe.
    ///
    /// # Errors
    /// Any error ends the association.
    fn recv(&mut self, out: &mut [u8]) -> impl Future<Output = io::Result<Option<usize>>> + Send;
}

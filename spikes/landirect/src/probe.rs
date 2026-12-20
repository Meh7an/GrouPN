//! Probes over the direct link: one small datagram per peer per interval, from a socket kept on
//! the direct link whatever the routes say, to the peer's overlay address. Each probe is a
//! WireGuard data packet, so the peer's received bytes on the direct link grow with it, on both
//! sides, while the routes still send real traffic through the hub. A sink on the probe port
//! swallows the peer's probes so nothing answers them with ICMP.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
};

use anyhow::Context;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::{net::UdpSocket, task::JoinHandle};
use tracing::debug;

use crate::wireguard::{self, Link};

/// The UDP port probes go to.
pub const PROBE_PORT: u16 = 51831;

const PAYLOAD: &[u8] = b"landirect probe";

/// One bound socket per peer, and the sink.
#[derive(Debug)]
pub struct Probes {
    sockets: Vec<(UdpSocket, SocketAddrV4)>,
    sink: JoinHandle<()>,
}

impl Probes {
    /// Opens a socket on the direct link for each peer address, and the sink.
    ///
    /// # Errors
    /// Returns the socket the OS would not bind.
    pub fn open(link: &Link, peers: &[Ipv4Addr]) -> anyhow::Result<Self> {
        let sockets = peers
            .iter()
            .map(|peer| {
                let socket = bound(link).with_context(|| format!("a probe socket for {peer}"))?;
                Ok((socket, SocketAddrV4::new(*peer, PROBE_PORT)))
            })
            .collect::<anyhow::Result<_>>()?;
        let sink = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PROBE_PORT))
            .with_context(|| format!("binding the probe sink on {PROBE_PORT}"))?;
        sink.set_nonblocking(true)?;
        let sink = UdpSocket::from_std(sink)?;
        let sink = tokio::spawn(async move {
            let mut buffer = [0u8; 64];
            while sink.recv_from(&mut buffer).await.is_ok() {}
        });
        Ok(Self { sockets, sink })
    }

    /// Sends one probe to every peer; a failed send is only logged, since a peer that cannot be
    /// reached is what the counters then show.
    pub async fn send(&self) {
        for (socket, peer) in &self.sockets {
            if let Err(error) = socket.send_to(PAYLOAD, *peer).await {
                debug!(%peer, %error, "probe not sent");
            }
        }
    }

    /// Stops the sink.
    pub fn close(self) {
        self.sink.abort();
    }
}

fn bound(link: &Link) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    wireguard::bind_probe(link, &socket)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

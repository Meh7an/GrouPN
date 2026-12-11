//! The transport as the router's exit and as wgframe's upstream, as the agent wires them
//! (`agent/src/routing.rs`, `agent/src/exit.rs`), copied since the agent's are private.

use std::{
    fmt, io,
    net::{SocketAddr, SocketAddrV4},
};

use tokio::io::{ReadHalf, WriteHalf};
use transport::{
    Client, MAX_DATAGRAM, SecureStream, Stream, Target, TargetHost, UdpReceiver, UdpSender,
};

/// The router's way through the exit that is connected.
#[derive(Debug, Clone)]
pub struct VpnExit(pub Client);

pub struct VpnSender(UdpSender<WriteHalf<Stream>>);

pub struct VpnReceiver(UdpReceiver<ReadHalf<Stream>>);

impl router::Exit for VpnExit {
    type Stream = Stream;
    type Tls = SecureStream;
    type Sender = VpnSender;
    type Receiver = VpnReceiver;

    const MAX_DATAGRAM: usize = MAX_DATAGRAM;

    async fn connect_tcp(&self, target: &router::Target) -> io::Result<Stream> {
        Ok(self.0.connect_tcp(&transport_target(target)).await?)
    }

    async fn connect_tls(&self, target: SocketAddrV4, name: &str) -> io::Result<SecureStream> {
        let target = Target::from(SocketAddr::V4(target));
        Ok(self.0.connect_tls(&target, name).await?)
    }

    async fn connect_udp(&self, target: &router::Target) -> io::Result<(VpnSender, VpnReceiver)> {
        let (sender, receiver) = self.0.connect_udp(transport_target(target)).await?;
        Ok((VpnSender(sender), VpnReceiver(receiver)))
    }
}

impl router::DatagramSender for VpnSender {
    async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        self.0.send(payload).await
    }
}

impl router::DatagramReceiver for VpnReceiver {
    async fn recv(&mut self, out: &mut [u8]) -> io::Result<Option<usize>> {
        self.0.recv(out).await
    }
}

fn transport_target(target: &router::Target) -> Target {
    match target {
        router::Target::Address(address) => Target::from(SocketAddr::V4(*address)),
        router::Target::Name(name, port) => Target {
            host: TargetHost::Domain(name.clone()),
            port: *port,
        },
    }
}

/// Opens wgframe's stream through the exit that is connected.
#[derive(Debug, Clone)]
pub struct FrameUpstream(pub Client);

impl fmt::Display for FrameUpstream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the exit's stream to the server's wgframe")
    }
}

impl wgframe::Upstream for FrameUpstream {
    type Reader = ReadHalf<Stream>;
    type Writer = WriteHalf<Stream>;

    async fn open(&self) -> io::Result<(Self::Reader, Self::Writer)> {
        Ok(tokio::io::split(self.0.open_frame().await?))
    }
}

//! The backend's platform with two changes: the TUN gets the spike's own addresses (royalmac's
//! live agent holds the router's), and nothing a crash left is swept (that state is the live
//! agent's). Its device reports the first packet of every flow the router reads.

use std::{
    io,
    net::SocketAddr,
    sync::{Arc, mpsc::SyncSender},
    time::{Duration, Instant},
};

use router::{Device, NetworkConfig, PacketIo, PhysicalPath, Platform, TunConfig, Wake};
use socket2::{Domain, Socket};
use tokio::sync::watch;

use crate::flow::{FlowKey, NewFlows};

/// A flow the router has just read the first packet of.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub key: FlowKey,
    pub at: Instant,
}

#[derive(Debug)]
pub struct Tapped<P> {
    inner: P,
    tun: TunConfig,
    seen: SyncSender<Seen>,
}

impl<P> Tapped<P> {
    pub fn new(inner: P, tun: TunConfig, seen: SyncSender<Seen>) -> Self {
        Self { inner, tun, seen }
    }
}

impl<P: Platform> Platform for Tapped<P> {
    type Device = TappedDevice<P::Device>;

    async fn open(&self, _router_tun: &TunConfig) -> io::Result<Self::Device> {
        let inner = self.inner.open(&self.tun).await?;
        Ok(TappedDevice {
            inner,
            flows: NewFlows::default(),
            seen: self.seen.clone(),
            dropped: 0,
        })
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        self.inner.configure(wanted).await
    }

    async fn clear(&self) -> io::Result<()> {
        self.inner.clear().await
    }

    async fn sweep(&self) -> io::Result<()> {
        Ok(())
    }

    fn bind(&self, socket: &Socket, domain: Domain) -> io::Result<()> {
        self.inner.bind(socket, domain)
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.inner.resolvers()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.inner.physical()
    }
}

pub struct TappedDevice<D> {
    inner: D,
    flows: NewFlows,
    seen: SyncSender<Seen>,
    /// Flows the lookup thread had no room for; never blocks the stack thread.
    dropped: u64,
}

impl<D: PacketIo> PacketIo for TappedDevice<D> {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        let read = self.inner.try_recv(buf)?;
        if let Some(len) = read {
            let now = Instant::now();
            if let Some(key) = self.flows.first_packet(&buf[..len], now)
                && self.seen.try_send(Seen { key, at: now }).is_err()
            {
                self.dropped += 1;
                if self.dropped.is_power_of_two() {
                    tracing::warn!(dropped = self.dropped, "the lookup queue is full");
                }
            }
        }
        Ok(read)
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.inner.send(packet)
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.inner.wait(timeout)
    }
}

impl<D: Device> Device for TappedDevice<D> {
    fn waker(&self) -> Arc<dyn Wake> {
        self.inner.waker()
    }
}

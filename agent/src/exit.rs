//! The real transport behind the agent's [`Transport`] trait (M2.7): `transport::Client`, wgframe's
//! stream through it, and its events as signals.

#[cfg(target_os = "linux")]
use std::num::NonZeroU32;
use std::{fmt, io, sync::Arc, time::Duration};

use overlay_core::TransportConfig;
#[cfg(any(target_os = "linux", windows))]
use router::socket2::SockRef;
use shared::{Exit, ExitFailure};
use tokio::{
    io::{ReadHalf, WriteHalf},
    sync::mpsc,
    time::timeout,
};
use tracing::warn;
use transport::{Bind, Client, Event, Stream};

use crate::parts::{Signal, Transport};

/// Opens wgframe's stream through the exit that is connected.
#[derive(Debug, Clone)]
pub struct FrameUpstream(Client);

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

impl Transport for Client {
    type Upstream = FrameUpstream;

    async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        Client::connect(self, config, exit).await.map_err(|error| {
            warn!(?exit, ?error, "the exit failed");
            error.failure()
        })
    }

    async fn disconnect(&self) {
        Client::disconnect(self);
    }

    fn upstream(&self) -> Self::Upstream {
        FrameUpstream(self.clone())
    }

    fn bind_adapter(&self, index: Option<u32>) {
        self.set_bind(index.map(adapter_bind));
    }

    async fn probe_adapter(
        &self,
        config: &TransportConfig,
        exit: Exit,
        index: u32,
        limit: Duration,
    ) -> bool {
        let probe = self.fresh();
        probe.set_bind(Some(adapter_bind(index)));
        let answered = timeout(limit, probe.connect(config, exit)).await;
        probe.disconnect();
        matches!(answered, Ok(Ok(())))
    }
}

/// Keeps a dial's socket on the adapter with interface `index`: `SO_BINDTOIFINDEX`, which makes
/// the kernel route the socket's traffic out of that interface alone.
#[cfg(target_os = "linux")]
fn adapter_bind(index: u32) -> Bind {
    Arc::new(move |socket, address| {
        let index = NonZeroU32::new(index).ok_or(io::ErrorKind::InvalidInput)?;
        let socket = SockRef::from(socket);
        if address.is_ipv4() {
            socket.bind_device_by_index_v4(Some(index))
        } else {
            socket.bind_device_by_index_v6(Some(index))
        }
    })
}

/// Keeps a dial's socket on the adapter with interface `index`: `IP_UNICAST_IF` or
/// `IPV6_UNICAST_IF`, which make Windows send the socket's traffic out of that interface.
#[cfg(windows)]
fn adapter_bind(index: u32) -> Bind {
    Arc::new(move |socket, address| {
        backend::windows::bind_interface(&SockRef::from(socket), address.is_ipv6(), index)
    })
}

/// macOS reads no adapter yet, so nothing asks for a bind there.
#[cfg(not(any(target_os = "linux", windows)))]
fn adapter_bind(_index: u32) -> Bind {
    Arc::new(|_, _| {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "binding to a network adapter is not supported on this OS yet",
        ))
    })
}

/// Passes the transport's events to the agent until either side ends.
pub async fn relay_events(mut events: mpsc::Receiver<Event>, signals: mpsc::Sender<Signal>) {
    while let Some(event) = events.recv().await {
        let signal = match event {
            Event::ExitFailed(failure) => Signal::ExitFailed(failure),
            Event::ExitClosed => Signal::ExitClosed,
            _ => continue,
        };
        if signals.send(signal).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_relay_turns_transport_events_into_signals() {
        let (event_tx, events) = mpsc::channel(4);
        let (signal_tx, mut signals) = mpsc::channel(4);
        let relay = tokio::spawn(relay_events(events, signal_tx));
        event_tx
            .send(Event::ExitFailed(ExitFailure::Tls))
            .await
            .unwrap();
        event_tx.send(Event::ExitClosed).await.unwrap();
        drop(event_tx);
        relay.await.unwrap();
        assert_eq!(
            signals.recv().await,
            Some(Signal::ExitFailed(ExitFailure::Tls))
        );
        assert_eq!(signals.recv().await, Some(Signal::ExitClosed));
        assert_eq!(signals.recv().await, None);
    }
}

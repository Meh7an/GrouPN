//! The real transport behind the agent's [`Transport`] trait (M2.7): `transport::Client`, wgframe's
//! stream through it, and its events as signals.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::num::NonZeroU32;
use std::{fmt, io, sync::Arc, time::Duration};

use overlay_core::TransportConfig;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use router::socket2::SockRef;
use shared::{Exit, ExitFailure};
use tokio::{
    io::{ReadHalf, WriteHalf},
    sync::mpsc,
    time::timeout,
};
use tracing::warn;
use transport::{Bind, Client, Event, Stream};

use crate::{
    parts::{Signal, Transport},
    routing::VpnExit,
};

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
    type RouterExit = VpnExit;

    fn fresh(&self) -> Self {
        Client::fresh(self)
    }

    fn router_exit(&self) -> VpnExit {
        VpnExit::new(self.clone())
    }

    fn dial_failures(&self) -> u32 {
        Client::dial_failures(self)
    }

    async fn connect(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        Client::connect(self, config, exit).await.map_err(|error| {
            warn!(?exit, ?error, "the exit failed");
            error.failure()
        })
    }

    async fn check_exit(&self, config: &TransportConfig, exit: Exit) -> Result<(), ExitFailure> {
        Client::check(self, config, exit).await.map_err(|error| {
            warn!(?exit, ?error, "the exit's check failed");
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

/// Keeps a dial's socket on the adapter with interface `index`: `SO_BINDTOIFINDEX` on Linux and
/// `IP_BOUND_IF` on macOS, which make the kernel route the socket's traffic out of that
/// interface alone.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn adapter_bind(index: u32) -> Bind {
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
pub(crate) fn adapter_bind(index: u32) -> Bind {
    Arc::new(move |socket, address| {
        backend::windows::bind_interface(&SockRef::from(socket), address.is_ipv6(), index)
    })
}

/// Another OS reads no adapter, so nothing asks for a bind there.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn adapter_bind(_index: u32) -> Bind {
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

    /// The loopback interface's index, which every OS has.
    #[cfg(unix)]
    fn loopback_index() -> u32 {
        let name = if cfg!(target_os = "macos") {
            c"lo0"
        } else {
            c"lo"
        };
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        unsafe { libc::if_nametoindex(name.as_ptr()) }
    }

    /// Windows numbers its loopback interface 1.
    #[cfg(windows)]
    fn loopback_index() -> u32 {
        1
    }

    #[tokio::test]
    async fn test_an_ipv6_dial_is_kept_on_the_adapter_chosen() {
        let socket = tokio::net::TcpSocket::new_v6().unwrap();
        let index = loopback_index();

        let bound = adapter_bind(index)(&socket, "[::1]:443".parse().unwrap());

        // Linux before 5.7 lets only a privileged process bind a socket to a link.
        if cfg!(target_os = "linux")
            && bound.as_ref().is_err_and(|error| {
                error.raw_os_error() == Some(1) || error.raw_os_error() == Some(13)
            })
        {
            return;
        }
        bound.unwrap();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(
            SockRef::from(&socket).device_index_v6().unwrap(),
            NonZeroU32::new(index)
        );
    }
}

//! The real transport behind the agent's [`Transport`] trait (M2.7): `transport::Client`, wgframe's
//! stream through it, and its events as signals.

use std::{fmt, io};

use overlay_core::TransportConfig;
use shared::{Exit, ExitFailure};
use tokio::{
    io::{ReadHalf, WriteHalf},
    sync::mpsc,
};
use tracing::warn;
use transport::{Client, Event, Stream};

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

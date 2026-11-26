use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::{sync::mpsc, time::MissedTickBehavior};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

use crate::{
    peer::PeerInfo,
    proto::{Caller, Tick, WatchRequest, WhoAmIRequest, spike_server::Spike},
};

/// Keeps a client from asking for a busy loop.
const MIN_INTERVAL: Duration = Duration::from_millis(10);
const STREAM_BUFFER: usize = 16;

/// The spike's gRPC service: a tick stream and an identity echo.
#[derive(Debug, Default)]
pub struct SpikeService;

#[tonic::async_trait]
impl Spike for SpikeService {
    type WatchStream = ReceiverStream<Result<Tick, Status>>;

    async fn watch(
        &self,
        request: Request<WatchRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        let interval =
            Duration::from_millis(request.get_ref().interval_ms.into()).max(MIN_INTERVAL);
        let (sender, receiver) = mpsc::channel(STREAM_BUFFER);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut seq = 0;
            loop {
                ticker.tick().await;
                let tick = Tick {
                    seq,
                    unix_ms: unix_ms(),
                };
                // The send fails once the client cancels and tonic drops the stream.
                if sender.send(Ok(tick)).await.is_err() {
                    break;
                }
                seq += 1;
            }
        });
        Ok(Response::new(ReceiverStream::new(receiver)))
    }

    async fn who_am_i(&self, request: Request<WhoAmIRequest>) -> Result<Response<Caller>, Status> {
        let peer = request
            .extensions()
            .get::<PeerInfo>()
            .ok_or_else(|| Status::internal("the connection carries no peer identity"))?;
        Ok(Response::new(Caller {
            user: peer.user.clone(),
            pid: peer.pid,
            admin: peer.admin,
            detail: peer.detail.clone(),
        }))
    }
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

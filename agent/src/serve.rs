use std::{io, time::Duration};

use contract::v1::agent_server::AgentServer;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::watch,
    time::timeout,
};
use tokio_stream::Stream;
use tonic::transport::{Server, server::Connected};
use tracing::{info, warn};

use crate::{
    Agent, AgentHandle,
    diagnostics::DiagnosticsSources,
    direct,
    parts::{Clock, Router, SystemProbe, Transport, TunnelBackend},
    resume::{RunDir, Start},
    rpc::AgentService,
    store::Store,
    update::Updates,
};

/// How long the agent may take to take the tunnel down once the server has stopped.
pub const STOP_WAIT: Duration = Duration::from_secs(30);
/// How long the LAN direct links may take to close before the rest is stopped without them.
const DIRECT_STOP_WAIT: Duration = Duration::from_secs(5);

/// Why serving stopped with an error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError {
    #[error("cannot read the saved state: {0}")]
    State(#[from] io::Error),
    #[error("the IPC server failed: {0}")]
    Server(#[from] tonic::transport::Error),
}

/// Runs `agent`, gives it what `store` saved and what the run before left (`start`), and
/// serves the contract on `incoming` until `shutdown` completes. Then the server stops taking
/// calls, open status streams end, and the agent takes the tunnel down before this returns,
/// unless root asked in `start`'s folder that this stop hand it over to the next run. The saved
/// state keeps whether the user left it connected, so the next start connects again. The
/// diagnostics export reads its logs from `diagnostics`. The updater in `start`, when given,
/// runs while the server does and answers the update calls.
///
/// # Errors
/// [`ServeError::State`] when the state file cannot be read, [`ServeError::Server`] when the
/// transport fails.
pub async fn serve<T, R, W, S, C, I, IO>(
    agent: Agent<T, R, W, S, C>,
    handle: AgentHandle,
    store: Store,
    diagnostics: DiagnosticsSources,
    start: Start,
    incoming: I,
    shutdown: impl Future<Output = ()>,
) -> Result<(), ServeError>
where
    T: Transport,
    R: Router<Exit = T::RouterExit>,
    W: TunnelBackend,
    S: SystemProbe,
    C: Clock,
    I: Stream<Item = io::Result<IO>>,
    IO: AsyncRead + AsyncWrite + Connected + Send + Unpin + 'static,
    IO::ConnectInfo: Clone + Send + Sync + 'static,
{
    let direct_tunnel = direct::ENABLED.then(|| agent.direct_tunnel());
    let running = tokio::spawn(agent.run());
    let (stop, stopping) = watch::channel(false);
    let run_dir = start.run_dir.clone();
    let apps = start.apps.clone();
    let handing = handle.clone();
    let updates = start.updates.clone();
    let updating = updates.as_ref().map(Updates::spawn);
    let service = AgentService::restore(handle, store, stopping, start)
        .await?
        .with_diagnostics(diagnostics)
        .with_updates(updates);
    let sync = service.spawn_sync();
    let direct = direct_tunnel.map(|tunnel| {
        let (agreement, candidates) = service.spawn_direct(handing.lans());
        let links = service.spawn_direct_links(tunnel, handing.paths(), candidates);
        (agreement, links)
    });
    let signal = async {
        shutdown.await;
        info!("stopping");
        let _ = stop.send(true);
    };
    let served = Server::builder()
        .add_service(AgentServer::new(service))
        .serve_with_incoming_shutdown(incoming, signal)
        .await;
    drop(sync);
    if let Some((agreement, mut links)) = direct {
        // The links close themselves once no hub names a peer any more. They go before the hubs'
        // links are handed over: the next run opens its own.
        drop(agreement);
        if timeout(DIRECT_STOP_WAIT, links.join()).await.is_err() {
            warn!("the LAN direct links did not close within {DIRECT_STOP_WAIT:?}");
        }
    }
    drop(updating);
    if let Some(run_dir) = run_dir.filter(RunDir::handover_requested) {
        match handing.hand_over().await {
            Ok(mut left) => {
                left.apps = apps.for_next_run(std::time::Instant::now());
                if let Err(error) = run_dir.save_left(left) {
                    warn!(%error, "recording what was left for the next run failed");
                }
            }
            Err(error) => warn!(%error, "handing over failed"),
        }
    }
    drop(handing);
    // The server and the sync task have dropped the service and its handle, so the agent now
    // stops.
    match timeout(STOP_WAIT, running).await {
        Ok(Ok(())) => info!("the agent stopped"),
        Ok(Err(error)) => warn!("the agent task failed: {error}"),
        Err(_) => warn!("the agent did not stop within {STOP_WAIT:?}"),
    }
    Ok(served?)
}

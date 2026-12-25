//! The companion's HTTP API: JSON on `10.66.0.1` only, for the peers of the overlay.
//!
//! Every route knows its caller by the request's source address (decision 5) and answers
//! anyone else [`ApiError::NotAPeer`](shared::api::ApiError::NotAPeer). Refusals carry
//! `shared`'s [`ErrorBody`](shared::api::ErrorBody); other failures are logged and answered
//! as `Internal`. The logic below it is synchronous, so each request runs on a blocking thread
//! with a pooled connection, and one lock keeps changes in order.

mod admin;
mod error;
mod routes;
mod state;
#[cfg(test)]
mod tests;

use std::{future::Future, io, net::SocketAddr};

pub use admin::{DEFAULT_AUDIT_LIMIT, MAX_AUDIT_LIMIT};
use axum::{
    Router,
    routing::{get, post, put},
};
pub use error::AppError;
use shared::api::paths;
pub use state::{APPLY_DELAY, AppState, MAX_SERVICES, PROBE_INTERVAL};
use tokio::net::TcpListener;

use crate::host::Host;

/// Every route of the API, on `state`.
pub fn router<H: Host + Send + 'static>(state: AppState<H>) -> Router {
    Router::new()
        .route(paths::PEERS, get(routes::peers::<H>))
        .route(
            paths::SERVICES,
            get(routes::services::<H>).put(routes::set_services::<H>),
        )
        .route(paths::FREE_ADDRESSES, get(routes::free_addresses::<H>))
        .route(paths::ADDRESS, post(routes::request_address::<H>))
        .route(paths::EXITS, get(routes::exits::<H>))
        .route(paths::DIRECT, put(routes::announce_direct::<H>))
        .route(paths::DEVICE, put(routes::announce_device::<H>))
        .route(paths::ADMIN_CHALLENGE, post(admin::challenge::<H>))
        .route(paths::ADMIN_ACTION, post(admin::action::<H>))
        .route(paths::AUDIT_LOG, get(admin::audit::<H>))
        .route(paths::ADMIN_SETTINGS, get(admin::settings::<H>))
        .with_state(state)
}

/// Serves the API on `listener` until `shutdown` completes, then waits for a pending change
/// to reach the hub.
///
/// # Errors
/// The listener's I/O error.
pub async fn serve<H: Host + Send + 'static>(
    listener: TcpListener,
    state: AppState<H>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let app = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    state.finish_writes().await;
    Ok(())
}

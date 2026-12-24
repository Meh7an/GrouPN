use std::{
    net::SocketAddr,
    sync::{Arc, MutexGuard, PoisonError},
    time::Duration,
};

use diesel::SqliteConnection;
use shared::Timestamp;
use tokio::{
    sync::{Mutex, Notify, OwnedMutexGuard},
    time::MissedTickBehavior,
};

use super::AppError;
use crate::{
    db::{DbError, DbPool, repo, repo::StoredPeer},
    direct::Announcements,
    engine::Engine,
    error::Error,
    host::Host,
    identity::identify,
    peers::Readdress,
    probe, render,
};

/// How long a change that would cut the caller off waits after its answer, so the answer
/// arrives first: an address change, which moves the peer away from the address the answer
/// goes to, and a sing-box reload, which drops every REALITY stream (the hub server's reload
/// keeps them, but waits just the same).
pub const APPLY_DELAY: Duration = Duration::from_secs(2);

/// How often every TCP service is probed.
pub const PROBE_INTERVAL: Duration = Duration::from_secs(60);

pub use shared::api::MAX_SERVICES;

/// What every request shares: the database, the hub, and the lock that keeps changes in order.
#[derive(Debug)]
pub struct AppState<H> {
    inner: Arc<Inner<H>>,
}

#[derive(Debug)]
struct Inner<H> {
    pool: DbPool,
    host: H,
    writes: Arc<Mutex<()>>,
    probe_now: Notify,
    apply_delay: Duration,
    announcements: std::sync::Mutex<Announcements>,
}

impl<H> Clone for AppState<H> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<H: Host + Send + 'static> AppState<H> {
    /// Shares `pool` and `host`; address changes and engine reloads reach the hub
    /// `apply_delay` after their answer.
    pub fn new(pool: DbPool, host: H, apply_delay: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool,
                host,
                writes: Arc::new(Mutex::new(())),
                probe_now: Notify::new(),
                apply_delay,
                announcements: std::sync::Mutex::default(),
            }),
        }
    }

    /// What the peers announced for the LAN direct path.
    pub(super) fn announcements(&self) -> MutexGuard<'_, Announcements> {
        self.inner
            .announcements
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` on a blocking thread with a pooled connection, for the active peer whose own
    /// overlay address is `source`.
    pub(super) async fn as_caller<T, F>(&self, source: SocketAddr, work: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&mut SqliteConnection, &H, &StoredPeer) -> Result<T, Error> + Send + 'static,
    {
        self.blocking(move |conn, host| {
            let overlay = repo::load_overlay(conn)?;
            let peers = repo::active_peers(conn)?;
            let caller = identify(&peers, overlay, source.ip())?;
            work(conn, host, caller)
        })
        .await
    }

    /// Waits for every change before it, then holds changes back until the guard is dropped.
    pub(super) async fn lock_writes(&self) -> OwnedMutexGuard<()> {
        Arc::clone(&self.inner.writes).lock_owned().await
    }

    /// Wakes the probe loop for a run now.
    pub(super) fn probe_soon(&self) {
        self.inner.probe_now.notify_one();
    }

    /// Applies a committed address change once [`APPLY_DELAY`] has passed, holding `guard`
    /// until it is on the hub. A failure is logged; the installed files then differ from the
    /// database and the next change is refused until they match.
    pub(super) fn apply_later(&self, change: Readdress, guard: OwnedMutexGuard<()>) {
        let state = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(state.inner.apply_delay).await;
            let peer = change.lease.peer.clone();
            let host = change.lease.host;
            match state
                .blocking(move |conn, hub| change.apply(conn, hub))
                .await
            {
                Ok(()) => tracing::info!("moved {peer} to host {host} on the hub"),
                Err(error) => tracing::error!("cannot move {peer} to host {host}: {error}"),
            }
            drop(guard);
        });
    }

    /// Reloads `engine` once [`APPLY_DELAY`] has passed, holding `guard` until it has. A
    /// failure is logged; the engine then runs its old config until it reloads again.
    pub(super) fn reload_later(&self, engine: Engine, guard: OwnedMutexGuard<()>) {
        let state = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(state.inner.apply_delay).await;
            match tokio::task::spawn_blocking(move || engine.reload(&state.inner.host)).await {
                Ok(Ok(())) => tracing::info!("reloaded {engine}"),
                Ok(Err(error)) => tracing::error!("cannot reload {engine}: {error}"),
                Err(join) => tracing::error!("cannot reload {engine}: {join}"),
            }
            drop(guard);
        });
    }

    /// Compares the installed server files with the database's rendering.
    ///
    /// # Errors
    /// [`AppError::Internal`] holding [`Error::Drift`] with the files that differ.
    pub async fn check_installed(&self) -> Result<(), AppError> {
        let _guard = self.lock_writes().await;
        self.blocking(|conn, host| render::check_installed(conn, host))
            .await
    }

    /// Probes every TCP service once, in line with the other changes; returns how many.
    ///
    /// # Errors
    /// [`AppError::Internal`].
    pub async fn probe_once(&self) -> Result<usize, AppError> {
        let _guard = self.lock_writes().await;
        self.blocking(|conn, host| probe::probe_services(conn, host, Timestamp::now()))
            .await
    }

    /// Probes every `interval` and whenever a peer announces services, for as long as the
    /// process runs. A failed run is logged.
    pub async fn run_probes(self, interval: Duration) {
        let mut ticks = tokio::time::interval(interval);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = ticks.tick() => {}
                () = self.inner.probe_now.notified() => {}
            }
            if let Err(error) = self.probe_once().await {
                tracing::warn!("service probe failed: {error}");
            }
        }
    }

    #[cfg(test)]
    pub(super) fn host(&self) -> &H {
        &self.inner.host
    }

    /// Waits until no change is pending.
    pub async fn finish_writes(&self) {
        drop(self.lock_writes().await);
    }

    async fn blocking<T, F>(&self, work: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&mut SqliteConnection, &H) -> Result<T, Error> + Send + 'static,
    {
        let state = self.clone();
        let task = tokio::task::spawn_blocking(move || {
            let mut conn = state.inner.pool.get().map_err(DbError::from)?;
            work(&mut conn, &state.inner.host)
        });
        match task.await {
            Ok(result) => result.map_err(AppError::from),
            Err(join) => Err(AppError::Internal(join.into())),
        }
    }
}

//! M0.5 spike: the Rust core inside Android's `VpnService`, through UniFFI. Throwaway; findings
//! go to NOTES.md and PROGRESS.md.
//!
//! The Kotlin app implements [`Host`] (`protect`, establishing the TUN, logging) and drives a
//! [`Tunnel`]: one TUN carries the router's flows to the hub exit and, split off before the
//! router, the overlay's packets through GotaTun and wgframe.
#![cfg(any(target_os = "android", target_os = "linux"))]

mod bench;
mod platform;
mod session;
mod tun;
mod vpn;

use std::{
    fmt, fs,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::runtime::Runtime;

use crate::session::Session;

uniffi::setup_scaffolding!();

/// What the app does for the core.
#[uniffi::export(with_foreign)]
pub trait Host: Send + Sync {
    /// `VpnService.protect(fd)`: whether the socket now bypasses the VPN.
    fn protect(&self, fd: i32) -> bool;

    /// Establishes the VPN interface and returns its descriptor, detached so the core owns and
    /// closes it; a negative value when Android refused.
    fn open_tun(&self, request: TunRequest) -> i32;

    /// One line for the app's log.
    fn log(&self, line: String);
}

/// The interface the core asks the app to establish.
#[derive(Debug, Clone, uniffi::Record)]
pub struct TunRequest {
    /// Addresses as `address/prefix`.
    pub addresses: Vec<String>,
    /// Routes as `network/prefix`.
    pub routes: Vec<String>,
    pub dns_servers: Vec<String>,
    pub mtu: u16,
}

/// A snapshot of the running core, for the app's measurements.
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct Stats {
    pub tun_up: bool,
    /// Seconds since WireGuard's last handshake with the hub.
    pub last_handshake_secs: Option<f64>,
    pub wireguard_rx_bytes: u64,
    pub wireguard_tx_bytes: u64,
    pub stream_open: bool,
    pub streams_opened: u64,
    /// Sockets `protect` accepted and refused since the start.
    pub protected: u64,
    pub protect_refused: u64,
    /// Descriptors the whole app process holds.
    pub open_fds: u32,
    /// The process's resident memory.
    pub rss_kib: u64,
}

/// Why a call failed.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    Failed { reason: String },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<anyhow::Error> for CoreError {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed {
            reason: format!("{error:#}"),
        }
    }
}

/// The core as the app holds it: one runtime, at most one running session.
#[derive(uniffi::Object)]
pub struct Tunnel {
    runtime: Runtime,
    session: Mutex<Option<Session>>,
}

impl fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tunnel").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl Tunnel {
    /// Makes the runtime; nothing connects until [`Tunnel::start`].
    ///
    /// # Errors
    /// Returns why the runtime could not start.
    #[uniffi::constructor]
    pub fn new() -> Result<Arc<Self>, CoreError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| anyhow::Error::from(error).context("starting the runtime"))?;
        Ok(Arc::new(Self {
            runtime,
            session: Mutex::new(None),
        }))
    }

    /// Connects with `bundle` (a lab `.groupn` file's text) and opens the TUN through `host`.
    /// `resolvers` are the physical network's DNS servers; `direct_names` go on the *never* list,
    /// so their lookups and flows leave on protected sockets. A running session is stopped first.
    ///
    /// # Errors
    /// Returns the step that failed.
    pub fn start(
        &self,
        bundle: String,
        host: Arc<dyn Host>,
        resolvers: Vec<String>,
        direct_names: Vec<String>,
    ) -> Result<(), CoreError> {
        self.stop();
        let session =
            self.runtime
                .block_on(Session::start(&bundle, host, &resolvers, &direct_names))?;
        *self.lock() = Some(session);
        Ok(())
    }

    /// Takes the TUN down and disconnects; a no-op when nothing runs.
    pub fn stop(&self) {
        let session = self.lock().take();
        if let Some(session) = session {
            self.runtime.block_on(session.stop());
        }
    }

    pub fn stats(&self) -> Stats {
        let guard = self.lock();
        let mut stats = match guard.as_ref() {
            Some(session) => self.runtime.block_on(session.stats()),
            None => Stats::default(),
        };
        stats.open_fds = open_fds();
        stats.rss_kib = rss_kib();
        stats
    }

    /// TCP throughput to `peer` (`lab/bench_peer.py`) for `seconds`, in Mbps.
    ///
    /// # Errors
    /// Returns why the connection failed.
    pub fn bench(&self, peer: String, upload: bool, seconds: u32) -> Result<f64, CoreError> {
        let peer = parse_address(&peer)?;
        let length = Duration::from_secs(seconds.into());
        Ok(self
            .runtime
            .block_on(bench::throughput(peer, upload, length))?)
    }

    /// A TCP connect time to `target`, in milliseconds.
    ///
    /// # Errors
    /// Returns why the connect failed.
    pub fn connect_time(&self, target: String) -> Result<f64, CoreError> {
        let target = parse_address(&target)?;
        Ok(self.runtime.block_on(bench::connect_time(target))?)
    }

    /// The addresses `name` resolves to through the VPN's DNS.
    ///
    /// # Errors
    /// Returns why the lookup failed.
    pub fn lookup(&self, name: String) -> Result<Vec<String>, CoreError> {
        Ok(self.runtime.block_on(bench::lookup(&name))?)
    }
}

impl Tunnel {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn parse_address(text: &str) -> anyhow::Result<SocketAddr> {
    text.parse()
        .map_err(|error| anyhow::anyhow!("{text:?} is not an address and port: {error}"))
}

fn open_fds() -> u32 {
    fs::read_dir("/proc/self/fd").map_or(0, |entries| {
        u32::try_from(entries.count()).unwrap_or(u32::MAX)
    })
}

fn rss_kib() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))
                .and_then(|value| value.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

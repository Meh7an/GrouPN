//! The leg to the REALITY target. Its name is resolved before the first client and then again in
//! the background, so no dial waits on DNS: a lost lookup stalled sing-box's dials on the lab
//! hub (a 10 s DNS timeout against the client's 5 s), and an old answer is better than none.
//!
//! A dead target must not take the hub down, as one address that never answered did on the live
//! hub: dials race the target's addresses, and a failed dial marks the target down. While it is
//! down no connection dials; one background probe does, until the target answers again. The
//! target's last live ServerHellos wait in [`HelloCache`] for the clients served meanwhile.

use std::{
    io,
    net::SocketAddr,
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, Instant},
};

use shared::Host;
use tokio::{
    net::{TcpStream, lookup_host},
    sync::watch,
    task::{JoinHandle, JoinSet},
    time::{interval, sleep, timeout},
};
use tracing::{info, warn};

use crate::cache::{self, HelloCache};

/// How long the target's dial may take, and then how long its ServerHello. Each is under the
/// client's own 5 s dial timeout, but the two together can pass it: a client may give up on a
/// handshake the hub still finishes. The hub's slow-handshake line shows which leg took the time.
pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a dial waits for an address before it also tries the next one.
const STAGGER: Duration = Duration::from_millis(250);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH: Duration = Duration::from_secs(60);
const PROBE_INTERVAL: Duration = Duration::from_secs(5);

/// Whether the target answered the last dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Health {
    Up,
    Down { since: Instant },
}

/// The timings a target runs by; tests shorten them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuning {
    /// How often the background probe dials a target that is down.
    pub(crate) probe_interval: Duration,
    /// How old a cached ServerHello may be and still serve a client.
    pub(crate) max_age: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            probe_interval: PROBE_INTERVAL,
            max_age: cache::MAX_AGE,
        }
    }
}

#[derive(Debug)]
struct Shared {
    addresses: RwLock<Vec<SocketAddr>>,
    /// The address that answered last, which the next dial starts with.
    last: Mutex<Option<SocketAddr>>,
    health: watch::Sender<Health>,
    cache: HelloCache,
    probe_interval: Duration,
}

impl Shared {
    /// The addresses to dial now, the one that answered last first.
    fn ordered(&self) -> Vec<SocketAddr> {
        let mut addresses = self
            .addresses
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let last = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(position) = last.and_then(|last| addresses.iter().position(|a| *a == last)) {
            addresses[..=position].rotate_right(1);
        }
        addresses
    }

    /// Dials the addresses, one more every [`STAGGER`] and at once when one fails, and returns
    /// the first stream that connects, within [`DIAL_TIMEOUT`] in all.
    async fn connect(&self) -> io::Result<TcpStream> {
        let (address, stream) = timeout(DIAL_TIMEOUT, race(self.ordered()))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the target did not answer"))??;
        let _ = stream.set_nodelay(true);
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(address);
        Ok(stream)
    }

    fn mark_down(&self, error: &io::Error) {
        let went_down = self.health.send_if_modified(|health| {
            let up = *health == Health::Up;
            if up {
                *health = Health::Down {
                    since: Instant::now(),
                };
            }
            up
        });
        if went_down {
            warn!(
                %error,
                "the target is not answering; \
                 authenticated clients are served from the cached ServerHello"
            );
        }
    }

    fn mark_up(&self) {
        let mut down_for = None;
        self.health.send_if_modified(|health| {
            if let Health::Down { since } = *health {
                down_for = Some(since.elapsed());
                *health = Health::Up;
                return true;
            }
            false
        });
        if let Some(down_for) = down_for {
            info!(?down_for, "the target answers again");
        }
    }
}

/// Where the target is: a fixed address, or a name with its last IPv4 answer, how it has been
/// answering, and the ServerHellos it last sent.
#[derive(Debug)]
pub(crate) struct Target {
    shared: Arc<Shared>,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Target {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Target {
    /// Resolves `host` and, for a name, refreshes it every minute on the current runtime until
    /// the target is dropped.
    ///
    /// # Errors
    /// When the first lookup finds no IPv4 address.
    pub(crate) async fn new(host: &Host, port: u16) -> io::Result<Self> {
        Self::with_tuning(host, port, Tuning::default()).await
    }

    /// As [`Target::new`], with the timings of `tuning`.
    ///
    /// # Errors
    /// When the first lookup finds no IPv4 address.
    pub(crate) async fn with_tuning(host: &Host, port: u16, tuning: Tuning) -> io::Result<Self> {
        let name = match host {
            Host::Ip(address) => {
                return Ok(Self::with_addresses(
                    vec![SocketAddr::from((*address, port))],
                    tuning,
                ));
            }
            Host::Domain(name) => name.to_string(),
        };
        let first = lookup(&name, port).await?;
        if first.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the target has no IPv4 address",
            ));
        }
        let mut target = Self::with_addresses(first, tuning);
        let shared = Arc::clone(&target.shared);
        target.tasks.push(tokio::spawn(async move {
            let mut ticks = interval(REFRESH);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                if let Ok(found) = lookup(&name, port).await
                    && !found.is_empty()
                {
                    *shared
                        .addresses
                        .write()
                        .unwrap_or_else(PoisonError::into_inner) = found;
                }
            }
        }));
        Ok(target)
    }

    /// A target at fixed `addresses`, with the probe that watches it while it is down.
    pub(crate) fn with_addresses(addresses: Vec<SocketAddr>, tuning: Tuning) -> Self {
        let shared = Arc::new(Shared {
            addresses: RwLock::new(addresses),
            last: Mutex::new(None),
            health: watch::Sender::new(Health::Up),
            cache: HelloCache::new(tuning.max_age),
            probe_interval: tuning.probe_interval,
        });
        let probe = tokio::spawn(probe(Arc::clone(&shared)));
        Self {
            shared,
            tasks: vec![probe],
        }
    }

    /// The addresses dials go to now.
    #[cfg(test)]
    pub(crate) fn addresses(&self) -> Vec<SocketAddr> {
        self.shared
            .addresses
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn health(&self) -> Health {
        *self.shared.health.borrow()
    }

    /// The ServerHellos the target last sent live.
    pub(crate) fn cache(&self) -> &HelloCache {
        &self.shared.cache
    }

    /// Marks the target down because of `error`, for a failure the dial did not see.
    pub(crate) fn mark_down(&self, error: &io::Error) {
        self.shared.mark_down(error);
    }

    /// Dials the target for one connection. `None` when it is down, without dialing, or when
    /// this dial fails, which marks it down.
    pub(crate) async fn dial(&self) -> Option<TcpStream> {
        if matches!(self.health(), Health::Down { .. }) {
            return None;
        }
        match self.shared.connect().await {
            Ok(stream) => {
                self.shared.mark_up();
                Some(stream)
            }
            Err(error) => {
                self.shared.mark_down(&error);
                None
            }
        }
    }
}

/// While the target is down, dials it every probe interval until it answers, then marks it up.
async fn probe(shared: Arc<Shared>) {
    let mut health = shared.health.subscribe();
    loop {
        let down = health
            .wait_for(|health| matches!(health, Health::Down { .. }))
            .await
            .is_ok();
        if !down {
            return;
        }
        loop {
            sleep(shared.probe_interval).await;
            if shared.connect().await.is_ok() {
                shared.mark_up();
                break;
            }
        }
    }
}

/// Connects to `addresses` in turn, starting the next after [`STAGGER`] or when the last one
/// started fails, and returns the first stream that connects. The others are dropped.
async fn race(addresses: Vec<SocketAddr>) -> io::Result<(SocketAddr, TcpStream)> {
    let mut remaining = addresses.into_iter();
    let mut attempts = JoinSet::new();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no target address");
    loop {
        if let Some(address) = remaining.next() {
            attempts.spawn(async move { (address, connect(address).await) });
        } else if attempts.is_empty() {
            return Err(last);
        }
        tokio::select! {
            () = sleep(STAGGER), if !remaining.as_slice().is_empty() => {}
            done = attempts.join_next() => match done {
                Some(Ok((address, Ok(stream)))) => return Ok((address, stream)),
                Some(Ok((_, Err(error)))) => last = error,
                _ => {}
            },
        }
    }
}

/// Addresses whose connects never finish, which tests register: not every OS lets a loopback
/// listener blackhole a connect (macOS resets it).
#[cfg(test)]
pub(crate) static HUNG: Mutex<Vec<SocketAddr>> = Mutex::new(Vec::new());

async fn connect(address: SocketAddr) -> io::Result<TcpStream> {
    #[cfg(test)]
    if HUNG
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&address)
    {
        std::future::pending::<()>().await;
    }
    TcpStream::connect(address).await
}

async fn lookup(name: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    let found = timeout(LOOKUP_TIMEOUT, lookup_host((name, port)))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the lookup timed out"))??;
    Ok(found.filter(SocketAddr::is_ipv4).collect())
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[tokio::test]
    async fn test_target_dials_a_fixed_address_and_marks_itself_down_when_refused() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = Target::new(&Host::Ip(Ipv4Addr::LOCALHOST), port)
            .await
            .unwrap();
        assert_eq!(target.tasks.len(), 1);
        assert!(target.dial().await.is_some());
        assert_eq!(target.health(), Health::Up);
        drop(listener);
        assert!(target.dial().await.is_none());
        assert!(matches!(target.health(), Health::Down { .. }));
    }

    #[tokio::test]
    async fn test_target_resolves_a_name_to_ipv4_only() {
        let target = Target::new(&"localhost".parse().unwrap(), 443)
            .await
            .unwrap();
        assert_eq!(target.tasks.len(), 2);
        assert!(!target.addresses().is_empty());
        assert!(target.addresses().iter().all(SocketAddr::is_ipv4));
    }
}

//! The leg to the REALITY target. Its name is resolved before the first client and then again in
//! the background, so no dial waits on DNS: a lost lookup stalled sing-box's dials on the lab
//! hub (a 10 s DNS timeout against the client's 5 s), and an old answer is better than none.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, RwLock},
    time::Duration,
};

use tokio::{
    net::{TcpStream, lookup_host},
    time::{interval, timeout},
};

/// Under the client's own 5 s dial timeout, so a slow target fails the target leg first.
pub const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH: Duration = Duration::from_secs(60);

/// Where the target is: a fixed address, or a name with its last IPv4 answer.
#[derive(Debug, Clone)]
pub struct Target {
    host: Arc<str>,
    port: u16,
    addresses: Arc<RwLock<Vec<Ipv4Addr>>>,
}

impl Target {
    /// Resolves `host` (a name or an IPv4 address) and, for a name, refreshes it every minute
    /// on the current runtime.
    ///
    /// # Errors
    /// When the first lookup finds no IPv4 address.
    pub async fn new(host: &str, port: u16) -> io::Result<Self> {
        let target = Self {
            host: host.into(),
            port,
            addresses: Arc::default(),
        };
        if let Ok(address) = host.parse::<Ipv4Addr>() {
            target.set(vec![address]);
            return Ok(target);
        }
        let first = target.lookup().await?;
        if first.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the target has no IPv4 address",
            ));
        }
        target.set(first);
        let refresher = target.clone();
        tokio::spawn(async move {
            let mut ticks = interval(REFRESH);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                if let Ok(found) = refresher.lookup().await
                    && !found.is_empty()
                {
                    refresher.set(found);
                }
            }
        });
        Ok(target)
    }

    async fn lookup(&self) -> io::Result<Vec<Ipv4Addr>> {
        let found = timeout(LOOKUP_TIMEOUT, lookup_host((&*self.host, self.port)))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the lookup timed out"))??;
        Ok(found
            .filter_map(|address| match address {
                SocketAddr::V4(v4) => Some(*v4.ip()),
                SocketAddr::V6(_) => None,
            })
            .collect())
    }

    fn set(&self, found: Vec<Ipv4Addr>) {
        *self
            .addresses
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = found;
    }

    /// The addresses dials go to now.
    pub fn addresses(&self) -> Vec<SocketAddr> {
        self.addresses
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|ip| SocketAddr::from((*ip, self.port)))
            .collect()
    }

    /// Dials the first address that answers within [`DIAL_TIMEOUT`] in all.
    ///
    /// # Errors
    /// When none does.
    pub async fn dial(&self) -> io::Result<TcpStream> {
        let addresses = self.addresses();
        let attempt = async {
            let mut last = io::Error::new(io::ErrorKind::NotFound, "no target address");
            for address in addresses {
                match TcpStream::connect(address).await {
                    Ok(stream) => {
                        let _ = stream.set_nodelay(true);
                        return Ok(stream);
                    }
                    Err(error) => last = error,
                }
            }
            Err(last)
        };
        timeout(DIAL_TIMEOUT, attempt)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the target did not answer"))?
    }
}

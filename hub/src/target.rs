//! The leg to the REALITY target. Its name is resolved before the first client and then again in
//! the background, so no dial waits on DNS: a lost lookup stalled sing-box's dials on the lab
//! hub (a 10 s DNS timeout against the client's 5 s), and an old answer is better than none.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, RwLock},
    time::Duration,
};

use shared::Host;
use tokio::{
    net::{TcpStream, lookup_host},
    task::JoinHandle,
    time::{interval, timeout},
};

/// Under the client's own 5 s dial timeout, so a slow target fails the target leg first.
pub(crate) const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const REFRESH: Duration = Duration::from_secs(60);

/// Where the target is: a fixed address, or a name with its last IPv4 answer.
#[derive(Debug)]
pub(crate) struct Target {
    port: u16,
    addresses: Arc<RwLock<Vec<Ipv4Addr>>>,
    refresher: Option<JoinHandle<()>>,
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Some(refresher) = &self.refresher {
            refresher.abort();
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
        let name = match host {
            Host::Ip(address) => {
                return Ok(Self {
                    port,
                    addresses: Arc::new(RwLock::new(vec![*address])),
                    refresher: None,
                });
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
        let addresses = Arc::new(RwLock::new(first));
        let shared = Arc::clone(&addresses);
        let refresher = tokio::spawn(async move {
            let mut ticks = interval(REFRESH);
            ticks.tick().await;
            loop {
                ticks.tick().await;
                if let Ok(found) = lookup(&name, port).await
                    && !found.is_empty()
                {
                    *shared
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = found;
                }
            }
        });
        Ok(Self {
            port,
            addresses,
            refresher: Some(refresher),
        })
    }

    /// The addresses dials go to now.
    pub(crate) fn addresses(&self) -> Vec<SocketAddr> {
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
    pub(crate) async fn dial(&self) -> io::Result<TcpStream> {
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

async fn lookup(name: &str, port: u16) -> io::Result<Vec<Ipv4Addr>> {
    let found = timeout(LOOKUP_TIMEOUT, lookup_host((name, port)))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the lookup timed out"))??;
    Ok(found
        .filter_map(|address| match address {
            SocketAddr::V4(v4) => Some(*v4.ip()),
            SocketAddr::V6(_) => None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_target_dials_a_fixed_address_and_fails_fast_when_refused() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let target = Target::new(&Host::Ip(Ipv4Addr::LOCALHOST), port)
            .await
            .unwrap();
        assert!(target.refresher.is_none());
        assert!(target.dial().await.is_ok());
        drop(listener);
        assert!(target.dial().await.is_err());
    }

    #[tokio::test]
    async fn test_target_resolves_a_name_to_ipv4_only() {
        let target = Target::new(&"localhost".parse().unwrap(), 443)
            .await
            .unwrap();
        assert!(!target.addresses().is_empty());
        assert!(target.addresses().iter().all(SocketAddr::is_ipv4));
    }
}

//! The router's one exit, which hands each flow to the hub its destination is assigned to. A
//! FakeIP flow arrives by name and any other by address, so a rule matches either.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use shared::Ipv4Network;
use tokio::io::{ReadHalf, WriteHalf};
use tracing::debug;
use transport::{
    Client, MAX_DATAGRAM, SecureStream, Stream, Target, TargetHost, UdpReceiver, UdpSender,
};

/// What a `--via` rule matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Matcher {
    Network(Ipv4Network),
    Domain(String),
}

impl Matcher {
    /// Reads an address, a network or a domain.
    pub fn parse(rule: &str) -> Self {
        if let Some(host) = rule
            .parse::<Ipv4Addr>()
            .ok()
            .and_then(|address| Ipv4Network::new(address, 32).ok())
        {
            return Self::Network(host);
        }
        match rule.parse::<Ipv4Network>() {
            Ok(network) => Self::Network(network),
            Err(_) => Self::Domain(rule.trim_end_matches('.').to_ascii_lowercase()),
        }
    }

    fn matches(&self, target: &router::Target) -> bool {
        match (self, target) {
            (Self::Network(network), router::Target::Address(address)) => {
                network.contains(*address.ip())
            }
            (Self::Domain(domain), router::Target::Name(name, _)) => {
                let name = name.trim_end_matches('.').to_ascii_lowercase();
                name == *domain || name.ends_with(&format!(".{domain}"))
            }
            _ => false,
        }
    }
}

/// One hub's way out, as the dispatcher holds it.
#[derive(Debug)]
pub struct Way {
    pub name: String,
    pub client: Client,
    pub flows: AtomicU64,
}

/// Picks a hub per flow: the first rule that matches, else the selected hub.
#[derive(Debug, Clone)]
pub struct Dispatch {
    ways: Arc<Vec<Way>>,
    rules: Arc<Vec<(Matcher, usize)>>,
    selected: usize,
}

impl Dispatch {
    pub fn new(ways: Vec<Way>, rules: Vec<(Matcher, usize)>, selected: usize) -> Self {
        Self {
            ways: Arc::new(ways),
            rules: Arc::new(rules),
            selected,
        }
    }

    /// Flows handed to each hub so far, by name.
    pub fn counts(&self) -> Vec<(String, u64)> {
        self.ways
            .iter()
            .map(|way| (way.name.clone(), way.flows.load(Ordering::Relaxed)))
            .collect()
    }

    fn pick(&self, target: &router::Target) -> &Client {
        let index = self
            .rules
            .iter()
            .find(|(matcher, _)| matcher.matches(target))
            .map_or(self.selected, |(_, index)| *index);
        let way = &self.ways[index];
        way.flows.fetch_add(1, Ordering::Relaxed);
        debug!(hub = %way.name, ?target, "flow");
        &way.client
    }
}

/// The sending half of a UDP flow through one hub.
pub struct Sender(UdpSender<WriteHalf<Stream>>);

/// The receiving half of a UDP flow through one hub.
pub struct Receiver(UdpReceiver<ReadHalf<Stream>>);

impl router::Exit for Dispatch {
    type Stream = Stream;
    type Tls = SecureStream;
    type Sender = Sender;
    type Receiver = Receiver;

    const MAX_DATAGRAM: usize = MAX_DATAGRAM;

    async fn connect_tcp(&self, target: &router::Target) -> io::Result<Stream> {
        Ok(self
            .pick(target)
            .connect_tcp(&transport_target(target))
            .await?)
    }

    async fn connect_tls(&self, target: SocketAddrV4, name: &str) -> io::Result<SecureStream> {
        let client = self.pick(&router::Target::Address(target));
        Ok(client
            .connect_tls(&Target::from(SocketAddr::V4(target)), name)
            .await?)
    }

    async fn connect_udp(&self, target: &router::Target) -> io::Result<(Sender, Receiver)> {
        let client = self.pick(target);
        let (sender, receiver) = client.connect_udp(transport_target(target)).await?;
        Ok((Sender(sender), Receiver(receiver)))
    }
}

impl router::DatagramSender for Sender {
    async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        self.0.send(payload).await
    }
}

impl router::DatagramReceiver for Receiver {
    async fn recv(&mut self, out: &mut [u8]) -> io::Result<Option<usize>> {
        self.0.recv(out).await
    }
}

fn transport_target(target: &router::Target) -> Target {
    match target {
        router::Target::Address(address) => Target::from(SocketAddr::V4(*address)),
        router::Target::Name(name, port) => Target {
            host: TargetHost::Domain(name.clone()),
            port: *port,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_name(name: &str) -> router::Target {
        router::Target::Name(name.to_owned(), 80)
    }

    fn by_address(address: [u8; 4]) -> router::Target {
        router::Target::Address(SocketAddrV4::new(Ipv4Addr::from(address), 80))
    }

    #[test]
    fn test_domain_rule_matches_the_name_and_its_subdomains_only() {
        let rule = Matcher::parse("b.multihub.test");

        assert!(rule.matches(&by_name("b.multihub.test")));
        assert!(rule.matches(&by_name("x.B.multihub.test.")));
        assert!(!rule.matches(&by_name("ab.multihub.test")));
        assert!(!rule.matches(&by_address([192, 0, 2, 20])));
    }

    #[test]
    fn test_address_and_network_rules_match_by_address_only() {
        let host = Matcher::parse("192.0.2.20");
        let network = Matcher::parse("198.51.100.0/24");

        assert!(host.matches(&by_address([192, 0, 2, 20])));
        assert!(!host.matches(&by_address([192, 0, 2, 21])));
        assert!(network.matches(&by_address([198, 51, 100, 7])));
        assert!(!network.matches(&by_name("198.51.100.7")));
    }
}

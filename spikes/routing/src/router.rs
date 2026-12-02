//! Decision 9's router: each flow from the TUN goes through the transport or direct, by its
//! domain (FakeIP, or sniffed) and then its address.

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use shared::RuleListKind;
use tokio::{
    io::AsyncReadExt,
    net::UdpSocket,
    sync::mpsc,
    time::{sleep, timeout},
};

use crate::{
    dns::{Answer, Resolver},
    fakeip::FakePool,
    logging::log,
    outbound::{Outbound, Target, socks_address},
    policy::{Policy, Route},
    rules::Matcher,
    sniff::{self, QuicSniffer, STREAM_LIMIT, Sniff},
    stack::{Dispatch, Wake, flow::Ends},
    tunnel::Tunnel,
    udp,
};

/// How long a TCP flow waits for its client's first bytes before it is routed on its address.
const SNIFF_WAIT: Duration = Duration::from_millis(300);
/// How long a UDP flow waits for more client Initials while its QUIC SNI is incomplete.
const QUIC_WAIT: Duration = Duration::from_millis(150);
const UDP_IDLE: Duration = Duration::from_secs(60);
const UDP_QUEUE: usize = 64;
const DNS_PORT: u16 = 53;

/// Live UDP flows by (client, destination), each fed through its task's queue.
pub type Sessions = Mutex<HashMap<(SocketAddrV4, SocketAddrV4), mpsc::Sender<Vec<u8>>>>;

pub struct Router {
    pub matcher: Matcher,
    pub policy: Policy,
    pub pool: Mutex<FakePool>,
    pub tunnel: Arc<Tunnel>,
    pub outbound: Outbound,
    /// The stack's address on the TUN, where the agent's resolver answers.
    pub dns_address: Ipv4Addr,
    /// The TUN subnet's own broadcast address.
    pub link_broadcast: Ipv4Addr,
    pub runtime: tokio::runtime::Handle,
    pub udp_out: mpsc::Sender<Vec<u8>>,
    pub waker: Arc<dyn Wake>,
    pub sessions: Sessions,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

/// The stack's view of the router.
#[derive(Debug)]
pub struct Dispatcher(pub Arc<Router>);

impl Dispatch for Dispatcher {
    fn tcp(&self, target: SocketAddrV4, ends: Ends) {
        let router = Arc::clone(&self.0);
        self.0.runtime.spawn(router.tcp(target, ends));
    }

    fn udp(&self, packet: &[u8]) {
        let Some(datagram) = udp::parse(packet) else {
            return;
        };
        let router = &self.0;
        let destination = datagram.destination;
        // macOS sends mDNS and other link-local multicast out of every interface, the TUN too;
        // Windows sends NetBIOS to the TUN subnet's broadcast address.
        let ip = *destination.ip();
        if ip.is_multicast() || ip.is_broadcast() || ip == router.link_broadcast {
            return;
        }
        let to_resolver = destination.port() == DNS_PORT
            && (*destination.ip() == router.dns_address || router.policy.mode.captures_all());
        if to_resolver {
            let query = datagram.payload.to_vec();
            let source = datagram.source;
            router
                .runtime
                .spawn(Arc::clone(router).dns(source, destination, query));
            return;
        }
        let key = (datagram.source, destination);
        let mut sessions = router
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = sessions.get(&key) {
            // A full queue drops the datagram, as a congested link would.
            let _ = session.try_send(datagram.payload.to_vec());
            return;
        }
        let (tx, rx) = mpsc::channel(UDP_QUEUE);
        let _ = tx.try_send(datagram.payload.to_vec());
        sessions.insert(key, tx);
        router
            .runtime
            .spawn(Arc::clone(router).udp_session(key.0, key.1, rx));
    }
}

/// What the router chose for a flow, and why.
#[derive(Debug)]
struct Decision {
    route: Route,
    verdict: Option<RuleListKind>,
    /// The flow's domain, from FakeIP or sniffing.
    domain: Option<String>,
    fake: bool,
}

impl Decision {
    fn describe(&self) -> String {
        let source = if self.fake { "fakeip" } else { "sniffed" };
        let domain = self
            .domain
            .as_deref()
            .map_or_else(|| "-".to_owned(), |name| format!("{name} ({source})"));
        let verdict = match self.verdict {
            Some(RuleListKind::Always) => "always",
            Some(RuleListKind::Never) => "never",
            None => "unmatched",
        };
        format!("{domain} {verdict} -> {}", self.route)
    }
}

impl Router {
    fn decide(&self, destination: SocketAddrV4, sniffed: Option<String>) -> Decision {
        let fake_name = self
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .lookup(*destination.ip())
            .map(str::to_owned);
        let fake = fake_name.is_some();
        let domain = fake_name.or(sniffed);
        let verdict = domain
            .as_deref()
            .and_then(|name| self.matcher.domain(name))
            .or_else(|| {
                (!fake)
                    .then(|| self.matcher.ip(*destination.ip()))
                    .flatten()
            });
        let route = self
            .policy
            .route(verdict, *destination.ip(), self.tunnel.is_up());
        Decision {
            route,
            verdict,
            domain,
            fake,
        }
    }

    /// The target as the transport gets it: a FakeIP flow is sent by name.
    fn vpn_target(decision: &Decision, destination: SocketAddrV4) -> Target {
        match (&decision.domain, decision.fake) {
            (Some(name), true) => Target::Name(name.clone(), destination.port()),
            _ => Target::Address(destination),
        }
    }

    /// The real address of a flow sent direct; a FakeIP flow's name is resolved upstream.
    async fn direct_address(
        &self,
        decision: &Decision,
        destination: SocketAddrV4,
    ) -> io::Result<SocketAddrV4> {
        match (&decision.domain, decision.fake) {
            (Some(name), true) => Ok(SocketAddrV4::new(
                self.outbound.resolve(name).await?,
                destination.port(),
            )),
            _ => Ok(destination),
        }
    }

    /// The route after the transport failed: the flow goes on as if the tunnel had been down.
    fn fallback(&self, decision: &Decision, destination: SocketAddrV4, error: &io::Error) -> Route {
        self.tunnel.mark_down(&error.to_string());
        self.policy
            .route(decision.verdict, *destination.ip(), false)
    }

    async fn tcp(self: Arc<Self>, destination: SocketAddrV4, mut ends: Ends) {
        let started = Instant::now();
        let fake = self
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(*destination.ip());
        let (first, sniffed) = if fake {
            (Vec::new(), None)
        } else {
            sniff_stream(&mut ends).await
        };
        let mut decision = self.decide(destination, sniffed);
        let mut stream = None;
        if decision.route == Route::Vpn {
            match self
                .outbound
                .vpn_tcp(&Self::vpn_target(&decision, destination))
                .await
            {
                Ok(vpn) => stream = Some(vpn),
                Err(error) => decision.route = self.fallback(&decision, destination, &error),
            }
        }
        if decision.route == Route::Direct {
            let dialed = match self.direct_address(&decision, destination).await {
                Ok(address) => self.outbound.direct_tcp(address).await,
                Err(error) => Err(error),
            };
            match dialed {
                Ok(direct) => stream = Some(direct),
                Err(error) => {
                    log!(
                        "tcp {destination} {}: direct dial failed: {error}",
                        decision.describe()
                    );
                    ends.refuse();
                    return;
                }
            }
        }
        let elapsed = started.elapsed().as_millis();
        log!("tcp {destination} {} ({elapsed} ms)", decision.describe());
        let Some(stream) = stream else {
            ends.refuse();
            return;
        };
        if let Err(error) = ends.carry(stream, first).await {
            log!("tcp {destination}: {error}");
        }
    }

    async fn dns(self: Arc<Self>, client: SocketAddrV4, resolver: SocketAddrV4, query: Vec<u8>) {
        let answer = Resolver {
            matcher: &self.matcher,
            pool: &self.pool,
            fake_all: self.policy.mode.captures_all(),
        }
        .answer(&query);
        let reply = match answer {
            Answer::Reply(reply) => reply,
            Answer::Forward => match self.outbound.forward_dns(&query).await {
                Ok(reply) => reply,
                Err(error) => {
                    log!("dns forward: {error}");
                    return;
                }
            },
        };
        self.send_back(resolver, client, &reply);
    }

    async fn udp_session(
        self: Arc<Self>,
        client: SocketAddrV4,
        destination: SocketAddrV4,
        mut rx: mpsc::Receiver<Vec<u8>>,
    ) {
        let (held, sniffed) = sniff_quic(&mut rx).await;
        let mut decision = self.decide(destination, sniffed);
        let mut association = None;
        if decision.route == Route::Vpn {
            match self.outbound.vpn_udp().await {
                Ok(opened) => association = Some(opened),
                Err(error) => decision.route = self.fallback(&decision, destination, &error),
            }
        }
        log!("udp {destination} {}", decision.describe());
        let result = match (decision.route, association) {
            (Route::Vpn, Some(association)) => {
                let target = Self::vpn_target(&decision, destination);
                self.relay_vpn(association, &target, client, destination, held, &mut rx)
                    .await
            }
            (Route::Direct, _) => {
                self.relay_direct(&decision, client, destination, held, &mut rx)
                    .await
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            log!("udp {destination}: {error}");
        }
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(client, destination));
    }

    async fn relay_direct(
        &self,
        decision: &Decision,
        client: SocketAddrV4,
        destination: SocketAddrV4,
        held: Vec<Vec<u8>>,
        rx: &mut mpsc::Receiver<Vec<u8>>,
    ) -> io::Result<()> {
        let address = self.direct_address(decision, destination).await?;
        let socket = self.outbound.direct_udp().await?;
        socket.connect(address).await?;
        for datagram in held {
            socket.send(&datagram).await?;
        }
        let mut buf = vec![0; 64 * 1024];
        loop {
            tokio::select! {
                datagram = rx.recv() => match datagram {
                    Some(datagram) => { socket.send(&datagram).await?; }
                    None => return Ok(()),
                },
                received = socket.recv(&mut buf) => {
                    let len = received?;
                    self.send_back(destination, client, &buf[..len]);
                }
                () = sleep(UDP_IDLE) => return Ok(()),
            }
        }
    }

    async fn relay_vpn(
        &self,
        (mut control, relay): (tokio::net::TcpStream, SocketAddr),
        target: &Target,
        client: SocketAddrV4,
        destination: SocketAddrV4,
        held: Vec<Vec<u8>>,
        rx: &mut mpsc::Receiver<Vec<u8>>,
    ) -> io::Result<()> {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        socket.connect(relay).await?;
        let mut header = vec![0, 0, 0];
        header.extend(socks_address(target));
        let wrap = |datagram: &[u8]| [header.as_slice(), datagram].concat();
        for datagram in held {
            socket.send(&wrap(&datagram)).await?;
        }
        let mut buf = vec![0; 64 * 1024];
        let mut control_buf = [0; 64];
        loop {
            tokio::select! {
                datagram = rx.recv() => match datagram {
                    Some(datagram) => { socket.send(&wrap(&datagram)).await?; }
                    None => return Ok(()),
                },
                received = socket.recv(&mut buf) => {
                    let len = received?;
                    if let Some(payload) = strip_socks_udp_header(&buf[..len]) {
                        self.send_back(destination, client, payload);
                    }
                }
                closed = control.read(&mut control_buf) => {
                    if matches!(closed, Ok(0) | Err(_)) {
                        return Ok(());
                    }
                }
                () = sleep(UDP_IDLE) => return Ok(()),
            }
        }
    }

    /// Writes a datagram to the TUN's client, as if `from` had sent it.
    fn send_back(&self, from: SocketAddrV4, to: SocketAddrV4, payload: &[u8]) {
        if self.udp_out.try_send(udp::build(from, to, payload)).is_ok() {
            self.waker.wake();
        }
    }
}

/// Reads the client's first bytes until a name is found, the bytes cannot hold one, or
/// [`SNIFF_WAIT`] passes. Returns the bytes read, to be sent on first.
async fn sniff_stream(ends: &mut Ends) -> (Vec<u8>, Option<String>) {
    let deadline = Instant::now() + SNIFF_WAIT;
    let mut first = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(chunk)) = timeout(left, ends.recv()).await else {
            return (first, None);
        };
        first.extend_from_slice(&chunk);
        match sniff::stream(&first) {
            Sniff::Found(name) => return (first, Some(name)),
            Sniff::More if first.len() < STREAM_LIMIT => {}
            _ => return (first, None),
        }
    }
}

/// Holds a UDP flow's first datagrams while they may be a QUIC Initial still being gathered.
async fn sniff_quic(rx: &mut mpsc::Receiver<Vec<u8>>) -> (Vec<Vec<u8>>, Option<String>) {
    let mut held = Vec::new();
    let mut sniffer = QuicSniffer::default();
    let Some(datagram) = rx.recv().await else {
        return (held, None);
    };
    let mut result = sniffer.push(&datagram);
    held.push(datagram);
    while result == Sniff::More {
        let Ok(Some(datagram)) = timeout(QUIC_WAIT, rx.recv()).await else {
            break;
        };
        result = sniffer.push(&datagram);
        held.push(datagram);
    }
    match result {
        Sniff::Found(name) => (held, Some(name)),
        _ => (held, None),
    }
}

/// The payload of a SOCKS5 UDP relay datagram (RFC 1928, 7); `None` for a fragment or junk.
fn strip_socks_udp_header(datagram: &[u8]) -> Option<&[u8]> {
    if datagram.len() < 4 || datagram[2] != 0 {
        return None;
    }
    let address_len = match datagram[3] {
        1 => 4,
        3 => 1 + usize::from(*datagram.get(4)?),
        4 => 16,
        _ => return None,
    };
    datagram.get(4 + address_len + 2..)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_socks_udp_header_handles_each_address_kind() {
        let ipv4 = [0, 0, 0, 1, 1, 1, 1, 1, 0, 53, b'h', b'i'];
        let mut name = vec![0, 0, 0, 3, 3, b'a', b'.', b'b', 1, 187];
        name.extend_from_slice(b"hi");

        assert_eq!(strip_socks_udp_header(&ipv4), Some(&b"hi"[..]));
        assert_eq!(strip_socks_udp_header(&name), Some(&b"hi"[..]));
        assert_eq!(
            strip_socks_udp_header(&[0, 0, 1, 1, 0, 0, 0, 0, 0, 0]),
            None
        );
    }
}

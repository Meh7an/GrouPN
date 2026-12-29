//! Decision 9's router: each flow from the TUN goes through the exit or direct, by its domain
//! (FakeIP, or sniffed) and then its address; DNS on the TUN is answered here.

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use overlay_core::{Route, is_private};
use shared::{AppId, ProfileId, Protocol, peer_names::PeerNames};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until, timeout},
};
use tracing::{debug, info, warn};

use crate::{
    app_paths::{Paths, Toward},
    direct,
    dns::{self, Answer, Query},
    exit::{DatagramReceiver, DatagramSender, Exit},
    exits::Exits,
    fakeip::FakePool,
    lock,
    net::Target,
    owner::{self, FlowKey},
    packet::{self, Datagram},
    platform::{Platform, Wake},
    router::{Event, Limits},
    sniff::{self, QuicSniffer, STREAM_LIMIT, Sniff},
    stack::{Dispatch, flow::Ends},
    table::{Flow, Flows, Owner, Subject, Table},
};

/// How long a TCP flow waits for its client's first bytes before it is routed on its address.
const SNIFF_WAIT: Duration = Duration::from_millis(300);
/// How long a UDP flow waits for more client Initials while its QUIC SNI is incomplete.
const QUIC_WAIT: Duration = Duration::from_millis(150);
pub const UDP_IDLE: Duration = Duration::from_secs(60);
/// How long a UDP flow must have been quiet before a new one may take its place. Busy flows that took
/// each other's places would each dial anew, without end.
pub const UDP_QUIET: Duration = Duration::from_secs(1);
const DNS_PORT: u16 = 53;
/// How long a DNS client may keep a TCP connection without asking.
const DNS_IDLE: Duration = Duration::from_secs(10);
const MAX_DATAGRAM: usize = 64 * 1024;

/// The router's side of one open TUN.
pub struct Link {
    /// Whole IP packets for the stack thread to write.
    pub packets: mpsc::Sender<Vec<u8>>,
    pub waker: Arc<dyn Wake>,
    pub mtu: usize,
    /// The stack's address on the TUN, where the router's resolver answers.
    pub resolver: Ipv4Addr,
    pub prefix_len: u8,
    pub limits: Limits,
}

impl Link {
    /// Writes a packet to the TUN's client; one longer than the MTU is dropped, as a link would.
    fn write(&self, packet: Option<Vec<u8>>) {
        let Some(packet) = packet.filter(|packet| packet.len() <= self.mtu) else {
            return;
        };
        if self.packets.try_send(packet).is_ok() {
            self.waker.wake();
        }
    }

    /// Writes a datagram to the TUN's client, as if `from` had sent it.
    fn datagram(&self, from: SocketAddr, to: SocketAddr, payload: &[u8]) {
        self.write(packet::build(from, to, payload));
    }

    /// Whether `address` is on the TUN's own subnet, where only the resolver answers.
    fn is_own(&self, address: Ipv4Addr) -> bool {
        let host_bits = 32 - u32::from(self.prefix_len);
        (u32::from(address) ^ u32::from(self.resolver)) >> host_bits == 0
    }
}

/// What the router counts but does not report.
#[derive(Debug, Default)]
pub struct Counters {
    /// Datagrams longer than the exit carries.
    pub oversized: AtomicU64,
    /// UDP flows dropped for newer ones.
    pub evicted: AtomicU64,
}

#[derive(Debug)]
struct Session {
    id: u64,
    queue: mpsc::Sender<Vec<u8>>,
    activity: Arc<Activity>,
}

/// When a UDP flow last carried anything, in milliseconds since it began.
#[derive(Debug)]
struct Activity {
    began: Instant,
    last: AtomicU64,
}

impl Activity {
    fn new() -> Self {
        Self {
            began: Instant::now(),
            last: AtomicU64::new(0),
        }
    }

    fn touch(&self) {
        let since = self.began.elapsed().as_millis() as u64;
        self.last.store(since, Ordering::Relaxed);
    }

    fn at(&self) -> Instant {
        self.began + Duration::from_millis(self.last.load(Ordering::Relaxed))
    }

    /// Ends once nothing has happened for [`UDP_IDLE`].
    async fn idle(&self) {
        loop {
            let until = self.at() + UDP_IDLE;
            if Instant::now() >= until {
                return;
            }
            sleep_until(until).await;
        }
    }
}

type SessionKey = (SocketAddrV4, SocketAddrV4);

/// The router's state across TUNs.
pub struct Core<P, E: Exit> {
    pub platform: P,
    pub exits: Exits<E>,
    pub flows: Arc<Flows>,
    pub counters: Counters,
    /// The adapters that applications with an exception leave by.
    pub paths: Paths,
    events: mpsc::Sender<Event>,
    pool: Mutex<FakePool>,
    names: Mutex<PeerNames>,
    sessions: Mutex<HashMap<SessionKey, Session>>,
    next_session: AtomicU64,
    /// Whether the last pinned socket could not be bound to WireGuard, so that a run of such
    /// failures is warned about once.
    pin_unbound: AtomicBool,
    /// Whether the last direct dial failed, so that a run of failures is warned about once.
    direct_failing: AtomicBool,
}

impl<P, E: Exit> std::fmt::Debug for Core<P, E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("flows", &self.flows)
            .finish_non_exhaustive()
    }
}

/// The stack's view of the router, for one open TUN.
pub struct Dispatcher<P, E: Exit> {
    pub core: Arc<Core<P, E>>,
    pub link: Arc<Link>,
    pub runtime: tokio::runtime::Handle,
}

impl<P: Platform, E: Exit> Dispatcher<P, E> {
    /// Whether port 53 at `target` is the router's to answer: not a pinned service's own.
    fn is_dns(&self, table: &Table, protocol: Protocol, target: SocketAddr) -> bool {
        target.port() == DNS_PORT
            && (table.captures_all() || target.ip() == self.link.resolver)
            && !table.is_pinned(protocol, target)
    }

    fn datagram(&self, table: &Table, datagram: &Datagram<'_>) {
        let (source, destination) = (datagram.source, datagram.destination);
        if self.is_dns(table, Protocol::Udp, destination) {
            let core = Arc::clone(&self.core);
            let link = Arc::clone(&self.link);
            let query = datagram.payload.to_vec();
            self.runtime.spawn(async move {
                if let Some(reply) = core.answer(&query, false).await {
                    link.datagram(destination, source, &reply);
                }
            });
            return;
        }
        let (SocketAddr::V4(source), SocketAddr::V4(destination)) = (source, destination) else {
            return;
        };
        let key = (source, destination);
        let opened = self.core.enqueue(&self.link.limits, key, datagram.payload);
        let Some((id, queue, activity)) = opened else {
            return;
        };
        let core = Arc::clone(&self.core);
        let link = Arc::clone(&self.link);
        self.runtime.spawn(async move {
            core.udp(&link, key, queue, &activity).await;
            core.forget(key, id);
        });
    }
}

impl<P: Platform, E: Exit> Dispatch for Dispatcher<P, E> {
    fn tcp(&self, client: SocketAddr, target: SocketAddr, ends: Ends) {
        let Some(table) = self.core.flows.table() else {
            return ends.refuse();
        };
        let core = Arc::clone(&self.core);
        if self.is_dns(&table, Protocol::Tcp, target) {
            self.runtime
                .spawn(async move { core.serve_dns(ends).await });
            return;
        }
        match (client, target) {
            (SocketAddr::V4(client), SocketAddr::V4(target)) if !self.link.is_own(*target.ip()) => {
                self.runtime
                    .spawn(async move { core.tcp(client, target, ends).await });
            }
            _ => ends.refuse(),
        }
    }

    fn packet(&self, packet: &[u8]) -> bool {
        let Some(table) = self.core.flows.table() else {
            return true;
        };
        match packet::version(packet) {
            Some(4) if packet::is_udp_v4(packet) => {
                if let Some(datagram) = packet::parse(packet)
                    && !is_noise(&self.link, &datagram)
                {
                    self.datagram(&table, &datagram);
                }
                true
            }
            Some(4) => false,
            Some(6) => {
                // The method is IPv4 only, so everything but DNS is refused at once.
                if table.captures_all() && packet::is_tcp_v6_to(packet, DNS_PORT) {
                    return false;
                }
                match packet::parse(packet) {
                    Some(datagram) if self.is_dns(&table, Protocol::Udp, datagram.destination) => {
                        self.datagram(&table, &datagram);
                    }
                    _ => self.link.write(packet::reject_v6(packet)),
                }
                true
            }
            _ => true,
        }
    }

    fn has_room(&self) -> bool {
        self.core.platform.has_room()
    }
}

/// Datagrams nobody asked the router for: macOS sends mDNS and other link-local multicast out of
/// every interface, the TUN too; Windows sends NetBIOS to the TUN subnet's broadcast address.
fn is_noise(link: &Link, datagram: &Datagram<'_>) -> bool {
    let SocketAddr::V4(destination) = datagram.destination else {
        return true;
    };
    let ip = *destination.ip();
    let to_resolver = ip == link.resolver && destination.port() == DNS_PORT;
    ip.is_multicast() || ip.is_broadcast() || (link.is_own(ip) && !to_resolver)
}

impl<P: Platform, E: Exit> Core<P, E> {
    pub fn new(platform: P, exit: E, pool: FakePool, events: mpsc::Sender<Event>) -> Self {
        Self {
            platform,
            exits: Exits::new(exit),
            flows: Arc::default(),
            counters: Counters::default(),
            paths: Paths::default(),
            events,
            pool: Mutex::new(pool),
            names: Mutex::default(),
            sessions: Mutex::default(),
            next_session: AtomicU64::new(0),
            pin_unbound: AtomicBool::new(false),
            direct_failing: AtomicBool::new(false),
        }
    }

    /// Answers for the peers in `names` from now on.
    pub fn set_names(&self, names: PeerNames) {
        *lock(&self.names) = names;
    }

    /// Ends every flow.
    pub fn close(&self) {
        self.flows.close();
        lock(&self.sessions).clear();
    }

    /// The flow as rules see it, from the socket at `client`; `None` for a FakeIP that stands
    /// for no name any more.
    async fn subject(
        &self,
        protocol: Protocol,
        client: SocketAddrV4,
        destination: SocketAddrV4,
        sniffed: Option<String>,
    ) -> Option<Subject> {
        let (fake, domain) = {
            let pool = lock(&self.pool);
            let fake = pool.contains(*destination.ip());
            let domain = if fake {
                Some(pool.lookup(*destination.ip())?.to_owned())
            } else {
                sniffed
            };
            (fake, domain)
        };
        let key = FlowKey {
            protocol,
            local: client,
            remote: destination,
        };
        let owner = self.owner(&key).await;
        let to_internet = fake || !is_private(*destination.ip());
        Some(Subject {
            protocol,
            destination,
            domain,
            fake,
            owner: owner.app,
            exception: owner.exception.filter(|_| to_internet),
        })
    }

    /// The application a flow came from, found only while some application has a rule or an
    /// adapter exception, and never for a pinned address, which neither decides. A platform whose
    /// table lags behind the flow's first packet is asked again after a short wait, which only
    /// this flow sits out. An owner known by other names is reported by the one that has a rule,
    /// if any, and by the one that has an exception.
    async fn owner(&self, flow: &FlowKey) -> Owner {
        let named = self
            .flows
            .table()
            .is_some_and(|table| table.names_apps() && !table.is_pinned_address(*flow.remote.ip()));
        if !named {
            return Owner::default();
        }
        let owners = self.platform.owners();
        let Some(owner) = owner::resolve(owners, flow).await else {
            return Owner::default();
        };
        let aliases = owners.aliases(&owner);
        match self.flows.table() {
            Some(table) => table.claim(&owner, &aliases),
            None => Owner {
                app: Some(owner),
                exception: None,
            },
        }
    }

    /// The adapters to dial `flow` by, one after another: each one its application prefers, then
    /// the device-wide path. The caller dials by [`Tries::adapter`] and hands the outcome to
    /// [`settle`](Self::settle) until that gives a result.
    fn tries(&self, flow: &Flow, toward: Toward) -> Tries {
        let preferred = match &flow.subject.exception {
            Some(app) => self.paths.candidates(app, toward),
            None => Vec::new(),
        };
        let mut left = preferred.into_iter();
        Tries {
            toward,
            adapter: left.next(),
            left,
            failed: Vec::new(),
        }
    }

    /// Takes the outcome of a dial by [`Tries::adapter`]: the flow's result, or `None` when the
    /// caller must dial by the next one. The adapters that failed before one that worked are
    /// passed over for a while; when none works, the target is at fault and nothing is. A target
    /// that refuses a direct connection was reached, so no other path is tried. `proves` says
    /// whether an opened connection shows that its path carries traffic, which a UDP socket does
    /// not.
    fn settle<T>(
        &self,
        flow: &Flow,
        tries: &mut Tries,
        proves: bool,
        dialed: io::Result<T>,
    ) -> Option<io::Result<T>> {
        let toward = tries.toward;
        let (Some(app), Some(adapter)) = (&flow.subject.exception, tries.adapter) else {
            if let (Some(app), Ok(_)) = (&flow.subject.exception, &dialed) {
                self.pass_over(app, tries);
            }
            return Some(dialed);
        };
        match dialed {
            Ok(opened) if flow.leaves_by(adapter) => {
                if proves && self.paths.worked(app, adapter, toward) {
                    self.report_paths();
                }
                self.pass_over(app, tries);
                return Some(Ok(opened));
            }
            Ok(_) => debug!(adapter, "a preferred adapter was lost while it was dialed"),
            // Lost, not dead: it is no candidate until it is back.
            Err(error) if error.kind() == io::ErrorKind::NetworkDown => {
                debug!(%error, adapter, flow = %describe(flow), "a preferred adapter was lost");
            }
            Err(error)
                if toward == Toward::Direct && error.kind() == io::ErrorKind::ConnectionRefused =>
            {
                return Some(Err(error));
            }
            // Its network answers but does not know the name, which another one may.
            Err(error) if toward == Toward::Direct && error.kind() == io::ErrorKind::NotFound => {
                debug!(%error, adapter, flow = %describe(flow), "a preferred adapter knows no name");
            }
            Err(error) => {
                debug!(%error, adapter, flow = %describe(flow), "a preferred adapter failed");
                tries.failed.push(adapter);
            }
        }
        tries.adapter = tries.left.next();
        None
    }

    fn pass_over(&self, app: &AppId, tries: &Tries) {
        if self.paths.failed(app, &tries.failed, tries.toward) {
            info!(
                adapters = ?tries.failed,
                toward = ?tries.toward,
                "passing adapters over for an application"
            );
            self.report_paths();
        }
    }

    /// Runs `dial`, which goes by `adapter`, and gives it up with `NetworkDown` as soon as that
    /// adapter cannot carry traffic.
    async fn unless_lost<T>(
        &self,
        adapter: Option<u32>,
        dial: impl Future<Output = io::Result<T>>,
    ) -> io::Result<T> {
        let Some(adapter) = adapter else {
            return dial.await;
        };
        tokio::select! {
            dialed = dial => dialed,
            () = self.flows.lost(adapter) => Err(io::ErrorKind::NetworkDown.into()),
        }
    }

    /// Has the agent read the adapters passed over again.
    fn report_paths(&self) {
        let _ = self.events.try_send(Event::AppPathsChanged);
    }

    /// Dials a TCP flow's target through `profile`'s exit.
    async fn hub_tcp(&self, flow: &Flow, profile: ProfileId) -> io::Result<E::Stream> {
        let way = self.exits.way(profile).ok_or_else(no_exit)?;
        let target = vpn_target(&flow.subject);
        let mut tries = self.tries(flow, Toward::Hub(profile));
        loop {
            let exit = leaving_by(&way.exit, tries.adapter);
            let dial = exit.connect_tcp(&target);
            let dialed = self.unless_lost(tries.adapter, dial).await;
            if let Some(result) = self.settle(flow, &mut tries, true, dialed) {
                return result;
            }
        }
    }

    /// As [`hub_tcp`](Self::hub_tcp), for a UDP flow.
    async fn hub_udp(
        &self,
        flow: &Flow,
        profile: ProfileId,
    ) -> io::Result<(E::Sender, E::Receiver)> {
        let way = self.exits.way(profile).ok_or_else(no_exit)?;
        let target = vpn_target(&flow.subject);
        let mut tries = self.tries(flow, Toward::Hub(profile));
        loop {
            let exit = leaving_by(&way.exit, tries.adapter);
            let dial = exit.connect_udp(&target);
            let dialed = self.unless_lost(tries.adapter, dial).await;
            if let Some(result) = self.settle(flow, &mut tries, true, dialed) {
                return result;
            }
        }
    }

    /// Dials a TCP flow's target direct.
    async fn direct_tcp(&self, flow: &Flow) -> io::Result<tokio::net::TcpStream> {
        let mut tries = self.tries(flow, Toward::Direct);
        loop {
            let adapter = tries.adapter;
            let dial = async {
                let address = self.direct_address(&flow.subject, adapter).await?;
                direct::tcp(&self.platform, adapter, address.into()).await
            };
            let dialed = self.unless_lost(adapter, dial).await;
            if let Some(result) = self.settle(flow, &mut tries, true, dialed) {
                return result;
            }
        }
    }

    /// Opens a UDP flow's socket to its target.
    async fn direct_udp(&self, flow: &Flow) -> io::Result<tokio::net::UdpSocket> {
        let mut tries = self.tries(flow, Toward::Direct);
        loop {
            let adapter = tries.adapter;
            let open = async {
                let address = self.direct_address(&flow.subject, adapter).await?;
                direct::udp(&self.platform, adapter, address.into()).await
            };
            let opened = self.unless_lost(adapter, open).await;
            if let Some(result) = self.settle(flow, &mut tries, false, opened) {
                return result;
            }
        }
    }

    async fn tcp(&self, client: SocketAddrV4, destination: SocketAddrV4, mut ends: Ends) {
        let fake = lock(&self.pool).contains(*destination.ip());
        // A pinned address is decided by the address alone, so its first bytes are not waited for.
        let pinned = self
            .flows
            .table()
            .is_some_and(|table| table.is_pinned_address(*destination.ip()));
        let (first, sniffed) = if fake || pinned {
            (Vec::new(), None)
        } else {
            sniff_stream(&mut ends).await
        };
        let flow = self
            .subject(Protocol::Tcp, client, destination, sniffed)
            .await
            .and_then(|subject| self.flows.start(subject));
        let Some((mut flow, ended)) = flow else {
            return ends.refuse();
        };
        let resetter = ends.resetter();
        let moved = async {
            let _ = ended.await;
            // While the flow is still held, or the stack could close it first.
            resetter.reset();
        };
        tokio::select! {
            biased;
            () = moved => debug!(%destination, "a new plan moved the flow"),
            () = self.carry(&mut flow, ends, first) => {}
        }
    }

    async fn carry(&self, flow: &mut Flow, ends: Ends, first: Vec<u8>) {
        while let Route::Vpn(profile) = flow.route {
            match self.hub_tcp(flow, profile).await {
                Ok(stream) => {
                    debug!(flow = %describe(flow), "tcp");
                    if let Err(error) = ends.carry(stream, first).await {
                        debug!(%error, flow = %describe(flow), "a flow through the exit ended");
                    }
                    return;
                }
                Err(error) => {
                    flow.fall_back();
                    warn!(%error, flow = %describe(flow), "a dial through the exit failed");
                }
            }
        }
        debug!(flow = %describe(flow), "tcp");
        let dialed = match flow.route {
            Route::Direct => self.direct_tcp(flow).await,
            Route::Pinned => self.pinned_tcp(flow.subject.destination).await,
            Route::Vpn(_) | Route::Refuse => return ends.refuse(),
        };
        let direct = flow.route == Route::Direct;
        match dialed {
            Ok(stream) => {
                if direct {
                    self.direct_failing.store(false, Ordering::Relaxed);
                }
                if let Err(error) = ends.carry(stream, first).await {
                    debug!(%error, flow = %describe(flow), "a direct flow ended");
                }
            }
            Err(error) if direct && !self.direct_failing.swap(true, Ordering::Relaxed) => {
                warn!(%error, flow = %describe(flow), "a direct dial failed");
                ends.refuse();
            }
            Err(error) => {
                debug!(%error, flow = %describe(flow), "a direct dial failed");
                ends.refuse();
            }
        }
    }

    /// Dials a pinned service on a socket kept on the WireGuard interface.
    async fn pinned_tcp(&self, destination: SocketAddrV4) -> io::Result<tokio::net::TcpStream> {
        let bound = direct::overlay_tcp(&self.platform, destination);
        let socket = self.bound(bound, destination)?;
        direct::connect_tcp(socket, destination.into()).await
    }

    /// Passes a pinned socket on, and reports the first of a run of failures to bind it.
    fn bound(
        &self,
        socket: io::Result<socket2::Socket>,
        destination: SocketAddrV4,
    ) -> io::Result<socket2::Socket> {
        match &socket {
            Ok(_) => self.pin_unbound.store(false, Ordering::Relaxed),
            Err(error) if self.pin_unbound.swap(true, Ordering::Relaxed) => {
                debug!(%error, %destination, "a pinned flow could not be bound to WireGuard");
            }
            Err(error) => {
                warn!(%error, %destination, "a pinned flow could not be bound to WireGuard");
            }
        }
        socket
    }

    /// The real address of a flow sent direct by `adapter`, or on the device-wide path; a FakeIP
    /// flow's name is resolved here, on the same path.
    async fn direct_address(
        &self,
        subject: &Subject,
        adapter: Option<u32>,
    ) -> io::Result<SocketAddrV4> {
        match (&subject.domain, subject.fake) {
            (Some(name), true) => {
                let address = direct::resolve(&self.platform, adapter, name).await?;
                Ok(SocketAddrV4::new(address, subject.destination.port()))
            }
            _ => Ok(subject.destination),
        }
    }

    /// Answers one DNS query; `None` for what is not one.
    async fn answer(&self, query: &[u8], over_tcp: bool) -> Option<Vec<u8>> {
        let parsed = Query::parse(query)?;
        // Before every rule and resolver: a peer's name is never asked of anyone else, whether or
        // not a peer has it.
        let peer = lock(&self.names).lookup(parsed.name());
        if let Some(answer) = peer {
            return parsed.peer_reply(answer);
        }
        let table = self.flows.table()?;
        let list = table.list(parsed.name());
        let reply = match parsed.answer(list, &self.pool, table.captures_all()) {
            Answer::Reply(reply) => Some(reply),
            Answer::Upstream => {
                let mut failed = Vec::new();
                let mut route = table.query_route(parsed.name(), &failed);
                let mut reply = None;
                while let Route::Vpn(profile) = route {
                    reply = self.through_exit(profile, &parsed, query).await;
                    if reply.is_some() {
                        break;
                    }
                    failed.push(profile);
                    route = table.query_route(parsed.name(), &failed);
                }
                if reply.is_none() && route == Route::Direct {
                    let forwarded = direct::forward(&self.platform, None, query, over_tcp).await;
                    reply = forwarded
                        .inspect_err(|error| debug!(%error, "a resolver did not answer"))
                        .ok();
                }
                reply.or_else(|| parsed.server_failure())
            }
        }?;
        Some(if over_tcp {
            reply
        } else {
            parsed.fit_udp(reply)
        })
    }

    async fn through_exit(
        &self,
        profile: ProfileId,
        parsed: &Query<'_>,
        query: &[u8],
    ) -> Option<Vec<u8>> {
        let way = self.exits.way(profile)?;
        match way.doh.query(query).await {
            Ok(reply) if parsed.is_answered_by(&reply) => Some(reply),
            Ok(_) => None,
            Err(error) => {
                debug!(%error, "DNS through the exit failed");
                None
            }
        }
    }

    /// Answers a DNS client's queries on one TCP connection, in order.
    async fn serve_dns(&self, mut ends: Ends) {
        let mut buffer = Vec::new();
        while let Ok(Some(chunk)) = timeout(DNS_IDLE, ends.recv()).await {
            buffer.extend_from_slice(&chunk);
            while let Some(query) = take_message(&mut buffer) {
                let reply = self.answer(&query, true).await;
                let Some(Ok(message)) = reply.map(|reply| dns::frame(&reply)) else {
                    return ends.refuse();
                };
                if !ends.send(message).await {
                    return;
                }
            }
        }
    }

    /// Queues a datagram on its flow. A new flow's id, queue and activity come back for its task.
    /// Where there is no room for one more, it takes the place of the one quiet for longest, or is
    /// dropped while all of them are busy.
    fn enqueue(
        &self,
        limits: &Limits,
        key: SessionKey,
        payload: &[u8],
    ) -> Option<(u64, mpsc::Receiver<Vec<u8>>, Arc<Activity>)> {
        let mut sessions = lock(&self.sessions);
        if let Some(session) = sessions.get(&key) {
            // A full queue drops the datagram, as a congested link would.
            let _ = session.queue.try_send(payload.to_vec());
            return None;
        }
        if sessions.len() >= limits.max_udp_flows || !self.platform.has_room() {
            let oldest = sessions
                .iter()
                .min_by_key(|(_, session)| session.activity.at())
                .filter(|(_, session)| session.activity.at().elapsed() >= UDP_QUIET)
                .map(|(key, _)| *key)?;
            sessions.remove(&oldest);
            self.counters.evicted.fetch_add(1, Ordering::Relaxed);
        }
        let (queue, received) = mpsc::channel(limits.udp_queue);
        let _ = queue.try_send(payload.to_vec());
        let id = self.next_session.fetch_add(1, Ordering::Relaxed);
        let activity = Arc::new(Activity::new());
        sessions.insert(
            key,
            Session {
                id,
                queue,
                activity: Arc::clone(&activity),
            },
        );
        Some((id, received, activity))
    }

    fn forget(&self, key: SessionKey, id: u64) {
        let mut sessions = lock(&self.sessions);
        if sessions.get(&key).is_some_and(|session| session.id == id) {
            sessions.remove(&key);
        }
    }

    async fn udp(
        &self,
        link: &Link,
        (client, destination): SessionKey,
        mut queue: mpsc::Receiver<Vec<u8>>,
        activity: &Activity,
    ) {
        let (held, sniffed) = sniff_quic(&mut queue).await;
        let refuse = || {
            let first = held.first().map_or(&[][..], Vec::as_slice);
            link.write(packet::port_unreachable(
                client.into(),
                destination.into(),
                first,
            ));
        };
        let flow = self
            .subject(Protocol::Udp, client, destination, sniffed)
            .await
            .and_then(|subject| self.flows.start(subject));
        let Some((mut flow, ended)) = flow else {
            return refuse();
        };
        let carry = async {
            let opened = self.open_udp(&mut flow).await;
            debug!(flow = %describe(&flow), "udp");
            let back = |payload: &[u8]| {
                activity.touch();
                link.datagram(destination.into(), client.into(), payload);
            };
            match opened {
                Ok(Some(Way::Vpn(sender, receiver))) => {
                    self.relay_vpn(sender, receiver, &held, &mut queue, activity, back)
                        .await
                }
                Ok(Some(Way::Direct(socket))) => {
                    relay_direct(&socket, &held, &mut queue, activity, back).await
                }
                Ok(None) => {
                    refuse();
                    Ok(())
                }
                Err(error) => {
                    refuse();
                    Err(error)
                }
            }
        };
        tokio::select! {
            _ = ended => {}
            () = activity.idle() => {}
            result = carry => {
                if let Err(error) = result {
                    debug!(%error, %destination, "a UDP flow ended");
                }
            }
        }
    }

    /// Opens the flow's way out; `None` when it is refused.
    async fn open_udp(&self, flow: &mut Flow) -> io::Result<Option<Way<E>>> {
        while let Route::Vpn(profile) = flow.route {
            match self.hub_udp(flow, profile).await {
                Ok((sender, receiver)) => return Ok(Some(Way::Vpn(sender, receiver))),
                Err(error) => {
                    flow.fall_back();
                    warn!(%error, flow = %describe(flow), "a dial through the exit failed");
                }
            }
        }
        match flow.route {
            Route::Direct => {
                let socket = self.direct_udp(flow).await?;
                Ok(Some(Way::Direct(socket)))
            }
            Route::Pinned => {
                let destination = flow.subject.destination;
                let bound = direct::overlay_udp(&self.platform, destination);
                let socket = self.bound(bound, destination)?;
                let socket = direct::connect_udp(socket, destination.into()).await?;
                Ok(Some(Way::Direct(socket)))
            }
            Route::Vpn(_) | Route::Refuse => Ok(None),
        }
    }

    async fn relay_vpn(
        &self,
        mut sender: E::Sender,
        mut receiver: E::Receiver,
        held: &[Vec<u8>],
        queue: &mut mpsc::Receiver<Vec<u8>>,
        activity: &Activity,
        back: impl Fn(&[u8]),
    ) -> io::Result<()> {
        let fits = |datagram: &[u8]| {
            let fits = datagram.len() <= E::MAX_DATAGRAM;
            if !fits {
                self.counters.oversized.fetch_add(1, Ordering::Relaxed);
            }
            fits
        };
        // Each direction is one future for the whole flow: neither half may be cut off mid-frame.
        let upload = async {
            for datagram in held.iter().filter(|datagram| fits(datagram)) {
                sender.send(datagram).await?;
            }
            while let Some(datagram) = queue.recv().await {
                activity.touch();
                if fits(&datagram) {
                    sender.send(&datagram).await?;
                }
            }
            Ok(())
        };
        let download = async {
            let mut buffer = vec![0; MAX_DATAGRAM];
            while let Some(len) = receiver.recv(&mut buffer).await? {
                back(&buffer[..len]);
            }
            Ok(())
        };
        tokio::select! {
            result = upload => result,
            result = download => result,
        }
    }
}

/// The adapters a flow is dialed by, one after another.
struct Tries {
    toward: Toward,
    /// The one to dial by now; `None` is the device-wide path, which is tried last.
    adapter: Option<u32>,
    left: std::vec::IntoIter<u32>,
    /// Those a dial failed through.
    failed: Vec<u32>,
}

/// A UDP flow's way out.
enum Way<E: Exit> {
    Vpn(E::Sender, E::Receiver),
    Direct(tokio::net::UdpSocket),
}

async fn relay_direct(
    socket: &tokio::net::UdpSocket,
    held: &[Vec<u8>],
    queue: &mut mpsc::Receiver<Vec<u8>>,
    activity: &Activity,
    back: impl Fn(&[u8]),
) -> io::Result<()> {
    for datagram in held {
        socket.send(datagram).await?;
    }
    let mut buffer = vec![0; MAX_DATAGRAM];
    loop {
        tokio::select! {
            datagram = queue.recv() => match datagram {
                Some(datagram) => {
                    activity.touch();
                    socket.send(&datagram).await?;
                }
                None => return Ok(()),
            },
            received = socket.recv(&mut buffer) => back(&buffer[..received?]),
        }
    }
}

/// `exit` with its dials kept on `adapter`, or as it is for the device-wide path.
fn leaving_by<E: Exit>(exit: &E, adapter: Option<u32>) -> E {
    adapter.map_or_else(|| exit.clone(), |adapter| exit.through(adapter))
}

/// Why a flow for a profile with no exit was not dialed: its exit counts as down.
fn no_exit() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "the profile has no exit")
}

/// The target as the exit gets it: a FakeIP flow is sent by name.
fn vpn_target(subject: &Subject) -> Target {
    match (&subject.domain, subject.fake) {
        (Some(name), true) => Target::Name(name.clone(), subject.destination.port()),
        _ => Target::Address(subject.destination),
    }
}

fn describe(flow: &Flow) -> String {
    let subject = &flow.subject;
    let name = match (&subject.domain, subject.fake) {
        (Some(name), true) => format!("{name} (fakeip)"),
        (Some(name), false) => format!("{name} (sniffed)"),
        (None, _) => "-".to_owned(),
    };
    format!("{} {name} -> {}", subject.destination, flow.route)
}

/// Takes the first whole length-prefixed DNS message off `buffer`.
fn take_message(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let len = buffer.first_chunk::<2>()?;
    let end = 2 + usize::from(u16::from_be_bytes(*len));
    if buffer.len() < end {
        return None;
    }
    let rest = buffer.split_off(end);
    let mut message = std::mem::replace(buffer, rest);
    message.drain(..2);
    Some(message)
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
async fn sniff_quic(queue: &mut mpsc::Receiver<Vec<u8>>) -> (Vec<Vec<u8>>, Option<String>) {
    let mut held = Vec::new();
    let mut sniffer = QuicSniffer::default();
    let Some(datagram) = queue.recv().await else {
        return (held, None);
    };
    let mut result = sniffer.push(&datagram);
    held.push(datagram);
    while result == Sniff::More {
        let Ok(Some(datagram)) = timeout(QUIC_WAIT, queue.recv()).await else {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_take_message_waits_for_the_whole_message() {
        let mut buffer = vec![0, 3, b'a', b'b'];
        assert_eq!(take_message(&mut buffer), None);
        buffer.extend_from_slice(&[b'c', 0, 1]);

        assert_eq!(take_message(&mut buffer), Some(b"abc".to_vec()));
        assert_eq!(take_message(&mut buffer), None);
        assert_eq!(buffer, [0, 1]);
    }
}

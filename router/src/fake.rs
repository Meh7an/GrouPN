//! An in-memory TUN with the OS's side of it, a platform that records what it is asked, and an
//! exit that answers for itself.

use std::{
    collections::{HashMap, VecDeque},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use shared::{AppId, ProfileId, Protocol, WgPublicKey};
use simple_dns::TYPE;
use smoltcp::{
    iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet},
    socket::tcp,
    wire::{HardwareAddress, IpAddress, IpCidr},
};
use socket2::{Domain, Socket};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex},
    sync::{mpsc, watch},
};

use crate::{
    dns,
    exit::{DatagramReceiver, DatagramSender, Exit},
    net::Target,
    owner::{FlowKey, FlowOwners, Lookup},
    packet,
    platform::{
        Device, NetworkConfig, PacketIo, PeerNaming, PhysicalPath, Platform, TunConfig, Wake,
    },
    router::{Limits, TUN},
    stack::device::QueueDevice,
};

pub const TCP_BUFFER: usize = 256 * 1024;
const CLIENT_PORT: u16 = 49152;
pub const STALL_LIMIT: Duration = Duration::from_secs(30);

/// One direction of an in-memory TUN.
#[derive(Debug, Default)]
pub struct Wire {
    state: Mutex<WireState>,
    ready: Condvar,
}

#[derive(Debug, Default)]
struct WireState {
    packets: VecDeque<Vec<u8>>,
    woken: bool,
    broken: bool,
}

impl Wire {
    pub fn push(&self, packet: Vec<u8>) {
        self.state.lock().unwrap().packets.push_back(packet);
        self.ready.notify_all();
    }

    pub fn pop(&self) -> Option<Vec<u8>> {
        self.state.lock().unwrap().packets.pop_front()
    }

    pub fn wake(&self) {
        self.state.lock().unwrap().woken = true;
        self.ready.notify_all();
    }

    /// Makes the stack's next read fail, as a TUN that disappears does.
    pub fn break_off(&self) {
        self.state.lock().unwrap().broken = true;
        self.wake();
    }

    pub fn wait(&self, timeout: Option<Duration>) {
        let mut state = self.state.lock().unwrap();
        while state.packets.is_empty() && !state.woken {
            match timeout {
                Some(timeout) => {
                    let (guard, result) = self.ready.wait_timeout(state, timeout).unwrap();
                    state = guard;
                    if result.timed_out() {
                        break;
                    }
                }
                None => state = self.ready.wait(state).unwrap(),
            }
        }
        state.woken = false;
    }
}

/// The stack's end of the in-memory TUN.
#[derive(Debug)]
pub struct MemoryTun {
    pub to_stack: Arc<Wire>,
    pub to_host: Arc<Wire>,
}

impl PacketIo for MemoryTun {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        if self.to_stack.state.lock().unwrap().broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let Some(packet) = self.to_stack.pop() else {
            return Ok(None);
        };
        if packet.len() > buf.len() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        buf[..packet.len()].copy_from_slice(&packet);
        Ok(Some(packet.len()))
    }

    fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        self.to_host.push(packet.to_vec());
        Ok(())
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.to_stack.wait(timeout);
        Ok(())
    }
}

impl Device for MemoryTun {
    fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(WireWaker(Arc::clone(&self.to_stack)))
    }
}

#[derive(Debug)]
pub struct WireWaker(pub Arc<Wire>);

impl Wake for WireWaker {
    fn wake(&self) {
        self.0.wake();
    }
}

/// The OS side of the TUN, played by a second smoltcp interface.
pub struct Host {
    device: QueueDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    to_stack: Arc<Wire>,
    to_host: Arc<Wire>,
    next_port: u16,
}

/// How a TCP exchange ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What came back before the target closed or enough had come.
    Data(Vec<u8>),
    Reset,
}

impl Host {
    pub fn new(to_stack: Arc<Wire>, to_host: Arc<Wire>, mtu: usize) -> Self {
        let mut device = QueueDevice::new(mtu, Limits::DESKTOP.spare_packets);
        let mut iface = Interface::new(
            IfaceConfig::new(HardwareAddress::Ip),
            &mut device,
            smoltcp::time::Instant::now(),
        );
        iface.update_ip_addrs(|addrs| {
            addrs
                .push(IpCidr::new(TUN.address.into(), TUN.prefix_len))
                .unwrap();
        });
        iface
            .routes_mut()
            .add_default_ipv4_route(TUN.resolver)
            .unwrap();
        Self {
            device,
            iface,
            sockets: SocketSet::new(Vec::new()),
            to_stack,
            to_host,
            next_port: CLIENT_PORT,
        }
    }

    /// The port the next TCP connection uses on the client side.
    pub fn next_client_port(&self) -> u16 {
        self.next_port
    }

    pub fn connect(&mut self, target: SocketAddrV4) -> SocketHandle {
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
            tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
        );
        let port = self.next_port;
        self.next_port += 1;
        socket
            .connect(
                self.iface.context(),
                (IpAddress::from(*target.ip()), target.port()),
                port,
            )
            .unwrap();
        self.sockets.add(socket)
    }

    pub fn socket(&mut self, handle: SocketHandle) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut::<tcp::Socket>(handle)
    }

    /// Delivers the stack's packets, runs the host, sends its packets, and waits briefly.
    pub fn step(&mut self) {
        while let Some(packet) = self.to_host.pop() {
            let mut buf = self.device.buffer();
            buf[..packet.len()].copy_from_slice(&packet);
            self.device.push_rx(buf, packet.len());
        }
        self.flush();
        let delay = self
            .iface
            .poll_delay(smoltcp::time::Instant::now(), &self.sockets)
            .map_or(Duration::from_millis(2), |delay| {
                Duration::from_micros(delay.total_micros()).min(Duration::from_millis(2))
            });
        self.to_host.wait(Some(delay));
    }

    pub fn flush(&mut self) {
        self.iface.poll(
            smoltcp::time::Instant::now(),
            &mut self.device,
            &mut self.sockets,
        );
        while let Some(packet) = self.device.pop_tx() {
            self.to_stack.push(packet.bytes().to_vec());
            self.device.recycle_packet(packet);
        }
    }

    /// Steps until `check` gives a value.
    pub fn until<T>(&mut self, mut check: impl FnMut(&mut Self) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(value) = check(self) {
                return value;
            }
            assert!(started.elapsed() < STALL_LIMIT, "stalled");
            self.step();
        }
    }

    /// Sends `request` to `target` over TCP and returns the first `want` bytes that come back.
    pub fn fetch(&mut self, target: SocketAddrV4, request: &[u8], want: usize) -> Outcome {
        let handle = self.connect(target);
        let outcome = self.exchange(handle, request, want);
        self.socket(handle).abort();
        self.step();
        outcome
    }

    /// As [`fetch`](Self::fetch), on a connection that stays open.
    pub fn exchange(&mut self, handle: SocketHandle, request: &[u8], want: usize) -> Outcome {
        let mut sent = 0;
        let mut received = Vec::new();
        self.until(|host| {
            let socket = host.socket(handle);
            if sent < request.len() && socket.can_send() {
                sent += socket.send_slice(&request[sent..]).unwrap();
            }
            receive_all(socket, &mut received);
            if received.len() >= want {
                return Some(Outcome::Data(std::mem::take(&mut received)));
            }
            match socket.state() {
                tcp::State::Closed => Some(Outcome::Reset),
                tcp::State::CloseWait => Some(Outcome::Data(std::mem::take(&mut received))),
                _ => None,
            }
        })
    }

    /// Whether the connection was reset within half a second.
    pub fn is_reset(&mut self, handle: SocketHandle) -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(500) {
            self.step();
            if self.socket(handle).state() == tcp::State::Closed {
                return true;
            }
        }
        false
    }

    /// Sends a whole packet into the TUN, as the OS routes it.
    pub fn send_packet(&self, packet: Vec<u8>) {
        self.to_stack.push(packet);
    }

    /// The next packet `pick` takes out of what the stack sends, within `limit`.
    pub fn packet<T>(
        &self,
        limit: Duration,
        mut pick: impl FnMut(&[u8]) -> Option<T>,
    ) -> Option<T> {
        let started = Instant::now();
        while started.elapsed() < limit {
            while let Some(packet) = self.to_host.pop() {
                if let Some(picked) = pick(&packet) {
                    return Some(picked);
                }
            }
            self.to_host.wait(Some(Duration::from_millis(5)));
        }
        None
    }

    /// Sends a datagram from `port` and returns the answer, or `None` when it was refused by ICMP.
    pub fn datagram(&self, port: u16, target: SocketAddrV4, payload: &[u8]) -> Option<Vec<u8>> {
        let client = SocketAddr::from((TUN.address, port));
        let target = SocketAddr::from(target);
        self.send_packet(packet::build(client, target, payload).unwrap());
        self.packet(STALL_LIMIT, |packet| {
            if let Some(datagram) = packet::parse(packet)
                && datagram.source == target
                && datagram.destination == client
            {
                return Some(Some(datagram.payload.to_vec()));
            }
            // ICMP, from the target.
            (packet.get(9) == Some(&1)).then_some(None)
        })
        .expect("an answer or a refusal came")
    }

    /// Asks the router's resolver over UDP.
    pub fn ask(&self, name: &str, qtype: TYPE) -> Vec<u8> {
        let resolver = SocketAddrV4::new(TUN.resolver, 53);
        self.datagram(5353, resolver, &dns::tests::query(name, qtype))
            .expect("the resolver answered")
    }

    /// The name's only address, from the router's resolver.
    pub fn address(&self, name: &str) -> Ipv4Addr {
        let addresses = dns::addresses(&self.ask(name, TYPE::A));
        assert_eq!(addresses.len(), 1, "{name}");
        addresses[0]
    }
}

pub fn receive_all(socket: &mut tcp::Socket, into: &mut Vec<u8>) {
    while socket.can_recv() {
        socket
            .recv(|data| {
                into.extend_from_slice(data);
                (data.len(), ())
            })
            .unwrap();
    }
}

/// What was asked of a [`FakePlatform`], in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    Sweep,
    /// A TUN handed over by an earlier run was taken over instead of swept.
    Kept,
    Open,
    Configure(NetworkConfig),
    Clear,
    /// The TUN closed while the router keeps running and opens it again.
    Reset,
    HandOver,
}

/// When [`FakeOwners`] asks again for a flow that is missing, as a table that lags would be.
const FAKE_RETRY_AT: [Duration; 4] = [
    Duration::from_millis(2),
    Duration::from_millis(10),
    Duration::from_millis(50),
    Duration::from_millis(250),
];

/// Owners that a test names by the client's port, in place of an OS table.
#[derive(Debug, Default)]
pub struct FakeOwners {
    known: Mutex<HashMap<(Protocol, u16), AppId>>,
    /// Flows that are missing from the table for this many more lookups.
    missing: Mutex<HashMap<(Protocol, u16), u32>>,
    /// The other names of an owner, as macOS gives an application in a bundle.
    aliases: Mutex<HashMap<AppId, Vec<AppId>>>,
    asked: AtomicU32,
}

impl FakeOwners {
    /// Makes `app` known by each of `names` besides its own, for [`FlowOwners::aliases`].
    pub fn set_aliases(&self, app: &str, names: &[&str]) {
        let parse = |text: &str| text.parse().expect("a valid application identifier");
        self.aliases
            .lock()
            .unwrap()
            .insert(parse(app), names.iter().map(|name| parse(name)).collect());
    }

    /// Makes the flows from `client_port` belong to `app`.
    pub fn set(&self, protocol: Protocol, client_port: u16, app: &str) {
        let app = app.parse().expect("a valid application identifier");
        self.known
            .lock()
            .unwrap()
            .insert((protocol, client_port), app);
    }

    /// Makes the flows from `client_port` missing from the table for their next `lookups`
    /// lookups; use `u32::MAX` for a flow that never turns up.
    pub fn set_missing(&self, protocol: Protocol, client_port: u16, lookups: u32) {
        self.missing
            .lock()
            .unwrap()
            .insert((protocol, client_port), lookups);
    }

    /// How many flows were looked up.
    pub fn lookups(&self) -> u32 {
        self.asked.load(Ordering::Relaxed)
    }
}

impl FlowOwners for FakeOwners {
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
        FlowOwners::lookups(self, flows)
            .into_iter()
            .map(|lookup| match lookup {
                Lookup::Owned(app) => Some(app),
                Lookup::Unowned | Lookup::Missing => None,
            })
            .collect()
    }

    fn lookups(&self, flows: &[FlowKey]) -> Vec<Lookup> {
        let known = self.known.lock().unwrap();
        let mut missing = self.missing.lock().unwrap();
        self.asked
            .fetch_add(u32::try_from(flows.len()).unwrap(), Ordering::Relaxed);
        flows
            .iter()
            .map(|flow| {
                let key = (flow.protocol, flow.local.port());
                if let Some(left) = missing.get_mut(&key).filter(|left| **left > 0) {
                    *left -= 1;
                    return Lookup::Missing;
                }
                known
                    .get(&key)
                    .cloned()
                    .map_or(Lookup::Unowned, Lookup::Owned)
            })
            .collect()
    }

    fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        self.aliases
            .lock()
            .unwrap()
            .get(owner)
            .cloned()
            .unwrap_or_default()
    }

    fn retry_at(&self) -> &[Duration] {
        &FAKE_RETRY_AT
    }
}

/// A platform whose TUN is in memory; its direct sockets are ordinary ones.
#[derive(Debug, Default)]
pub struct FakePlatform {
    pub owners: FakeOwners,
    asked: Mutex<Vec<Asked>>,
    resolvers: Mutex<Vec<SocketAddr>>,
    tun: Mutex<Option<(Arc<Wire>, Arc<Wire>)>>,
    pub refuse_configure: AtomicBool,
    pub refuse_open: AtomicBool,
    /// Whether an earlier run handed a TUN over, for [`Platform::resume`].
    pub kept: AtomicBool,
    pub binds: AtomicU32,
    /// How many sockets were bound to the WireGuard interface, failed ones included.
    pub overlay_binds: AtomicU32,
    /// Makes [`Platform::bind_overlay`] fail.
    pub refuse_overlay: AtomicBool,
    /// Makes [`Platform::has_room`] say no.
    pub full: AtomicBool,
    /// What [`Platform::marks_apps`] answers.
    pub marks_apps: AtomicBool,
    /// What [`Platform::peer_naming`] answers, when not through the router.
    pub naming: Mutex<Option<PeerNaming>>,
    /// How many times [`Platform::release_apps`] was asked.
    pub released: AtomicU32,
    pub path: watch::Sender<PhysicalPath>,
    /// Each adapter a socket was kept on by [`Platform::bind_to`], failed ones included.
    pub kept_on: Mutex<Vec<u32>>,
    /// The adapters that are up but carry nothing.
    pub dead: Mutex<Vec<u32>>,
    /// The adapters named last by [`Platform::prefer_adapters`].
    pub preferred: Mutex<Vec<u32>>,
}

impl FakePlatform {
    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    pub fn set_resolver(&self, resolver: SocketAddr) {
        *self.resolvers.lock().unwrap() = vec![resolver];
    }

    /// The OS side of the TUN opened last.
    pub fn host(&self) -> Host {
        let (to_stack, to_host) = self.tun.lock().unwrap().clone().expect("a TUN is open");
        Host::new(to_stack, to_host, usize::from(TUN.mtu))
    }

    pub fn break_tun(&self) {
        let tun = self.tun.lock().unwrap();
        tun.as_ref().expect("a TUN is open").0.break_off();
    }

    fn record(&self, asked: Asked) {
        self.asked.lock().unwrap().push(asked);
    }
}

fn refusal(refuse: &AtomicBool) -> io::Result<()> {
    if refuse.load(Ordering::Relaxed) {
        Err(io::ErrorKind::PermissionDenied.into())
    } else {
        Ok(())
    }
}

/// Fails as a dial through an adapter that carries nothing does.
fn carries(dead: &Mutex<Vec<u32>>, adapter: u32) -> io::Result<()> {
    if dead.lock().unwrap().contains(&adapter) {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Ok(())
    }
}

impl Platform for Arc<FakePlatform> {
    type Device = MemoryTun;

    async fn open(&self, _tun: &TunConfig) -> io::Result<MemoryTun> {
        self.record(Asked::Open);
        refusal(&self.refuse_open)?;
        let tun = MemoryTun {
            to_stack: Arc::default(),
            to_host: Arc::default(),
        };
        let wires = (Arc::clone(&tun.to_stack), Arc::clone(&tun.to_host));
        *self.tun.lock().unwrap() = Some(wires);
        Ok(tun)
    }

    async fn configure(&self, wanted: &NetworkConfig) -> io::Result<()> {
        self.record(Asked::Configure(wanted.clone()));
        refusal(&self.refuse_configure)
    }

    async fn clear(&self) -> io::Result<()> {
        self.record(Asked::Clear);
        Ok(())
    }

    async fn reset(&self) -> io::Result<()> {
        self.record(Asked::Reset);
        Ok(())
    }

    async fn sweep(&self) -> io::Result<()> {
        self.record(Asked::Sweep);
        Ok(())
    }

    async fn resume(&self) -> io::Result<bool> {
        if self.kept.load(Ordering::Relaxed) {
            self.record(Asked::Kept);
            return Ok(true);
        }
        self.sweep().await.map(|()| false)
    }

    async fn hand_over(&self) -> io::Result<()> {
        self.record(Asked::HandOver);
        Ok(())
    }

    fn bind(&self, _socket: &Socket, _domain: Domain) -> io::Result<()> {
        self.binds.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn bind_to(&self, _socket: &Socket, _domain: Domain, adapter: u32) -> io::Result<()> {
        self.kept_on.lock().unwrap().push(adapter);
        carries(&self.dead, adapter)
    }

    fn prefer_adapters(&self, adapters: &[u32]) {
        *self.preferred.lock().unwrap() = adapters.to_vec();
    }

    fn bind_overlay(&self, _socket: &Socket, domain: Domain) -> io::Result<()> {
        assert_eq!(domain, Domain::IPV4, "pins are IPv4");
        self.overlay_binds.fetch_add(1, Ordering::Relaxed);
        refusal(&self.refuse_overlay)
    }

    fn owners(&self) -> &dyn FlowOwners {
        &self.owners
    }

    fn has_room(&self) -> bool {
        !self.full.load(Ordering::Relaxed)
    }

    fn marks_apps(&self) -> bool {
        self.marks_apps.load(Ordering::Relaxed)
    }

    fn peer_naming(&self) -> PeerNaming {
        self.naming.lock().unwrap().unwrap_or(PeerNaming::Router)
    }

    async fn release_apps(&self) -> io::Result<()> {
        self.released.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn resolvers(&self) -> Vec<SocketAddr> {
        self.resolvers.lock().unwrap().clone()
    }

    fn physical(&self) -> watch::Receiver<PhysicalPath> {
        self.path.subscribe()
    }
}

/// The address [`FakeExit`]'s DoH server answers every name with.
pub const DOH_ANSWER: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 99);
/// What every flow through [`FakeExit`] starts its answer with.
pub const VPN: &[u8] = b"vpn:";
/// The profile the tests' plans send VPN flows through.
pub const PROFILE: ProfileId = ProfileId::from_hub_key(WgPublicKey::from_bytes([4; 32]));

#[derive(Debug, Default)]
struct ExitState {
    targets: Mutex<Vec<Target>>,
    failing: AtomicBool,
    tls_dials: AtomicU32,
    /// Whether the DoH server closes after each reply.
    one_shot: AtomicBool,
    /// The adapter of each dial, `None` for the device-wide path.
    adapters: Mutex<Vec<Option<u32>>>,
    /// The adapters the exit does not answer through.
    dead: Mutex<Vec<u32>>,
    /// The adapters whose dials never end.
    silent: Mutex<Vec<u32>>,
}

/// An exit whose targets send [`VPN`] and then echo, with the adapter its dials are kept on.
#[derive(Debug, Clone, Default)]
pub struct FakeExit(Arc<ExitState>, Option<u32>);

impl FakeExit {
    pub fn adapters(&self) -> Vec<Option<u32>> {
        self.0.adapters.lock().unwrap().clone()
    }

    pub fn block(&self, adapters: &[u32]) {
        *self.0.dead.lock().unwrap() = adapters.to_vec();
    }

    pub fn silence(&self, adapters: &[u32]) {
        *self.0.silent.lock().unwrap() = adapters.to_vec();
    }

    async fn wait(&self) {
        let silent = self
            .1
            .is_some_and(|adapter| self.0.silent.lock().unwrap().contains(&adapter));
        if silent {
            std::future::pending::<()>().await;
        }
    }

    pub fn targets(&self) -> Vec<Target> {
        self.0.targets.lock().unwrap().clone()
    }

    pub fn fail(&self, failing: bool) {
        self.0.failing.store(failing, Ordering::Relaxed);
    }

    pub fn close_after_each_reply(&self) {
        self.0.one_shot.store(true, Ordering::Relaxed);
    }

    pub fn tls_dials(&self) -> u32 {
        self.0.tls_dials.load(Ordering::Relaxed)
    }

    fn dial(&self) -> io::Result<()> {
        self.0.adapters.lock().unwrap().push(self.1);
        if let Some(adapter) = self.1 {
            carries(&self.0.dead, adapter)?;
        }
        if self.0.failing.load(Ordering::Relaxed) {
            Err(io::ErrorKind::ConnectionRefused.into())
        } else {
            Ok(())
        }
    }

    fn record(&self, target: &Target) {
        self.0.targets.lock().unwrap().push(target.clone());
    }
}

impl Exit for FakeExit {
    type Stream = DuplexStream;
    type Tls = DuplexStream;
    type Sender = FakeSender;
    type Receiver = FakeReceiver;

    const MAX_DATAGRAM: usize = 1000;

    fn through(&self, adapter: u32) -> Self {
        Self(Arc::clone(&self.0), Some(adapter))
    }

    async fn connect_tcp(&self, target: &Target) -> io::Result<DuplexStream> {
        self.record(target);
        self.dial()?;
        self.wait().await;
        let (near, mut far) = duplex(1 << 16);
        tokio::spawn(async move {
            far.write_all(VPN).await?;
            let (mut reader, mut writer) = tokio::io::split(far);
            tokio::io::copy(&mut reader, &mut writer).await
        });
        Ok(near)
    }

    async fn connect_tls(&self, target: SocketAddrV4, name: &str) -> io::Result<DuplexStream> {
        assert_eq!(
            (target, name),
            (crate::doh::DOH_SERVER, crate::doh::DOH_NAME)
        );
        self.0.tls_dials.fetch_add(1, Ordering::Relaxed);
        self.dial()?;
        let (near, far) = duplex(1 << 16);
        tokio::spawn(serve_doh(far, self.0.one_shot.load(Ordering::Relaxed)));
        Ok(near)
    }

    async fn connect_udp(&self, target: &Target) -> io::Result<(FakeSender, FakeReceiver)> {
        self.record(target);
        self.dial()?;
        let (sender, receiver) = mpsc::unbounded_channel();
        Ok((FakeSender(sender), FakeReceiver(receiver)))
    }
}

/// Answers POSTed queries with [`DOH_ANSWER`].
async fn serve_doh(mut stream: DuplexStream, one_shot: bool) -> io::Result<()> {
    loop {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await?);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("POST /dns-query HTTP/1.1\r\n"), "{head}");
        let len = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .unwrap();
        let mut query = vec![0; len.parse().unwrap()];
        stream.read_exact(&mut query).await?;
        let reply = dns::tests::upstream_reply(&query, DOH_ANSWER);
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", reply.len());
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&reply).await?;
        if one_shot {
            return Ok(());
        }
    }
}

#[derive(Debug)]
pub struct FakeSender(mpsc::UnboundedSender<Vec<u8>>);

#[derive(Debug)]
pub struct FakeReceiver(mpsc::UnboundedReceiver<Vec<u8>>);

impl DatagramSender for FakeSender {
    async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        assert!(payload.len() <= FakeExit::MAX_DATAGRAM);
        let _ = self.0.send([VPN, payload].concat());
        Ok(())
    }
}

impl DatagramReceiver for FakeReceiver {
    async fn recv(&mut self, out: &mut [u8]) -> io::Result<Option<usize>> {
        Ok(self.0.recv().await.map(|payload| {
            out[..payload.len()].copy_from_slice(&payload);
            payload.len()
        }))
    }
}

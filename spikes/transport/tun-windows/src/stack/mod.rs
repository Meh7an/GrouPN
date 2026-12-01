//! A userspace TCP stack between a TUN and plain sockets: every TCP connection that arrives on
//! the TUN for a forwarded port is accepted by smoltcp and carried to a target address over a
//! normal OS socket. One OS thread owns smoltcp and the device, as in shoes' TUN server; tokio
//! tasks carry the byte streams after the stack.

mod device;
mod flow;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    fmt, io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use smoltcp::{
    iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet},
    socket::tcp::{self, State},
    time::Instant,
    wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpProtocol, Ipv4Packet, TcpPacket},
};
use tokio::sync::mpsc::{
    self,
    error::{TryRecvError, TrySendError},
};

use self::{
    device::QueueDevice,
    flow::{Bridge, CHUNK},
};

/// Packets read from the TUN per turn before smoltcp runs.
const BATCH: usize = 64;

/// A listener whose SYN went to another listener for the same endpoint is dropped after this.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(5);

/// The packet side of a TUN, as the stack thread uses it.
pub trait PacketIo {
    /// Reads one packet without blocking; `Ok(None)` when none is waiting.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a packet larger than `buf`; any other error ends the stack.
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>>;

    /// Writes one packet.
    ///
    /// # Errors
    ///
    /// Any error ends the stack.
    fn send(&mut self, packet: &[u8]) -> io::Result<()>;

    /// Blocks until a packet may be waiting, [`Wake::wake`] is called, or `timeout` passes.
    ///
    /// # Errors
    ///
    /// Any error ends the stack.
    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

/// Wakes the stack thread out of [`PacketIo::wait`] from any thread.
pub trait Wake: Send + Sync {
    fn wake(&self);
}

/// How the stack answers on the TUN.
#[derive(Debug, Clone)]
pub struct Config {
    pub mtu: usize,
    /// The stack's own address on the TUN's subnet; the OS side holds another one.
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    /// Receive and send buffer size of each TCP socket in the stack.
    pub tcp_buffer: usize,
    /// Destination port on the TUN to the address its connections are carried to.
    pub forwards: HashMap<u16, SocketAddr>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub packets_in: u64,
    pub packets_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub flows_opened: u64,
    pub flows_closed: u64,
}

/// Runs the stack on the calling thread until `stop` is set and the waker is called.
///
/// # Errors
///
/// Returns the first device error.
pub fn run(
    io: &mut impl PacketIo,
    waker: Arc<dyn Wake>,
    config: &Config,
    runtime: &tokio::runtime::Handle,
    stop: &AtomicBool,
) -> io::Result<Stats> {
    let mut engine = Engine::new(config, waker, runtime.clone());
    while !stop.load(Ordering::Acquire) {
        if !engine.turn(io)? {
            let delay = engine.poll_delay();
            io.wait(delay)?;
        }
    }
    Ok(engine.stats)
}

/// A connection's addresses as the client on the OS side of the TUN sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Tuple {
    remote: SocketAddrV4,
    local: SocketAddrV4,
}

#[derive(Debug)]
struct Flow {
    target: SocketAddr,
    tuple: Tuple,
    created: std::time::Instant,
    bridge: Option<Bridge>,
}

struct Engine {
    tcp_buffer: usize,
    forwards: HashMap<u16, SocketAddr>,
    waker: Arc<dyn Wake>,
    runtime: tokio::runtime::Handle,
    device: QueueDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    flows: HashMap<SocketHandle, Flow>,
    by_tuple: HashMap<Tuple, SocketHandle>,
    stats: Stats,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("flows", &self.flows.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Engine {
    fn new(config: &Config, waker: Arc<dyn Wake>, runtime: tokio::runtime::Handle) -> Self {
        let mut device = QueueDevice::new(config.mtu);
        let mut iface_config = IfaceConfig::new(HardwareAddress::Ip);
        iface_config.random_seed = seed();
        let mut iface = Interface::new(iface_config, &mut device, Instant::now());
        // Any-IP lets the stack answer for every destination the OS routes into the TUN.
        iface.set_any_ip(true);
        let cidr = IpCidr::new(IpAddress::Ipv4(config.address), config.prefix_len);
        iface.update_ip_addrs(|addrs| {
            // A new interface has no addresses and room for at least one.
            addrs
                .push(cidr)
                .expect("a new interface has room for one address");
        });
        Self {
            tcp_buffer: config.tcp_buffer,
            forwards: config.forwards.clone(),
            waker,
            runtime,
            device,
            iface,
            sockets: SocketSet::new(Vec::new()),
            flows: HashMap::new(),
            by_tuple: HashMap::new(),
            stats: Stats::default(),
        }
    }

    /// One pass: packets in, smoltcp, flows, packets out. Returns whether more work is likely
    /// waiting, in which case the caller turns again instead of sleeping.
    fn turn(&mut self, io: &mut impl PacketIo) -> io::Result<bool> {
        let read = self.read_packets(io)?;
        self.iface
            .poll(Instant::now(), &mut self.device, &mut self.sockets);
        let moved = self.service_flows();
        if moved {
            self.iface
                .poll(Instant::now(), &mut self.device, &mut self.sockets);
        }
        self.write_packets(io)?;
        self.reap();
        Ok(read == BATCH || moved)
    }

    fn poll_delay(&mut self) -> Option<Duration> {
        self.iface
            .poll_delay(Instant::now(), &self.sockets)
            .map(|delay| Duration::from_micros(delay.total_micros()))
    }

    fn read_packets(&mut self, io: &mut impl PacketIo) -> io::Result<usize> {
        let mut read = 0;
        while read < BATCH {
            let mut buf = self.device.buffer();
            match io.try_recv(&mut buf) {
                Ok(Some(len)) => {
                    read += 1;
                    self.stats.packets_in += 1;
                    self.stats.bytes_in += len as u64;
                    self.admit(&buf[..len]);
                    self.device.push_rx(buf, len);
                }
                Ok(None) => {
                    self.device.recycle(buf);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    // Larger than the MTU: drop it, as a link would.
                    read += 1;
                    self.device.recycle(buf);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(read)
    }

    /// Opens a listener for a SYN to a forwarded port, so smoltcp accepts the connection.
    fn admit(&mut self, packet: &[u8]) {
        let Some(tuple) = parse_syn(packet) else {
            return;
        };
        if self.by_tuple.contains_key(&tuple) {
            return;
        }
        let Some(&target) = self.forwards.get(&tuple.local.port()) else {
            return;
        };
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; self.tcp_buffer]),
            tcp::SocketBuffer::new(vec![0; self.tcp_buffer]),
        );
        socket.set_nagle_enabled(false);
        if socket.listen(tuple.local).is_err() {
            return;
        }
        let handle = self.sockets.add(socket);
        self.by_tuple.insert(tuple, handle);
        self.flows.insert(
            handle,
            Flow {
                target,
                tuple,
                created: std::time::Instant::now(),
                bridge: None,
            },
        );
    }

    /// Moves bytes between each connected socket and its flow's channels; true if any moved.
    fn service_flows(&mut self) -> bool {
        let Self {
            flows,
            sockets,
            by_tuple,
            runtime,
            waker,
            stats,
            ..
        } = self;
        let mut moved = false;
        for (&handle, flow) in flows.iter_mut() {
            let socket = sockets.get_mut::<tcp::Socket>(handle);
            if flow.bridge.is_none() {
                if !is_connected(socket.state()) {
                    continue;
                }
                claim_tuple(by_tuple, &mut flow.tuple, handle, socket);
                stats.flows_opened += 1;
            }
            let bridge = flow
                .bridge
                .get_or_insert_with(|| flow::open(flow.target, runtime, waker));
            moved |= pump_up(socket, bridge);
            moved |= pump_down(socket, bridge);
        }
        moved
    }

    fn write_packets(&mut self, io: &mut impl PacketIo) -> io::Result<()> {
        while let Some(packet) = self.device.pop_tx() {
            self.stats.packets_out += 1;
            self.stats.bytes_out += packet.bytes().len() as u64;
            let result = io.send(packet.bytes());
            self.device.recycle_packet(packet);
            result?;
        }
        Ok(())
    }

    /// Removes finished sockets; dropping a flow's bridge also ends its task.
    fn reap(&mut self) {
        let Self {
            flows,
            sockets,
            by_tuple,
            stats,
            ..
        } = self;
        flows.retain(|&handle, flow| {
            let done = match sockets.get::<tcp::Socket>(handle).state() {
                State::Closed | State::TimeWait => true,
                State::Listen => flow.created.elapsed() > LISTEN_TIMEOUT,
                _ => false,
            };
            if done {
                sockets.remove(handle);
                by_tuple.retain(|_, owner| *owner != handle);
                if flow.bridge.is_some() {
                    stats.flows_closed += 1;
                }
            }
            !done
        });
    }
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}

fn is_connected(state: State) -> bool {
    !matches!(
        state,
        State::Closed | State::Listen | State::SynSent | State::SynReceived
    )
}

/// Several listeners may share a local endpoint and smoltcp gives a SYN to whichever it meets
/// first, so a flow learns its real client only once the handshake is done.
fn claim_tuple(
    by_tuple: &mut HashMap<Tuple, SocketHandle>,
    tuple: &mut Tuple,
    handle: SocketHandle,
    socket: &tcp::Socket,
) {
    let (Some(remote), Some(local)) = (
        socket_v4(socket.remote_endpoint()),
        socket_v4(socket.local_endpoint()),
    ) else {
        return;
    };
    if by_tuple.get(tuple) == Some(&handle) {
        by_tuple.remove(tuple);
    }
    *tuple = Tuple { remote, local };
    by_tuple.insert(*tuple, handle);
}

fn socket_v4(endpoint: Option<IpEndpoint>) -> Option<SocketAddrV4> {
    let endpoint = endpoint?;
    match IpAddr::from(endpoint.addr) {
        IpAddr::V4(ip) => Some(SocketAddrV4::new(ip, endpoint.port)),
        IpAddr::V6(_) => None,
    }
}

/// The addresses of a connection-opening SYN, or `None` for any other packet.
fn parse_syn(packet: &[u8]) -> Option<Tuple> {
    let ip = Ipv4Packet::new_checked(packet).ok()?;
    if ip.next_header() != IpProtocol::Tcp || ip.frag_offset() != 0 {
        return None;
    }
    let tcp = TcpPacket::new_checked(ip.payload()).ok()?;
    if !tcp.syn() || tcp.ack() {
        return None;
    }
    Some(Tuple {
        remote: SocketAddrV4::new(ip.src_addr(), tcp.src_port()),
        local: SocketAddrV4::new(ip.dst_addr(), tcp.dst_port()),
    })
}

enum Room<'a> {
    Ready(mpsc::Permit<'a, Vec<u8>>),
    Full,
    Closed,
}

/// A slot in the upload channel. When it is full the flag is set before a second look, so the
/// task either sees the flag and wakes the stack, or the second look finds its freed slot.
fn room<'a>(up: &'a mpsc::Sender<Vec<u8>>, blocked: &AtomicBool) -> Room<'a> {
    match up.try_reserve() {
        Ok(permit) => return Room::Ready(permit),
        Err(TrySendError::Closed(())) => return Room::Closed,
        Err(TrySendError::Full(())) => blocked.store(true, Ordering::SeqCst),
    }
    match up.try_reserve() {
        Ok(permit) => Room::Ready(permit),
        Err(TrySendError::Full(())) => Room::Full,
        Err(TrySendError::Closed(())) => Room::Closed,
    }
}

/// Client to target: socket receive buffer into the upload channel.
fn pump_up(socket: &mut tcp::Socket, bridge: &mut Bridge) -> bool {
    let mut moved = false;
    while socket.can_recv() {
        let Some(up) = bridge.up.as_ref() else {
            break;
        };
        match room(up, &bridge.up_blocked) {
            Room::Ready(permit) => {
                permit.send(drain(socket, CHUNK));
                moved = true;
                continue;
            }
            Room::Full => return moved,
            Room::Closed => {}
        }
        // The task is gone: reset the client rather than let it fill a window nobody drains.
        socket.abort();
        bridge.up = None;
        return true;
    }
    if bridge.up.is_some() && !socket.may_recv() && !socket.can_recv() {
        // The client's FIN arrived and everything before it went on; pass the FIN along.
        bridge.up = None;
        moved = true;
    }
    moved
}

fn drain(socket: &mut tcp::Socket, limit: usize) -> Vec<u8> {
    let mut chunk = Vec::with_capacity(socket.recv_queue().min(limit));
    while chunk.len() < limit {
        let room = limit - chunk.len();
        let taken = socket.recv(|data| {
            let len = data.len().min(room);
            chunk.extend_from_slice(&data[..len]);
            (len, len)
        });
        if !matches!(taken, Ok(len) if len > 0) {
            break;
        }
    }
    chunk
}

/// Target to client: the download channel into the socket's send buffer.
fn pump_down(socket: &mut tcp::Socket, bridge: &mut Bridge) -> bool {
    let mut moved = false;
    loop {
        if bridge.pending.is_none() {
            match bridge.down.try_recv() {
                Ok(chunk) => bridge.pending = Some((chunk, 0)),
                Err(TryRecvError::Empty) => return moved,
                Err(TryRecvError::Disconnected) => {
                    if !bridge.down_closed {
                        // The target's side ended: FIN the client after what is queued.
                        bridge.down_closed = true;
                        socket.close();
                        moved = true;
                    }
                    return moved;
                }
            }
        }
        let Some((chunk, offset)) = bridge.pending.as_mut() else {
            return moved;
        };
        let sent = socket.send_slice(&chunk[*offset..]).unwrap_or(0);
        if sent == 0 {
            return moved;
        }
        moved = true;
        *offset += sent;
        if *offset == chunk.len() {
            bridge.pending = None;
        }
    }
}

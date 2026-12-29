//! A userspace TCP stack between a TUN and the router: every TCP connection that arrives on the
//! TUN is accepted by smoltcp for its original destination and handed to [`Dispatch::tcp`]; other
//! packets are offered to [`Dispatch::packet`] first. One OS thread owns smoltcp and the device, as
//! in M0.10's and M0.7's spikes; tokio tasks carry the flows.

pub mod device;
pub mod flow;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    fmt, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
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
    wire::{
        HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpProtocol, Ipv4Packet, Ipv6Packet,
        TcpPacket,
    },
};
use tokio::sync::mpsc::{
    self,
    error::{TryRecvError, TrySendError},
};

use self::{
    device::QueueDevice,
    flow::{Bridge, Ends},
};
use crate::{
    platform::{PacketIo, Wake},
    router::Limits,
};

/// Packets read from the TUN per turn before smoltcp runs.
const BATCH: usize = 64;

/// A listener whose SYN went to another listener for the same endpoint is dropped after this.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(5);

/// Where the stack hands its flows. Every call runs on the stack thread and must not block.
pub trait Dispatch: Send + Sync {
    /// A client's TCP connection from `client` to `target` is established; `ends` carries its
    /// bytes.
    fn tcp(&self, client: SocketAddr, target: SocketAddr, ends: Ends);

    /// Offers a packet before the stack sees it; `true` when the router took it.
    fn packet(&self, packet: &[u8]) -> bool;

    /// Whether there is memory for one more connection; its SYN is dropped otherwise.
    fn has_room(&self) -> bool {
        true
    }
}

/// How the stack answers on the TUN.
#[derive(Debug, Clone)]
pub struct Config {
    pub mtu: usize,
    /// The stack's own address on the TUN's subnet; the OS side holds another one.
    pub address: Ipv4Addr,
    pub prefix_len: u8,
    pub limits: Limits,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub packets_in: u64,
    pub packets_out: u64,
    pub flows_opened: u64,
    pub flows_closed: u64,
    pub flows_dropped: u64,
    /// Packets the router took before the stack.
    pub taken: u64,
    /// Packets the router wrote to the TUN itself.
    pub injected: u64,
}

/// Runs the stack on the calling thread until `stop` is set and the waker is called.
/// `injected` brings whole IP packets to write to the TUN, each followed by a wake.
///
/// # Errors
///
/// Returns the first device error.
pub fn run(
    io: &mut impl PacketIo,
    waker: Arc<dyn Wake>,
    config: &Config,
    dispatch: &dyn Dispatch,
    mut injected: mpsc::Receiver<Vec<u8>>,
    stop: &AtomicBool,
) -> io::Result<Stats> {
    let mut engine = Engine::new(config, waker);
    while !stop.load(Ordering::Acquire) {
        if !engine.turn(io, dispatch, &mut injected)? {
            let delay = engine.poll_delay();
            io.wait(delay)?;
        }
    }
    Ok(engine.stats)
}

/// A connection's addresses as the client on the OS side of the TUN sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Tuple {
    remote: SocketAddr,
    local: SocketAddr,
}

#[derive(Debug)]
struct Flow {
    tuple: Tuple,
    created: std::time::Instant,
    bridge: Option<Bridge>,
}

struct Engine {
    limits: Limits,
    waker: Arc<dyn Wake>,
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
    fn new(config: &Config, waker: Arc<dyn Wake>) -> Self {
        let mut device = QueueDevice::new(config.mtu, config.limits.spare_packets);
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
            limits: config.limits,
            waker,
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
    fn turn(
        &mut self,
        io: &mut impl PacketIo,
        dispatch: &dyn Dispatch,
        injected: &mut mpsc::Receiver<Vec<u8>>,
    ) -> io::Result<bool> {
        let read = self.read_packets(io, dispatch)?;
        self.iface
            .poll(Instant::now(), &mut self.device, &mut self.sockets);
        let moved = self.service_flows(dispatch);
        if moved {
            self.iface
                .poll(Instant::now(), &mut self.device, &mut self.sockets);
        }
        self.write_packets(io)?;
        let written = self.write_injected(io, injected)?;
        self.reap();
        Ok(read == BATCH || written == BATCH || moved)
    }

    fn poll_delay(&mut self) -> Option<Duration> {
        self.iface
            .poll_delay(Instant::now(), &self.sockets)
            .map(|delay| Duration::from_micros(delay.total_micros()))
    }

    fn read_packets(
        &mut self,
        io: &mut impl PacketIo,
        dispatch: &dyn Dispatch,
    ) -> io::Result<usize> {
        let mut read = 0;
        while read < BATCH {
            let mut buf = self.device.buffer();
            match io.try_recv(&mut buf) {
                Ok(Some(len)) => {
                    read += 1;
                    self.stats.packets_in += 1;
                    if dispatch.packet(&buf[..len]) {
                        self.stats.taken += 1;
                        self.device.recycle(buf);
                        continue;
                    }
                    if self.admit(&buf[..len], dispatch) {
                        self.device.push_rx(buf, len);
                    } else {
                        self.device.recycle(buf);
                    }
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

    /// Opens a listener for a SYN, so smoltcp accepts the connection for its destination. Returns
    /// whether smoltcp is to see `packet`: it would reset a SYN there is no room for, whose client
    /// tries again by itself when nothing answers.
    fn admit(&mut self, packet: &[u8], dispatch: &dyn Dispatch) -> bool {
        let Some(tuple) = parse_syn(packet) else {
            return true;
        };
        if self.by_tuple.contains_key(&tuple) {
            return true;
        }
        if self.flows.len() >= self.limits.max_flows || !dispatch.has_room() {
            self.stats.flows_dropped += 1;
            return false;
        }
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; self.limits.tcp_buffer]),
            tcp::SocketBuffer::new(vec![0; self.limits.tcp_buffer]),
        );
        socket.set_nagle_enabled(false);
        if socket.listen(tuple.local).is_err() {
            return true;
        }
        let handle = self.sockets.add(socket);
        self.by_tuple.insert(tuple, handle);
        self.flows.insert(
            handle,
            Flow {
                tuple,
                created: std::time::Instant::now(),
                bridge: None,
            },
        );
        true
    }

    /// Moves bytes between each connected socket and its flow's channels; true if any moved.
    fn service_flows(&mut self, dispatch: &dyn Dispatch) -> bool {
        let Self {
            flows,
            sockets,
            by_tuple,
            waker,
            stats,
            limits,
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
                let (bridge, ends) = flow::pair(waker, limits);
                flow.bridge = Some(bridge);
                dispatch.tcp(flow.tuple.remote, flow.tuple.local, ends);
            }
            let Some(bridge) = flow.bridge.as_mut() else {
                continue;
            };
            if bridge.reset.swap(false, Ordering::SeqCst) {
                socket.abort();
                moved = true;
                continue;
            }
            moved |= pump_up(socket, bridge, limits.piece);
            moved |= pump_down(socket, bridge);
        }
        moved
    }

    fn write_packets(&mut self, io: &mut impl PacketIo) -> io::Result<()> {
        while let Some(packet) = self.device.pop_tx() {
            self.stats.packets_out += 1;
            let result = io.send(packet.bytes());
            self.device.recycle_packet(packet);
            result?;
        }
        Ok(())
    }

    fn write_injected(
        &mut self,
        io: &mut impl PacketIo,
        injected: &mut mpsc::Receiver<Vec<u8>>,
    ) -> io::Result<usize> {
        let mut written = 0;
        while written < BATCH {
            let Ok(packet) = injected.try_recv() else {
                break;
            };
            written += 1;
            self.stats.injected += 1;
            io.send(&packet)?;
        }
        Ok(written)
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
        socket.remote_endpoint().map(socket_addr),
        socket.local_endpoint().map(socket_addr),
    ) else {
        return;
    };
    if by_tuple.get(tuple) == Some(&handle) {
        by_tuple.remove(tuple);
    }
    *tuple = Tuple { remote, local };
    by_tuple.insert(*tuple, handle);
}

fn socket_addr(endpoint: IpEndpoint) -> SocketAddr {
    SocketAddr::new(IpAddr::from(endpoint.addr), endpoint.port)
}

/// The addresses of a connection-opening SYN, or `None` for any other packet.
fn parse_syn(packet: &[u8]) -> Option<Tuple> {
    let (source, destination, payload): (IpAddr, IpAddr, &[u8]) = match packet.first()? >> 4 {
        4 => {
            let ip = Ipv4Packet::new_checked(packet).ok()?;
            if ip.next_header() != IpProtocol::Tcp || ip.frag_offset() != 0 {
                return None;
            }
            (ip.src_addr().into(), ip.dst_addr().into(), ip.payload())
        }
        6 => {
            let ip = Ipv6Packet::new_checked(packet).ok()?;
            if ip.next_header() != IpProtocol::Tcp {
                return None;
            }
            (ip.src_addr().into(), ip.dst_addr().into(), ip.payload())
        }
        _ => return None,
    };
    let tcp = TcpPacket::new_checked(payload).ok()?;
    if !tcp.syn() || tcp.ack() {
        return None;
    }
    Some(Tuple {
        remote: SocketAddr::new(source, tcp.src_port()),
        local: SocketAddr::new(destination, tcp.dst_port()),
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

/// Client to target: socket receive buffer into the upload channel, in pieces of `piece` bytes.
fn pump_up(socket: &mut tcp::Socket, bridge: &mut Bridge, piece: usize) -> bool {
    let mut moved = false;
    while socket.can_recv() {
        let Some(up) = bridge.up.as_ref() else {
            break;
        };
        match room(up, &bridge.up_blocked) {
            Room::Ready(permit) => {
                permit.send(drain(socket, piece));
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
                    // The task sets the reset before it lets the channel go, so a reset set
                    // after this turn's first look is seen here, before a FIN goes out.
                    if bridge.reset.swap(false, Ordering::SeqCst) {
                        socket.abort();
                        return true;
                    }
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

use std::{
    collections::{HashMap, VecDeque},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use smoltcp::{
    iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet},
    phy::ChecksumCapabilities,
    socket::tcp,
    time::Instant,
    wire::{
        HardwareAddress, IpAddress, IpCidr, IpProtocol, Ipv4Packet, Ipv4Repr, TcpControl,
        TcpPacket, TcpRepr, TcpSeqNumber,
    },
};

use super::{Config, PacketIo, Stats, Wake, device::QueueDevice, parse_syn, run};

const HOST: Ipv4Addr = Ipv4Addr::new(172, 20, 0, 1);
const STACK: Ipv4Addr = Ipv4Addr::new(172, 20, 0, 2);
const SERVICE: Ipv4Addr = Ipv4Addr::new(198, 19, 255, 1);
const PORT: u16 = 7001;
const CLIENT_PORT: u16 = 49152;
const MTU: usize = 1500;
const TCP_BUFFER: usize = 256 * 1024;
const STALL_LIMIT: Duration = Duration::from_secs(30);

/// One direction of an in-memory TUN.
#[derive(Debug, Default)]
struct Wire {
    state: Mutex<WireState>,
    ready: Condvar,
}

#[derive(Debug, Default)]
struct WireState {
    packets: VecDeque<Vec<u8>>,
    woken: bool,
}

impl Wire {
    fn push(&self, packet: Vec<u8>) {
        self.state.lock().unwrap().packets.push_back(packet);
        self.ready.notify_all();
    }

    fn pop(&self) -> Option<Vec<u8>> {
        self.state.lock().unwrap().packets.pop_front()
    }

    fn wake(&self) {
        self.state.lock().unwrap().woken = true;
        self.ready.notify_all();
    }

    fn wait(&self, timeout: Option<Duration>) {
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
struct MemoryTun {
    to_stack: Arc<Wire>,
    to_host: Arc<Wire>,
}

impl PacketIo for MemoryTun {
    fn try_recv(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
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

#[derive(Debug)]
struct WireWaker(Arc<Wire>);

impl Wake for WireWaker {
    fn wake(&self) {
        self.0.wake();
    }
}

/// The OS side of the TUN, played by a second smoltcp interface.
struct Host {
    device: QueueDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    to_stack: Arc<Wire>,
    to_host: Arc<Wire>,
}

impl Host {
    fn new(to_stack: Arc<Wire>, to_host: Arc<Wire>) -> Self {
        let mut device = QueueDevice::new(MTU);
        let mut iface = Interface::new(
            IfaceConfig::new(HardwareAddress::Ip),
            &mut device,
            Instant::now(),
        );
        iface.update_ip_addrs(|addrs| {
            addrs.push(IpCidr::new(IpAddress::Ipv4(HOST), 30)).unwrap();
        });
        iface.routes_mut().add_default_ipv4_route(STACK).unwrap();
        Self {
            device,
            iface,
            sockets: SocketSet::new(Vec::new()),
            to_stack,
            to_host,
        }
    }

    fn connect(&mut self, port: u16) -> SocketHandle {
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
            tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
        );
        socket
            .connect(
                self.iface.context(),
                (IpAddress::Ipv4(SERVICE), port),
                CLIENT_PORT,
            )
            .unwrap();
        self.sockets.add(socket)
    }

    fn socket(&mut self, handle: SocketHandle) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut::<tcp::Socket>(handle)
    }

    /// Delivers the stack's packets, runs the host, sends its packets, and waits briefly.
    fn step(&mut self) {
        while let Some(packet) = self.to_host.pop() {
            let mut buf = self.device.buffer();
            buf[..packet.len()].copy_from_slice(&packet);
            self.device.push_rx(buf, packet.len());
        }
        self.flush();
        let delay = self
            .iface
            .poll_delay(Instant::now(), &self.sockets)
            .map_or(Duration::from_millis(2), |delay| {
                Duration::from_micros(delay.total_micros()).min(Duration::from_millis(2))
            });
        self.to_host.wait(Some(delay));
    }

    fn flush(&mut self) {
        self.iface
            .poll(Instant::now(), &mut self.device, &mut self.sockets);
        while let Some(packet) = self.device.pop_tx() {
            self.to_stack.push(packet.bytes().to_vec());
            self.device.recycle_packet(packet);
        }
    }
}

/// A stack on its own thread behind an in-memory TUN, with a host on the other side.
struct Rig {
    host: Host,
    to_stack: Arc<Wire>,
    stop: Arc<AtomicBool>,
    stack: JoinHandle<io::Result<Stats>>,
    _runtime: tokio::runtime::Runtime,
}

impl Rig {
    fn start(forwards: HashMap<u16, SocketAddr>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let to_stack = Arc::new(Wire::default());
        let to_host = Arc::new(Wire::default());
        let stop = Arc::new(AtomicBool::new(false));
        let config = Config {
            mtu: MTU,
            address: STACK,
            prefix_len: 30,
            tcp_buffer: TCP_BUFFER,
            forwards,
        };
        let stack = {
            let mut tun = MemoryTun {
                to_stack: Arc::clone(&to_stack),
                to_host: Arc::clone(&to_host),
            };
            let waker: Arc<dyn Wake> = Arc::new(WireWaker(Arc::clone(&to_stack)));
            let handle = runtime.handle().clone();
            let stop = Arc::clone(&stop);
            thread::spawn(move || run(&mut tun, waker, &config, &handle, &stop))
        };
        Self {
            host: Host::new(Arc::clone(&to_stack), to_host),
            to_stack,
            stop,
            stack,
            _runtime: runtime,
        }
    }

    /// Lets the host's last packets reach the stack so it can retire the flow.
    fn settle(&mut self) {
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_millis(300) {
            self.host.step();
        }
    }

    fn finish(self) -> Stats {
        self.stop.store(true, Ordering::Release);
        self.to_stack.wake();
        self.stack.join().unwrap().unwrap()
    }
}

/// A listening socket fed hand-built segments, so a test chooses every octet the peer sends.
struct Peer {
    device: QueueDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    handle: SocketHandle,
}

/// What a socket's last reply acknowledged and offered.
#[derive(Debug, Clone, Copy)]
struct Reply {
    seq: TcpSeqNumber,
    ack: TcpSeqNumber,
    window: u16,
    window_scale: Option<u8>,
}

impl Reply {
    fn right_edge(&self, shift: u8) -> TcpSeqNumber {
        self.ack + (usize::from(self.window) << shift)
    }
}

impl Peer {
    fn listen(buffer: usize) -> Self {
        let mut device = QueueDevice::new(MTU);
        let mut iface = Interface::new(
            IfaceConfig::new(HardwareAddress::Ip),
            &mut device,
            Instant::now(),
        );
        iface.update_ip_addrs(|addrs| {
            addrs.push(IpCidr::new(IpAddress::Ipv4(STACK), 30)).unwrap();
        });
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; buffer]),
            tcp::SocketBuffer::new(vec![0; buffer]),
        );
        socket.set_ack_delay(None);
        socket.listen(PORT).unwrap();
        let mut sockets = SocketSet::new(Vec::new());
        let handle = sockets.add(socket);
        Self {
            device,
            iface,
            sockets,
            handle,
        }
    }

    fn socket(&mut self) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut::<tcp::Socket>(self.handle)
    }

    fn deliver(&mut self, segment: &TcpRepr) -> Option<Reply> {
        let ip = Ipv4Repr {
            src_addr: HOST,
            dst_addr: STACK,
            next_header: IpProtocol::Tcp,
            payload_len: segment.buffer_len(),
            hop_limit: 64,
        };
        let mut bytes = vec![0; ip.buffer_len() + segment.buffer_len()];
        let mut packet = Ipv4Packet::new_unchecked(&mut bytes[..]);
        ip.emit(&mut packet, &ChecksumCapabilities::default());
        segment.emit(
            &mut TcpPacket::new_unchecked(packet.payload_mut()),
            &IpAddress::Ipv4(HOST),
            &IpAddress::Ipv4(STACK),
            &ChecksumCapabilities::default(),
        );
        let len = bytes.len();
        self.device.push_rx(bytes, len);
        self.poll()
    }

    /// Runs the socket and returns its last reply, if it sent any.
    fn poll(&mut self) -> Option<Reply> {
        self.iface
            .poll(Instant::now(), &mut self.device, &mut self.sockets);
        let mut last = None;
        while let Some(packet) = self.device.pop_tx() {
            last = Some(parse_reply(packet.bytes()));
            self.device.recycle_packet(packet);
        }
        last
    }
}

fn parse_reply(bytes: &[u8]) -> Reply {
    let ip = Ipv4Packet::new_checked(bytes).unwrap();
    let tcp = TcpPacket::new_checked(ip.payload()).unwrap();
    let repr = TcpRepr::parse(
        &tcp,
        &IpAddress::Ipv4(STACK),
        &IpAddress::Ipv4(HOST),
        &ChecksumCapabilities::ignored(),
    )
    .unwrap();
    Reply {
        seq: repr.seq_number,
        ack: repr.ack_number.unwrap(),
        window: repr.window_len,
        window_scale: repr.window_scale,
    }
}

fn peer_segment<'a>(
    control: TcpControl,
    seq: TcpSeqNumber,
    ack: Option<TcpSeqNumber>,
    payload: &'a [u8],
) -> TcpRepr<'a> {
    TcpRepr {
        src_port: CLIENT_PORT,
        dst_port: PORT,
        control,
        seq_number: seq,
        ack_number: ack,
        window_len: u16::MAX,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload,
    }
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

fn receive_all(socket: &mut tcp::Socket, into: &mut Vec<u8>) {
    while socket.can_recv() {
        socket
            .recv(|data| {
                into.extend_from_slice(data);
                (data.len(), ())
            })
            .unwrap();
    }
}

#[test]
fn test_stack_forwarded_flow_carries_both_directions_and_closes() {
    const UP_BYTES: usize = 3 * 1024 * 1024;
    const DOWN_BYTES: usize = 2 * 1024 * 1024;
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_addr = target.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = target.accept().unwrap();
        let mut received = Vec::new();
        stream.read_to_end(&mut received).unwrap();
        stream.write_all(&pattern(DOWN_BYTES)).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        received
    });
    let mut rig = Rig::start(HashMap::from([(PORT, target_addr)]));
    let handle = rig.host.connect(PORT);
    let upload = pattern(UP_BYTES);
    let mut sent = 0;
    let mut closed = false;
    let mut downloaded = Vec::new();
    let started = std::time::Instant::now();
    loop {
        assert!(
            started.elapsed() < STALL_LIMIT,
            "stalled: sent {sent}, downloaded {}",
            downloaded.len()
        );
        rig.host.step();
        let socket = rig.host.socket(handle);
        if sent < upload.len() && socket.can_send() {
            sent += socket.send_slice(&upload[sent..]).unwrap();
        }
        if sent == upload.len() && !closed {
            socket.close();
            closed = true;
        }
        receive_all(socket, &mut downloaded);
        if closed && !socket.may_recv() && !socket.can_recv() {
            break;
        }
    }
    rig.settle();
    let stats = rig.finish();

    assert_eq!(server.join().unwrap(), upload);
    assert_eq!(downloaded, pattern(DOWN_BYTES));
    assert_eq!(stats.flows_opened, 1);
    assert_eq!(stats.flows_closed, 1);
}

#[test]
fn test_stack_target_end_reaches_client_that_keeps_its_side_open() {
    const DOWN_BYTES: usize = 2 * 1024 * 1024;
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_addr = target.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = target.accept().unwrap();
        stream.write_all(&pattern(DOWN_BYTES)).unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        // Holds the connection until the client closes, as blast's download does.
        stream.read_to_end(&mut Vec::new()).unwrap();
    });
    let mut rig = Rig::start(HashMap::from([(PORT, target_addr)]));
    let handle = rig.host.connect(PORT);
    let mut downloaded = Vec::new();
    let started = std::time::Instant::now();
    // The host sends nothing and closes only once the target's end has reached it.
    loop {
        assert!(
            started.elapsed() < STALL_LIMIT,
            "stalled: downloaded {}",
            downloaded.len()
        );
        rig.host.step();
        let socket = rig.host.socket(handle);
        receive_all(socket, &mut downloaded);
        if socket.state() == tcp::State::CloseWait && !socket.can_recv() {
            socket.close();
            break;
        }
    }
    rig.settle();
    let stats = rig.finish();

    server.join().unwrap();
    assert_eq!(downloaded, pattern(DOWN_BYTES));
    assert_eq!(stats.flows_opened, 1);
    assert_eq!(stats.flows_closed, 1);
}

#[test]
fn test_stack_unforwarded_port_is_reset() {
    let mut rig = Rig::start(HashMap::new());
    let handle = rig.host.connect(9);
    let started = std::time::Instant::now();
    while rig.host.socket(handle).state() != tcp::State::Closed {
        assert!(started.elapsed() < STALL_LIMIT, "no reset arrived");
        rig.host.step();
    }
    let stats = rig.finish();

    assert_eq!(stats.flows_opened, 0);
}

#[test]
fn test_socket_fin_past_shrunk_window_waits_for_trimmed_tail() {
    const MSS: usize = 1460;
    // Leaves room for a multiple of the scaled window's unit, so the next 3 octets shrink it.
    const ROOM: usize = 1008;
    let data = pattern(TCP_BUFFER);
    let mut peer = Peer::listen(TCP_BUFFER);
    let isn = TcpSeqNumber(1000);
    let syn = TcpRepr {
        window_scale: Some(0),
        max_seg_size: Some(MSS as u16),
        ..peer_segment(TcpControl::Syn, isn, None, &[])
    };
    let syn_ack = peer.deliver(&syn).unwrap();
    let shift = syn_ack.window_scale.unwrap();
    let start = isn + 1;
    let ack = Some(syn_ack.seq + 1);
    peer.deliver(&peer_segment(TcpControl::None, start, ack, &[]));
    let mut sent = 0;
    let mut reply = None;
    for chunk in data[..TCP_BUFFER - ROOM].chunks(MSS) {
        reply = peer.deliver(&peer_segment(TcpControl::None, start + sent, ack, chunk));
        sent += chunk.len();
    }
    let offered = reply.unwrap().right_edge(shift);
    let small = &data[sent..sent + 3];
    let shrunk = peer
        .deliver(&peer_segment(TcpControl::None, start + sent, ack, small))
        .unwrap()
        .right_edge(shift);
    sent += small.len();
    assert_eq!(offered, start + TCP_BUFFER);
    assert!(
        shrunk < offered,
        "the window did not shrink: {shrunk:?} >= {offered:?}"
    );

    // The peer still fills the window offered first, so its last octets and FIN overrun.
    let tail = &data[sent..];
    let trimmed = peer
        .deliver(&peer_segment(TcpControl::Fin, start + sent, ack, tail))
        .unwrap();
    assert_eq!(trimmed.ack, shrunk);
    assert_eq!(peer.socket().state(), tcp::State::Established);

    let mut received = Vec::new();
    receive_all(peer.socket(), &mut received);
    peer.poll();
    let resend = &data[trimmed.ack - start..];
    peer.deliver(&peer_segment(TcpControl::Fin, trimmed.ack, ack, resend));
    receive_all(peer.socket(), &mut received);

    assert_eq!(peer.socket().state(), tcp::State::CloseWait);
    assert_eq!(received, data);
}

#[test]
fn test_parse_syn_opening_packet_gives_addresses() {
    let to_stack = Arc::new(Wire::default());
    let mut host = Host::new(Arc::clone(&to_stack), Arc::new(Wire::default()));
    host.connect(PORT);
    host.flush();
    let syn = to_stack.pop().unwrap();

    let tuple = parse_syn(&syn).unwrap();

    assert_eq!(tuple.remote.ip(), &HOST);
    assert_eq!(tuple.remote.port(), CLIENT_PORT);
    assert_eq!(tuple.local.ip(), &SERVICE);
    assert_eq!(tuple.local.port(), PORT);
}

#[test]
fn test_parse_syn_other_packet_gives_none() {
    assert!(parse_syn(&[0x45, 0, 0, 20]).is_none());
    assert!(parse_syn(&[]).is_none());
}

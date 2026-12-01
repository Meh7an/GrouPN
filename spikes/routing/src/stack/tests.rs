use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use smoltcp::{
    iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet},
    socket::tcp,
    time::Instant,
    wire::{HardwareAddress, IpAddress, IpCidr},
};

use super::{
    Config, Dispatch, PacketIo, Stats, Wake, device::QueueDevice, flow::Ends, is_udp, parse_syn,
    run,
};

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

/// Carries flows to `PORT` to one local target and refuses every other port.
#[derive(Debug)]
struct ToTarget {
    target: Option<SocketAddr>,
    runtime: tokio::runtime::Handle,
    seen: Mutex<Vec<SocketAddrV4>>,
}

impl Dispatch for ToTarget {
    fn tcp(&self, target: SocketAddrV4, ends: Ends) {
        self.seen.lock().unwrap().push(target);
        let Some(address) = self.target.filter(|_| target.port() == PORT) else {
            ends.refuse();
            return;
        };
        self.runtime.spawn(async move {
            let stream = tokio::net::TcpStream::connect(address).await.unwrap();
            ends.carry(stream, Vec::new()).await.unwrap();
        });
    }

    fn udp(&self, _packet: &[u8]) {}
}

/// A stack on its own thread behind an in-memory TUN, with a host on the other side.
struct Rig {
    host: Host,
    to_stack: Arc<Wire>,
    stop: Arc<AtomicBool>,
    stack: JoinHandle<io::Result<Stats>>,
    dispatch: Arc<ToTarget>,
    _runtime: tokio::runtime::Runtime,
}

impl Rig {
    fn start(target: Option<SocketAddr>) -> Self {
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
        };
        let dispatch = Arc::new(ToTarget {
            target,
            runtime: runtime.handle().clone(),
            seen: Mutex::new(Vec::new()),
        });
        let stack = {
            let mut tun = MemoryTun {
                to_stack: Arc::clone(&to_stack),
                to_host: Arc::clone(&to_host),
            };
            let waker: Arc<dyn Wake> = Arc::new(WireWaker(Arc::clone(&to_stack)));
            let dispatch = Arc::clone(&dispatch);
            let stop = Arc::clone(&stop);
            let (_udp_tx, udp_rx) = tokio::sync::mpsc::channel(1);
            thread::spawn(move || run(&mut tun, waker, &config, dispatch.as_ref(), udp_rx, &stop))
        };
        Self {
            host: Host::new(Arc::clone(&to_stack), to_host),
            to_stack,
            stop,
            stack,
            dispatch,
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
    let mut rig = Rig::start(Some(target_addr));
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
    let mut rig = Rig::start(Some(target_addr));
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
fn test_stack_refused_flow_is_reset_after_dispatch_sees_destination() {
    let mut rig = Rig::start(None);
    let handle = rig.host.connect(9);
    let started = std::time::Instant::now();
    while rig.host.socket(handle).state() != tcp::State::Closed {
        assert!(started.elapsed() < STALL_LIMIT, "no reset arrived");
        rig.host.step();
    }
    let seen = rig.dispatch.seen.lock().unwrap().clone();
    let stats = rig.finish();

    assert_eq!(seen, vec![SocketAddrV4::new(SERVICE, 9)]);
    assert_eq!(stats.flows_opened, 1);
}

#[test]
fn test_is_udp_tells_udp_from_tcp() {
    let mut udp = vec![
        0x45, 0, 0, 28, 0, 0, 0, 0, 64, 17, 0, 0, 10, 0, 0, 1, 10, 0, 0, 2,
    ];
    udp.extend_from_slice(&[0x30, 0x39, 0, 53, 0, 8, 0, 0]);
    let mut tcp = udp.clone();
    tcp[9] = 6;

    assert!(is_udp(&udp));
    assert!(!is_udp(&tcp));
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

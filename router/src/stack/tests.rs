use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use smoltcp::socket::tcp;
use tokio::{io::AsyncWriteExt, sync::mpsc, time::timeout};

use super::{
    Config, Dispatch, Engine, Stats,
    flow::{self, Ends},
    parse_syn, pump_down, run,
};
use crate::{
    fake::{Host, MemoryTun, STALL_LIMIT, Wire, WireWaker, receive_all},
    packet,
    platform::Wake,
    router::{Limits, TUN},
};

const SERVICE: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 1);
const PORT: u16 = 7001;
const MTU: usize = 1500;

/// Carries flows to `PORT` to one local target and refuses every other port.
#[derive(Debug)]
struct ToTarget {
    target: Option<SocketAddr>,
    runtime: tokio::runtime::Handle,
    seen: Mutex<Vec<SocketAddr>>,
}

impl Dispatch for ToTarget {
    fn tcp(&self, _client: SocketAddr, target: SocketAddr, ends: Ends) {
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

    fn packet(&self, packet: &[u8]) -> bool {
        packet::is_udp_v4(packet)
    }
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
        Self::with_limits(target, Limits::DESKTOP)
    }

    fn with_limits(target: Option<SocketAddr>, limits: Limits) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let to_stack = Arc::new(Wire::default());
        let to_host = Arc::new(Wire::default());
        let stop = Arc::new(AtomicBool::new(false));
        let config = config(limits);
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
            let (_tx, injected) = tokio::sync::mpsc::channel(1);
            thread::spawn(move || run(&mut tun, waker, &config, dispatch.as_ref(), injected, &stop))
        };
        Self {
            host: Host::new(Arc::clone(&to_stack), to_host, MTU),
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

fn config(limits: Limits) -> Config {
    Config {
        mtu: MTU,
        address: TUN.resolver,
        prefix_len: TUN.prefix_len,
        limits,
    }
}

/// Limits as small as a phone's, or smaller, so that every flow meets them.
const TIGHT: Limits = Limits {
    tcp_buffer: 8 * 1024,
    piece: 4 * 1024,
    pieces: 2,
    ..Limits::DESKTOP
};

#[tokio::test]
async fn test_flow_nobody_reads_holds_no_more_than_its_limits_say() {
    let waker: Arc<dyn Wake> = Arc::new(WireWaker(Arc::default()));
    let (mut bridge, ends) = flow::pair(&waker, &TIGHT);
    let (near, mut far) = tokio::io::duplex(TIGHT.piece);
    let carrying = tokio::spawn(ends.carry(near, Vec::new()));

    let mut taken = 0;
    while let Ok(sent) = timeout(Duration::from_millis(300), far.write(&[7; 64])).await {
        taken += sent.unwrap();
    }

    // The waiting pieces, the one read last, and what the pipe itself holds.
    assert!(taken <= (TIGHT.pieces + 2) * TIGHT.piece, "took {taken}");
    let first = bridge.down.recv().await.unwrap();
    assert!(first.len() <= TIGHT.piece);
    carrying.abort();
}

fn service(port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(SERVICE, port)
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index % 251) as u8).collect()
}

#[test]
fn test_stack_forwarded_flow_carries_both_directions_and_closes() {
    for limits in [Limits::DESKTOP, TIGHT] {
        carry_both_directions(limits);
    }
}

fn carry_both_directions(limits: Limits) {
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
    let mut rig = Rig::with_limits(Some(target_addr), limits);
    let handle = rig.host.connect(service(PORT));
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
    let handle = rig.host.connect(service(PORT));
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
    let handle = rig.host.connect(service(9));
    let started = std::time::Instant::now();
    while rig.host.socket(handle).state() != tcp::State::Closed {
        assert!(started.elapsed() < STALL_LIMIT, "no reset arrived");
        rig.host.step();
    }
    let seen = rig.dispatch.seen.lock().unwrap().clone();
    let stats = rig.finish();

    assert_eq!(seen, [SocketAddr::V4(service(9))]);
    assert_eq!(stats.flows_opened, 1);
}

/// Holds the last flow's ends for the test to end itself.
#[derive(Debug, Default)]
struct Keep(Mutex<Option<Ends>>);

impl Dispatch for Keep {
    fn tcp(&self, _client: SocketAddr, _target: SocketAddr, ends: Ends) {
        *self.0.lock().unwrap() = Some(ends);
    }

    fn packet(&self, _packet: &[u8]) -> bool {
        false
    }
}

#[test]
fn test_stack_flow_refused_after_the_reset_check_is_reset_not_closed() {
    let to_stack = Arc::new(Wire::default());
    let to_host = Arc::new(Wire::default());
    let mut tun = MemoryTun {
        to_stack: Arc::clone(&to_stack),
        to_host: Arc::clone(&to_host),
    };
    let waker: Arc<dyn Wake> = Arc::new(WireWaker(Arc::clone(&to_stack)));
    let mut engine = Engine::new(&config(Limits::DESKTOP), waker);
    let dispatch = Keep::default();
    let (_tx, mut injected) = mpsc::channel(1);
    let mut host = Host::new(to_stack, to_host, MTU);
    host.connect(service(PORT));
    let ends = host.until(|_| {
        engine.turn(&mut tun, &dispatch, &mut injected).unwrap();
        dispatch.0.lock().unwrap().take()
    });

    // The task refuses between the stack's reset check and its look at the download channel.
    ends.refuse();
    let (&handle, flow) = engine.flows.iter_mut().next().unwrap();
    let socket = engine.sockets.get_mut::<tcp::Socket>(handle);
    pump_down(socket, flow.bridge.as_mut().unwrap());

    assert_eq!(
        socket.state(),
        tcp::State::Closed,
        "a FIN would end it cleanly"
    );
}

#[test]
fn test_stack_drops_connections_past_its_limit() {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let limits = Limits {
        max_flows: 1,
        ..Limits::DESKTOP
    };
    let mut rig = Rig::with_limits(Some(target.local_addr().unwrap()), limits);
    let first = rig.host.connect(service(PORT));
    rig.host
        .until(|host| host.socket(first).may_send().then_some(()));

    let second = rig.host.connect(service(PORT));
    rig.settle();

    assert!(!rig.host.socket(second).may_send());
    assert!(rig.host.socket(first).may_send());
    let stats = rig.finish();
    assert_eq!(stats.flows_opened, 1);
    assert!(stats.flows_dropped >= 1);
}

#[test]
fn test_parse_syn_opening_packet_gives_addresses() {
    let to_stack = Arc::new(Wire::default());
    let mut host = Host::new(Arc::clone(&to_stack), Arc::new(Wire::default()), MTU);
    host.connect(service(PORT));
    host.flush();
    let syn = to_stack.pop().unwrap();

    let tuple = parse_syn(&syn).unwrap();

    assert_eq!(tuple.remote.ip(), TUN.address);
    assert_eq!(tuple.local, SocketAddr::V4(service(PORT)));
    let v6 = parse_syn(&packet::tests::syn_v6(53)).unwrap();
    assert_eq!(v6.local.port(), 53);
    assert!(v6.local.is_ipv6());
}

#[test]
fn test_parse_syn_other_packet_gives_none() {
    assert!(parse_syn(&[0x45, 0, 0, 20]).is_none());
    assert!(parse_syn(&[]).is_none());
    assert!(parse_syn(&packet::tests::datagram_v6(53, b"x")).is_none());
}

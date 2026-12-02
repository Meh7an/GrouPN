//! Loopback tests of the Rust client and server, and of each against the Go wgframe, with fake
//! WireGuard peers at both ends.
//!
//! Interop tests read the Go binary's path from `WGFRAME_GO_BIN` and are ignored by default.

use std::{
    convert::Infallible,
    env,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, UdpSocket},
    sync::mpsc,
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};
use wgframe::{Client, ClientConfig, Error, Server, ServerConfig};

const LOCALHOST: Ipv4Addr = Ipv4Addr::LOCALHOST;
const TEST_SOCKET_BUFFER: usize = 2 << 20;
const MAX_DATAGRAM: usize = 65535;
/// A WireGuard datagram at MTU 60000: the packet plus 32 bytes of transport header and tag.
const MTU_DATAGRAM: usize = 60032;
const SIZES: [usize; 4] = [1, 1420, 9000, MTU_DATAGRAM];
const REPLY_WAIT: Duration = Duration::from_secs(5);
const RESEND_INTERVAL: Duration = Duration::from_millis(200);
/// The Go server's per-stream UDP read deadline, also the Rust server's default.
const GO_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
/// The Rust client's default stall timeout.
const NORMAL_STALL: Duration = Duration::from_secs(15);
const SHORT_IDLE: Duration = Duration::from_millis(300);
const SHORT_STALL: Duration = Duration::from_millis(300);

/// A spawned task that is aborted when the test drops it.
struct Background<T>(JoinHandle<T>);

impl<T: Send + 'static> Background<T> {
    fn spawn(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self(tokio::spawn(future))
    }

    fn is_running(&self) -> bool {
        !self.0.is_finished()
    }
}

impl<T> Drop for Background<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Stands in for the server's WireGuard: echoes each datagram to its sender, the way WireGuard
/// answers its peer's latest endpoint, and reports every datagram with its source.
struct EchoPeer {
    addr: SocketAddr,
    received: mpsc::UnboundedReceiver<(Vec<u8>, SocketAddr)>,
    _task: Background<()>,
}

impl EchoPeer {
    fn bind() -> Self {
        let socket = bind_udp();
        let addr = socket.local_addr().expect("echo peer address");
        let (report, received) = mpsc::unbounded_channel();
        let task = Background::spawn(async move {
            let mut buf = vec![0; MAX_DATAGRAM];
            loop {
                let (len, from) = match socket.recv_from(&mut buf).await {
                    Ok(received) => received,
                    Err(error) if is_icmp_report(&error) => continue,
                    Err(error) => panic!("echo peer receive failed: {error}"),
                };
                let _ = report.send((buf[..len].to_vec(), from));
                let _ = socket.send_to(&buf[..len], from).await;
            }
        });
        Self {
            addr,
            received,
            _task: task,
        }
    }

    /// Drops what was reported so far and returns the source of the last datagram.
    fn clear(&mut self) -> Option<SocketAddr> {
        let mut last = None;
        while let Ok((_, from)) = self.received.try_recv() {
            last = Some(from);
        }
        last
    }
}

/// Stands in for a proxy whose far side went one-way: it accepts streams and reads them, but
/// never sends anything back.
struct SilentUpstream {
    addr: SocketAddr,
    accepted: Arc<AtomicUsize>,
    _task: Background<()>,
}

impl SilentUpstream {
    async fn bind() -> Self {
        let listener = TcpListener::bind((LOCALHOST, 0))
            .await
            .expect("bind silent upstream");
        let addr = listener.local_addr().expect("silent upstream address");
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        let task = Background::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    continue;
                };
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut sink = vec![0; 1 << 16];
                    while matches!(stream.read(&mut sink).await, Ok(len) if len > 0) {}
                });
            }
        });
        Self {
            addr,
            accepted,
            _task: task,
        }
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

/// A child process that is killed when the test ends, so a test only ever kills what it spawned.
struct Spawned(Child);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn go_binary() -> Option<PathBuf> {
    let path = env::var_os("WGFRAME_GO_BIN").map(PathBuf::from);
    if path.is_none() {
        eprintln!("skipped: set WGFRAME_GO_BIN to the Go wgframe binary");
    }
    path
}

fn spawn_go(binary: &PathBuf, args: &[&str]) -> Spawned {
    let child = Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the Go wgframe");
    Spawned(child)
}

fn spawn_go_server(binary: &PathBuf, wireguard: SocketAddr) -> (SocketAddr, Spawned) {
    let frame = SocketAddr::from((LOCALHOST, free_tcp_port()));
    let args = [
        "server",
        "-tcp",
        &frame.to_string(),
        "-udp",
        &wireguard.to_string(),
    ];
    (frame, spawn_go(binary, &args))
}

fn spawn_go_client(binary: &PathBuf, upstream: SocketAddr) -> (SocketAddr, Spawned) {
    let client_udp = SocketAddr::from((LOCALHOST, free_udp_port()));
    let args = [
        "client",
        "-udp",
        &client_udp.to_string(),
        "-tcp",
        &upstream.to_string(),
    ];
    (client_udp, spawn_go(binary, &args))
}

async fn start_server(
    wireguard: SocketAddr,
    idle_timeout: Duration,
) -> (SocketAddr, Background<Infallible>) {
    let mut config = ServerConfig::new((LOCALHOST, 0).into(), wireguard);
    config.udp_idle_timeout = idle_timeout;
    let server = Server::bind(config).await.expect("bind the server");
    let addr = server.local_addr().expect("server address");
    (addr, Background::spawn(server.run()))
}

async fn start_client(
    upstream: SocketAddr,
    stall_timeout: Duration,
) -> (SocketAddr, Background<Result<Infallible, Error>>) {
    let mut config = ClientConfig::new((LOCALHOST, 0).into(), upstream);
    config.stall_timeout = stall_timeout;
    let client = Client::bind(config).await.expect("bind the client");
    let addr = client.local_addr().expect("client address");
    (addr, Background::spawn(client.run()))
}

/// Binds a loopback UDP socket with buffers large enough for MTU 60000 datagrams on every OS
/// (macOS caps a datagram at the send buffer size).
fn bind_udp() -> UdpSocket {
    let socket =
        Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).expect("create UDP socket");
    let _ = socket.set_recv_buffer_size(TEST_SOCKET_BUFFER);
    let _ = socket.set_send_buffer_size(TEST_SOCKET_BUFFER);
    socket
        .set_nonblocking(true)
        .expect("set UDP socket nonblocking");
    socket
        .bind(&SocketAddr::from((LOCALHOST, 0)).into())
        .expect("bind UDP socket");
    UdpSocket::from_std(socket.into()).expect("register UDP socket")
}

fn free_tcp_port() -> u16 {
    let listener = std::net::TcpListener::bind((LOCALHOST, 0)).expect("bind TCP probe");
    listener.local_addr().expect("TCP probe address").port()
}

fn free_udp_port() -> u16 {
    let socket = std::net::UdpSocket::bind((LOCALHOST, 0)).expect("bind UDP probe");
    socket.local_addr().expect("UDP probe address").port()
}

/// Reports whether a receive error is a delayed ICMP error from an earlier send, which Windows
/// surfaces on the next receive.
fn is_icmp_report(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
    )
}

fn payload(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| seed.wrapping_add(i as u8)).collect()
}

fn handshake_initiation() -> Vec<u8> {
    let mut datagram = vec![0; 148];
    datagram[0] = 1;
    datagram
}

fn transport_data() -> Vec<u8> {
    let mut datagram = vec![0; 100];
    datagram[0] = 4;
    datagram
}

async fn recv_from_within(socket: &UdpSocket, wait: Duration) -> Option<(Vec<u8>, SocketAddr)> {
    let deadline = Instant::now() + wait;
    let mut buf = vec![0; MAX_DATAGRAM];
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        match timeout(remaining, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, from))) => return Some((buf[..len].to_vec(), from)),
            Ok(Err(error)) if is_icmp_report(&error) => continue,
            Ok(Err(error)) => panic!("receive failed: {error}"),
            Err(_) => return None,
        }
    }
}

async fn recv_within(socket: &UdpSocket, wait: Duration) -> Option<Vec<u8>> {
    recv_from_within(socket, wait)
        .await
        .map(|(datagram, _)| datagram)
}

/// Sends `datagram` through the wgframe client at `target` until its echo comes back, because
/// the client may still be connecting.
async fn round_trip(node: &UdpSocket, target: SocketAddr, datagram: &[u8], wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        node.send_to(datagram, target)
            .await
            .expect("send to the wgframe client");
        let resend_at = Instant::now() + RESEND_INTERVAL;
        while let Some(reply) = recv_within(node, resend_at - Instant::now()).await {
            if reply == datagram {
                return true;
            }
        }
    }
    false
}

async fn assert_every_size_round_trips(node: &UdpSocket, client_udp: SocketAddr) {
    for (seed, size) in SIZES.into_iter().enumerate() {
        let datagram = payload(size, seed as u8);
        assert!(
            round_trip(node, client_udp, &datagram, REPLY_WAIT).await,
            "no echo for a {size}-byte datagram"
        );
    }
}

#[tokio::test]
async fn test_relay_datagrams_of_each_size_round_trip_intact() {
    let wireguard = EchoPeer::bind();
    let (frame, _server) = start_server(wireguard.addr, GO_IDLE_TIMEOUT).await;
    let (client_udp, _client) = start_client(frame, NORMAL_STALL).await;
    assert_every_size_round_trips(&bind_udp(), client_udp).await;
}

#[tokio::test]
async fn test_relay_burst_arrives_complete_and_in_order() {
    const BURST: u32 = 200;
    let mut wireguard = EchoPeer::bind();
    let (frame, _server) = start_server(wireguard.addr, GO_IDLE_TIMEOUT).await;
    let (client_udp, _client) = start_client(frame, NORMAL_STALL).await;
    let node = bind_udp();
    assert!(
        round_trip(&node, client_udp, b"warm up", REPLY_WAIT).await,
        "no echo"
    );
    wireguard.clear();

    let sent: Vec<Vec<u8>> = (0..BURST)
        .map(|n| {
            let mut datagram = vec![0; 100];
            datagram[..4].copy_from_slice(&n.to_be_bytes());
            datagram
        })
        .collect();
    for datagram in &sent {
        node.send_to(datagram, client_udp)
            .await
            .expect("send a burst datagram");
    }
    let mut received = Vec::new();
    while received.len() < sent.len() {
        match timeout(REPLY_WAIT, wireguard.received.recv()).await {
            Ok(Some((datagram, _))) => received.push(datagram),
            _ => break,
        }
    }
    assert_eq!(received, sent);
}

#[tokio::test]
async fn test_server_idle_timeout_closes_stream_and_client_resumes() {
    let mut wireguard = EchoPeer::bind();
    let (frame, _server) = start_server(wireguard.addr, SHORT_IDLE).await;
    let (client_udp, client) = start_client(frame, NORMAL_STALL).await;
    let node = bind_udp();
    assert!(
        round_trip(&node, client_udp, b"before idle", REPLY_WAIT).await,
        "no echo"
    );
    let old_source = wireguard.clear().expect("WireGuard saw the first stream");

    sleep(SHORT_IDLE * 5).await;
    assert!(
        round_trip(&node, client_udp, b"after idle", REPLY_WAIT).await,
        "no echo after the idle timeout"
    );
    let new_source = wireguard.clear().expect("WireGuard saw the new stream");
    assert_ne!(
        new_source, old_source,
        "the server kept the idle stream's socket"
    );
    assert!(client.is_running());
}

#[tokio::test]
async fn test_client_with_unanswered_handshakes_replaces_the_stream() {
    let upstream = SilentUpstream::bind().await;
    let (client_udp, _client) = start_client(upstream.addr, SHORT_STALL).await;
    let node = bind_udp();
    let deadline = Instant::now() + REPLY_WAIT;
    while upstream.accepted() < 2 && Instant::now() < deadline {
        node.send_to(&handshake_initiation(), client_udp)
            .await
            .expect("send an initiation");
        sleep(Duration::from_millis(50)).await;
    }
    assert!(
        upstream.accepted() >= 2,
        "the stalled stream was never replaced"
    );
}

#[tokio::test]
async fn test_client_status_counts_the_stalled_stream() {
    let upstream = SilentUpstream::bind().await;
    let mut config = ClientConfig::new((LOCALHOST, 0).into(), upstream.addr);
    config.stall_timeout = SHORT_STALL;
    let client = Client::bind(config).await.expect("bind the client");
    let client_udp = client.local_addr().expect("client address");
    let mut status = client.status();
    let _client = Background::spawn(client.run());
    let node = bind_udp();
    let deadline = Instant::now() + REPLY_WAIT;
    while status.borrow_and_update().stalls == 0 && Instant::now() < deadline {
        node.send_to(&handshake_initiation(), client_udp)
            .await
            .expect("send an initiation");
        sleep(Duration::from_millis(50)).await;
    }
    let seen = *status.borrow();
    assert!(seen.stalls >= 1, "no stall reported: {seen:?}");
    assert!(seen.opened >= 1, "no stream reported: {seen:?}");
}

#[tokio::test]
async fn test_client_with_unanswered_data_keeps_the_stream() {
    let upstream = SilentUpstream::bind().await;
    let (client_udp, _client) = start_client(upstream.addr, SHORT_STALL).await;
    let node = bind_udp();
    let connected_by = Instant::now() + REPLY_WAIT;
    while upstream.accepted() == 0 && Instant::now() < connected_by {
        sleep(Duration::from_millis(10)).await;
    }
    let deadline = Instant::now() + SHORT_STALL * 5;
    while Instant::now() < deadline {
        node.send_to(&transport_data(), client_udp)
            .await
            .expect("send a data datagram");
        sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(upstream.accepted(), 1);
}

#[tokio::test]
async fn test_client_after_wireguard_port_closes_keeps_serving_the_new_port() {
    let wireguard = bind_udp();
    let wireguard_addr = wireguard.local_addr().expect("WireGuard address");
    let (frame, _server) = start_server(wireguard_addr, GO_IDLE_TIMEOUT).await;
    let (client_udp, client) = start_client(frame, NORMAL_STALL).await;

    let old_node = bind_udp();
    old_node
        .send_to(b"hello", client_udp)
        .await
        .expect("send hello");
    let (_, stream) = recv_from_within(&wireguard, REPLY_WAIT)
        .await
        .expect("hello arrived");
    drop(old_node);
    wireguard
        .send_to(b"to a closed port", stream)
        .await
        .expect("send toward the closed port");
    sleep(Duration::from_millis(200)).await;

    let new_node = bind_udp();
    new_node
        .send_to(b"again", client_udp)
        .await
        .expect("send again");
    let (_, stream) = recv_from_within(&wireguard, REPLY_WAIT)
        .await
        .expect("the client stopped forwarding");
    wireguard
        .send_to(b"reply", stream)
        .await
        .expect("send the reply");
    assert_eq!(
        recv_within(&new_node, REPLY_WAIT).await.as_deref(),
        Some(&b"reply"[..])
    );
    assert!(client.is_running());
}

#[tokio::test]
async fn test_client_bind_on_a_taken_port_fails() {
    let taken = bind_udp();
    let config = ClientConfig::new(
        taken.local_addr().expect("taken address"),
        SocketAddr::from((LOCALHOST, 9)),
    );
    assert!(matches!(
        Client::bind(config).await,
        Err(Error::BindUdp { .. })
    ));
}

#[tokio::test]
#[ignore = "needs WGFRAME_GO_BIN"]
async fn test_interop_rust_client_with_go_server_round_trips() {
    let Some(go) = go_binary() else { return };
    let wireguard = EchoPeer::bind();
    let (frame, _server) = spawn_go_server(&go, wireguard.addr);
    let (client_udp, _client) = start_client(frame, NORMAL_STALL).await;
    assert_every_size_round_trips(&bind_udp(), client_udp).await;
}

#[tokio::test]
#[ignore = "needs WGFRAME_GO_BIN"]
async fn test_interop_go_client_with_rust_server_round_trips() {
    let Some(go) = go_binary() else { return };
    let wireguard = EchoPeer::bind();
    let (frame, _server) = start_server(wireguard.addr, GO_IDLE_TIMEOUT).await;
    let (client_udp, _client) = spawn_go_client(&go, frame);
    assert_every_size_round_trips(&bind_udp(), client_udp).await;
}

#[tokio::test]
#[ignore = "needs WGFRAME_GO_BIN"]
async fn test_interop_go_client_with_rust_server_resumes_after_idle_timeout() {
    let Some(go) = go_binary() else { return };
    let wireguard = EchoPeer::bind();
    let (frame, _server) = start_server(wireguard.addr, SHORT_IDLE).await;
    let (client_udp, _client) = spawn_go_client(&go, frame);
    let node = bind_udp();
    assert!(
        round_trip(&node, client_udp, b"before idle", REPLY_WAIT).await,
        "no echo"
    );
    sleep(SHORT_IDLE * 5).await;
    assert!(
        round_trip(&node, client_udp, b"after idle", REPLY_WAIT).await,
        "no echo after the idle timeout"
    );
}

#[tokio::test]
#[ignore = "needs WGFRAME_GO_BIN and runs for over 5 minutes"]
async fn test_go_server_after_idle_timeout_forwards_but_drops_replies() {
    let Some(go) = go_binary() else { return };
    let mut wireguard = EchoPeer::bind();
    let (frame, _server) = spawn_go_server(&go, wireguard.addr);
    let (client_udp, _client) = spawn_go_client(&go, frame);
    let node = bind_udp();
    assert!(
        round_trip(&node, client_udp, b"before idle", REPLY_WAIT).await,
        "no echo"
    );

    sleep(GO_IDLE_TIMEOUT + Duration::from_secs(10)).await;
    wireguard.clear();
    node.send_to(b"after idle", client_udp)
        .await
        .expect("send after idle");
    let forwarded = timeout(REPLY_WAIT, wireguard.received.recv()).await;
    assert!(
        matches!(forwarded, Ok(Some((ref datagram, _))) if datagram == b"after idle"),
        "the datagram after the idle period never reached WireGuard"
    );
    assert_eq!(
        recv_within(&node, REPLY_WAIT).await,
        None,
        "the reply came back"
    );
}

#[tokio::test]
#[ignore = "needs WGFRAME_GO_BIN and runs for over 5 minutes"]
async fn test_interop_rust_client_heals_a_one_way_go_server() {
    let Some(go) = go_binary() else { return };
    let wireguard = EchoPeer::bind();
    let (frame, _server) = spawn_go_server(&go, wireguard.addr);
    let (client_udp, client) = start_client(frame, Duration::from_secs(1)).await;
    let node = bind_udp();
    assert!(
        round_trip(&node, client_udp, b"before idle", REPLY_WAIT).await,
        "no echo"
    );

    sleep(GO_IDLE_TIMEOUT + Duration::from_secs(10)).await;
    assert!(
        round_trip(&node, client_udp, &handshake_initiation(), NORMAL_STALL).await,
        "the client never replaced the one-way stream"
    );
    assert!(client.is_running());
}

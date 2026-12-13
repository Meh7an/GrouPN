//! UDP for an authenticated client: the XUDP of a VLESS Mux stream, which the phones' sing-box app
//! sends its WireGuard through. One association carries datagrams for any destination. Each
//! distinct destination gets an outbound socket of its own, which takes replies from any source
//! (full cone); a reply names the address it came from, the destination as the client wrote it
//! when the answer came from there. Destinations follow TCP's rules ([`outbound::route_udp`]).

use std::{
    collections::HashMap,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::UdpSocket,
    sync::mpsc::{self, error::TrySendError},
    task::JoinHandle,
    time::{Instant, MissedTickBehavior, interval},
};
use tracing::debug;
use transport::{
    MAX_DATAGRAM, Target,
    server::{Datagram, UdpServerReader, UdpServerWriter},
};

use crate::outbound::{self, Refused};

/// How long a socket lives with no datagram in either direction: sing-box's default
/// `udp_timeout`.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
/// The most sockets one association keeps. A datagram for a further destination is dropped while
/// every socket is in use; the sockets idle past the timeout close first.
const MAX_SOCKETS: usize = 256;
/// Replies waiting for the stream; a full queue drops them, as a full UDP buffer does.
const REPLY_QUEUE: usize = 256;
const MIN_SWEEP: Duration = Duration::from_millis(10);

/// What an association may do.
#[derive(Debug, Clone, Copy)]
struct Limits {
    refuse_local: bool,
    wireguard: SocketAddr,
    idle: Duration,
    max_sockets: usize,
}

/// The mux session a datagram came on, and the destination its client wrote.
type Key = (u16, Target);

/// What a socket's task tells the association.
enum Event {
    Reply {
        key: Key,
        source: Target,
        payload: Vec<u8>,
    },
    Closed(Key),
}

/// An outbound socket and the task that reads it.
struct Socket {
    socket: Arc<UdpSocket>,
    peer: SocketAddr,
    last_used: Instant,
    task: JoinHandle<()>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Serves one client's XUDP association on `stream`, a Mux stream after its VLESS request (and
/// Vision, if the client used it), until the client ends it or the stream does. Loopback and
/// unspecified destinations are refused when `refuse_local` is set, except the hub's WireGuard at
/// `wireguard`, which the phones' WireGuard endpoints are addressed to. A refused destination
/// ends the association, as TCP's ends its stream; a domain with no IPv4 address or a failed
/// lookup only loses its datagram. A lookup holds up the association's other datagrams.
///
/// # Errors
/// When a destination is refused, the client reset the association or sent bytes that are not
/// frames, or the stream failed.
pub(crate) async fn serve<S>(stream: S, refuse_local: bool, wireguard: SocketAddr) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let limits = Limits {
        refuse_local,
        wireguard,
        idle: IDLE_TIMEOUT,
        max_sockets: MAX_SOCKETS,
    };
    run(stream, limits).await
}

async fn run<S>(stream: S, limits: Limits) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let (reader, writer) = tokio::io::split(stream);
    let mut reader = UdpServerReader::new(reader);
    let mut writer = UdpServerWriter::new(writer);
    let result = Association::new(limits).run(&mut reader, &mut writer).await;
    let _ = writer.shutdown().await;
    result
}

struct Association {
    limits: Limits,
    sockets: HashMap<Key, Socket>,
    events: mpsc::Sender<Event>,
    replies: mpsc::Receiver<Event>,
}

impl Association {
    fn new(limits: Limits) -> Self {
        let (events, replies) = mpsc::channel(REPLY_QUEUE);
        Self {
            limits,
            sockets: HashMap::new(),
            events,
            replies,
        }
    }

    async fn run<R, W>(
        &mut self,
        reader: &mut UdpServerReader<R>,
        writer: &mut UdpServerWriter<W>,
    ) -> io::Result<()>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut sweep = interval((self.limits.idle / 4).max(MIN_SWEEP));
        sweep.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                datagram = reader.recv() => match datagram? {
                    Some(datagram) => self.forward(datagram).await?,
                    None => return Ok(()),
                },
                Some(event) = self.replies.recv() => self.reply(event, writer).await?,
                _ = sweep.tick() => self.sweep(),
            }
        }
    }

    /// Sends a client's datagram out of the socket of its destination, opening one if needed.
    async fn forward(&mut self, datagram: Datagram) -> io::Result<()> {
        let key = (datagram.session, datagram.target);
        if let Some(open) = self.sockets.get_mut(&key) {
            open.last_used = Instant::now();
            send(&open.socket, &datagram.payload, open.peer).await;
            return Ok(());
        }
        if self.sockets.len() >= self.limits.max_sockets {
            self.sweep();
        }
        if self.sockets.len() >= self.limits.max_sockets {
            debug!(destination = %key.1, "a UDP datagram was dropped: every socket is in use");
            return Ok(());
        }
        let route = outbound::route_udp(&key.1, self.limits.refuse_local, self.limits.wireguard);
        let peer = match route.await {
            Ok(peer) => peer,
            Err(Refused::Local) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    Refused::Local,
                ));
            }
            Err(refused) => {
                debug!(destination = %key.1, %refused, "a UDP datagram was dropped");
                return Ok(());
            }
        };
        let local = match peer {
            SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
        };
        let socket = match UdpSocket::bind(local).await {
            Ok(socket) => Arc::new(socket),
            Err(error) => {
                debug!(%error, "a UDP socket could not be opened");
                return Ok(());
            }
        };
        send(&socket, &datagram.payload, peer).await;
        let task = tokio::spawn(receive(
            key.clone(),
            peer,
            Arc::clone(&socket),
            self.events.clone(),
        ));
        let last_used = Instant::now();
        self.sockets.insert(
            key,
            Socket {
                socket,
                peer,
                last_used,
                task,
            },
        );
        Ok(())
    }

    /// Passes a socket's reply on to the client, or closes the socket whose task ended.
    async fn reply<W>(&mut self, event: Event, writer: &mut UdpServerWriter<W>) -> io::Result<()>
    where
        W: AsyncWrite + Unpin,
    {
        match event {
            Event::Reply {
                key,
                source,
                payload,
            } => {
                let Some(open) = self.sockets.get_mut(&key) else {
                    return Ok(());
                };
                open.last_used = Instant::now();
                writer.send(key.0, &source, &payload).await
            }
            Event::Closed(key) => {
                self.sockets.remove(&key);
                Ok(())
            }
        }
    }

    /// Closes the sockets that have been idle for too long.
    fn sweep(&mut self) {
        let now = Instant::now();
        let idle = self.limits.idle;
        self.sockets
            .retain(|_, open| now.duration_since(open.last_used) < idle);
    }
}

async fn send(socket: &UdpSocket, payload: &[u8], peer: SocketAddr) {
    if let Err(error) = socket.send_to(payload, peer).await {
        debug!(%error, "a UDP datagram was not sent");
    }
}

/// Reads one socket and queues what arrives, from any source, for the client.
async fn receive(key: Key, peer: SocketAddr, socket: Arc<UdpSocket>, events: mpsc::Sender<Event>) {
    let mut buffer = vec![0; MAX_DATAGRAM + 1];
    loop {
        let (len, from) = match socket.recv_from(&mut buffer).await {
            Ok(received) => received,
            // Windows reports an ICMP port-unreachable to an earlier send this way.
            Err(error) if error.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(error) => {
                debug!(%error, "a UDP socket failed");
                let _ = events.send(Event::Closed(key)).await;
                return;
            }
        };
        if len == 0 || len > MAX_DATAGRAM {
            continue;
        }
        let source = if from == peer {
            key.1.clone()
        } else {
            Target::from(from)
        };
        let reply = Event::Reply {
            key: key.clone(),
            source,
            payload: buffer[..len].to_vec(),
        };
        if let Err(TrySendError::Closed(_)) = events.try_send(reply) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
        time::{sleep, timeout},
    };

    use shared::method::WG_PORT;

    use super::*;

    const STATUS_NEW: u8 = 1;
    const STATUS_KEEP: u8 = 2;
    const STATUS_END: u8 = 3;
    const STATUS_KEEP_ALIVE: u8 = 4;
    const WAIT: Duration = Duration::from_secs(5);

    /// Where a client's datagram goes.
    #[derive(Debug, Clone, Copy)]
    enum Destination {
        Address(SocketAddr),
        Name(&'static str, u16),
    }

    /// The port and typed address VLESS and XUDP write.
    fn address(destination: Destination) -> Vec<u8> {
        let (port, kind, host) = match destination {
            Destination::Address(SocketAddr::V4(address)) => {
                (address.port(), vec![1], address.ip().octets().to_vec())
            }
            Destination::Address(SocketAddr::V6(address)) => {
                (address.port(), vec![3], address.ip().octets().to_vec())
            }
            Destination::Name(name, port) => {
                (port, vec![2, name.len() as u8], name.as_bytes().to_vec())
            }
        };
        [port.to_be_bytes().to_vec(), kind, host].concat()
    }

    /// A frame as the sing-box app writes it: session, status, data, UDP, address, datagram.
    fn frame(session: u16, status: u8, destination: Destination, payload: &[u8]) -> Vec<u8> {
        let mut metadata = session.to_be_bytes().to_vec();
        metadata.extend([status, 1, 2]);
        metadata.extend(address(destination));
        let mut out = (metadata.len() as u16).to_be_bytes().to_vec();
        out.extend(metadata);
        out.extend((payload.len() as u16).to_be_bytes());
        out.extend(payload);
        out
    }

    fn at(address: SocketAddr) -> Destination {
        Destination::Address(address)
    }

    /// A reply: its session, the network and address it names, and its datagram.
    #[derive(Debug, PartialEq, Eq)]
    struct Reply {
        session: u16,
        source: Vec<u8>,
        payload: Vec<u8>,
    }

    fn reply(session: u16, source: Destination, payload: &[u8]) -> Reply {
        Reply {
            session,
            source: [&[2][..], &address(source)].concat(),
            payload: payload.to_vec(),
        }
    }

    async fn read_reply(stream: &mut DuplexStream) -> Reply {
        timeout(WAIT, async {
            let mut len = [0; 2];
            stream.read_exact(&mut len).await.unwrap();
            let mut metadata = vec![0; usize::from(u16::from_be_bytes(len))];
            stream.read_exact(&mut metadata).await.unwrap();
            // Session, status Keep, option Data, then the network and address.
            assert_eq!(metadata[2..4], [STATUS_KEEP, 1], "{metadata:?}");
            stream.read_exact(&mut len).await.unwrap();
            let mut payload = vec![0; usize::from(u16::from_be_bytes(len))];
            stream.read_exact(&mut payload).await.unwrap();
            Reply {
                session: u16::from_be_bytes([metadata[0], metadata[1]]),
                source: metadata[4..].to_vec(),
                payload,
            }
        })
        .await
        .expect("a reply came in time")
    }

    /// A UDP socket on loopback that reports what it receives and, when `echo`, sends it back.
    fn peer(echo: bool) -> (SocketAddr, mpsc::UnboundedReceiver<(Vec<u8>, SocketAddr)>) {
        let socket = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let socket = UdpSocket::from_std(socket).unwrap();
        let (seen, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut buffer = vec![0; 65_535];
            while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
                if echo {
                    let _ = socket.send_to(&buffer[..len], from).await;
                }
                let _ = seen.send((buffer[..len].to_vec(), from));
            }
        });
        (address, received)
    }

    fn limits(refuse_local: bool) -> Limits {
        Limits {
            refuse_local,
            wireguard: SocketAddr::from((Ipv4Addr::LOCALHOST, WG_PORT)),
            idle: Duration::from_secs(60),
            max_sockets: 16,
        }
    }

    /// The client's end of a stream served with `limits`, and the serving task.
    fn start(limits: Limits) -> (DuplexStream, JoinHandle<io::Result<()>>) {
        let (client, server) = tokio::io::duplex(1 << 20);
        (client, tokio::spawn(run(server, limits)))
    }

    async fn ended(served: JoinHandle<io::Result<()>>) -> io::Result<()> {
        timeout(WAIT, served)
            .await
            .expect("the association ended in time")
            .unwrap()
    }

    #[tokio::test]
    async fn test_echoes_many_datagrams_and_names_their_destination() {
        let (target, _) = peer(true);
        let (mut client, served) = start(limits(false));
        let mut sent = 0;
        for batch in 0..20_usize {
            let mut payloads = Vec::new();
            for i in 0..15_usize {
                let len = 1 + (batch * 15 + i) * 25 % MAX_DATAGRAM;
                payloads.push(vec![(batch + i) as u8; len]);
            }
            for payload in &payloads {
                let status = if sent == 0 { STATUS_NEW } else { STATUS_KEEP };
                client
                    .write_all(&frame(0, status, at(target), payload))
                    .await
                    .unwrap();
                sent += 1;
            }
            for payload in &payloads {
                assert_eq!(read_reply(&mut client).await, reply(0, at(target), payload));
            }
        }
        assert_eq!(sent, 300);
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_resolves_a_domain_and_names_it_in_the_reply() {
        let (target, _) = peer(true);
        let name = Destination::Name("localhost", target.port());
        let (mut client, served) = start(limits(false));
        client
            .write_all(&frame(4, STATUS_NEW, name, b"by name"))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut client).await, reply(4, name, b"by name"));
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_a_reply_from_another_source_reaches_the_client_as_full_cone() {
        let (target, mut received) = peer(false);
        let (mut client, served) = start(limits(false));
        client
            .write_all(&frame(0, STATUS_NEW, at(target), b"open"))
            .await
            .unwrap();
        let (_, mapped) = timeout(WAIT, received.recv()).await.unwrap().unwrap();
        let (other, mut other_received) = peer(false);
        let stranger = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        stranger.send_to(b"unsolicited", mapped).await.unwrap();
        let from = stranger.local_addr().unwrap();
        assert_eq!(
            read_reply(&mut client).await,
            reply(0, at(from), b"unsolicited")
        );
        // The socket still serves its destination, and a different one gets another socket.
        client
            .write_all(&frame(0, STATUS_KEEP, at(other), b"second"))
            .await
            .unwrap();
        let (payload, second) = timeout(WAIT, other_received.recv()).await.unwrap().unwrap();
        assert_eq!(payload, b"second");
        assert_ne!(second, mapped);
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_a_loopback_destination_is_refused_and_ends_the_association() {
        let (target, mut received) = peer(true);
        let (mut client, served) = start(limits(true));
        client
            .write_all(&frame(0, STATUS_NEW, at(target), b"hello"))
            .await
            .unwrap();
        let error = ended(served).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let mut rest = Vec::new();
        timeout(WAIT, client.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert!(rest.is_empty());
        sleep(Duration::from_millis(100)).await;
        assert!(received.try_recv().is_err());
    }

    #[tokio::test]
    async fn test_only_the_hubs_wireguard_is_reachable_on_loopback() {
        let (wireguard, _) = peer(true);
        let (other, mut other_received) = peer(true);
        let mut allowing = limits(true);
        allowing.wireguard = wireguard;
        let (mut client, served) = start(allowing);
        client
            .write_all(&frame(0, STATUS_NEW, at(wireguard), b"handshake"))
            .await
            .unwrap();
        assert_eq!(
            read_reply(&mut client).await,
            reply(0, at(wireguard), b"handshake")
        );
        client
            .write_all(&frame(0, STATUS_KEEP, at(other), b"probe"))
            .await
            .unwrap();
        assert_eq!(
            ended(served).await.unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(other_received.try_recv().is_err());
    }

    #[tokio::test]
    async fn test_an_idle_socket_closes_and_an_active_one_stays() {
        let (target, mut received) = peer(true);
        let mut short = limits(false);
        short.idle = Duration::from_millis(300);
        let (mut client, served) = start(short);
        let mut ports = Vec::new();
        for i in 0..6_u8 {
            let status = if i == 0 { STATUS_NEW } else { STATUS_KEEP };
            client
                .write_all(&frame(0, status, at(target), &[i]))
                .await
                .unwrap();
            assert_eq!(read_reply(&mut client).await, reply(0, at(target), &[i]));
            ports.push(received.recv().await.unwrap().1.port());
            sleep(Duration::from_millis(100)).await;
        }
        assert!(ports.iter().all(|port| *port == ports[0]), "{ports:?}");
        sleep(Duration::from_millis(900)).await;
        client
            .write_all(&frame(0, STATUS_KEEP, at(target), b"late"))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut client).await, reply(0, at(target), b"late"));
        let (_, from) = received.recv().await.unwrap();
        assert_ne!(from.port(), ports[0]);
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_an_end_frame_ends_the_association_and_closes_the_stream() {
        let (target, _) = peer(true);
        let (mut client, served) = start(limits(false));
        client
            .write_all(&frame(0, STATUS_NEW, at(target), b"one"))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut client).await, reply(0, at(target), b"one"));
        let end = [0, 4, 0, 0, STATUS_END, 0];
        client.write_all(&end).await.unwrap();
        ended(served).await.unwrap();
        let mut rest = Vec::new();
        timeout(WAIT, client.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn test_the_end_of_the_stream_ends_the_association() {
        let (client, served) = start(limits(false));
        drop(client);
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_bytes_that_are_not_frames_end_the_association_with_an_error() {
        let (mut client, served) = start(limits(false));
        client.write_all(&[0, 1, 0]).await.unwrap();
        assert_eq!(
            ended(served).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[tokio::test]
    async fn test_a_full_association_drops_datagrams_for_further_destinations() {
        let (first, _) = peer(true);
        let (second, _) = peer(true);
        let (third, mut third_received) = peer(true);
        let mut small = limits(false);
        small.max_sockets = 2;
        let (mut client, served) = start(small);
        for (i, destination) in [first, second].into_iter().enumerate() {
            let status = if i == 0 { STATUS_NEW } else { STATUS_KEEP };
            client
                .write_all(&frame(0, status, at(destination), b"in"))
                .await
                .unwrap();
            let expected = reply(0, at(destination), b"in");
            assert_eq!(read_reply(&mut client).await, expected);
        }
        client
            .write_all(&frame(0, STATUS_KEEP, at(third), b"dropped"))
            .await
            .unwrap();
        client
            .write_all(&frame(0, STATUS_KEEP, at(first), b"still"))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut client).await, reply(0, at(first), b"still"));
        assert!(third_received.try_recv().is_err());
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }

    #[tokio::test]
    async fn test_keepalives_and_datagrams_over_the_limit_are_skipped() {
        let (target, mut received) = peer(true);
        let (mut client, served) = start(limits(false));
        client
            .write_all(&[0, 4, 0, 0, STATUS_KEEP_ALIVE, 0])
            .await
            .unwrap();
        let too_long = vec![1; MAX_DATAGRAM + 1];
        client
            .write_all(&frame(0, STATUS_NEW, at(target), &too_long))
            .await
            .unwrap();
        let exact = vec![2; MAX_DATAGRAM];
        client
            .write_all(&frame(0, STATUS_KEEP, at(target), &exact))
            .await
            .unwrap();
        assert_eq!(read_reply(&mut client).await, reply(0, at(target), &exact));
        let (seen, _) = timeout(WAIT, received.recv()).await.unwrap().unwrap();
        assert_eq!(seen, exact);
        assert!(received.try_recv().is_err());
        client.shutdown().await.unwrap();
        ended(served).await.unwrap();
    }
}

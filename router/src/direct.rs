//! The direct way out, on the physical interface: a destination the TUN routes in cannot loop back
//! into it, and names are asked of the physical network's own resolvers. A pinned service's
//! sockets are made here too, but bound to the WireGuard interface instead.

use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpSocket, TcpStream, UdpSocket},
    time::timeout,
};

use crate::{
    dns::{self, Query},
    platform::Platform,
};

const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one resolver has to answer before the next is asked.
const RESOLVER_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_MESSAGE: usize = 65_535;

/// Connects on the network adapter with interface `adapter`, or on the device-wide path for
/// `None`, as every function here that takes one does.
///
/// # Errors
///
/// Socket, bind or connect errors, or a timeout.
pub async fn tcp(
    platform: &impl Platform,
    adapter: Option<u32>,
    target: SocketAddr,
) -> io::Result<TcpStream> {
    let bind = Bind::leaving_by(adapter);
    let socket = socket(platform, target, Type::STREAM, Protocol::TCP, bind)?;
    connect_tcp(socket, target).await
}

/// # Errors
///
/// Socket, bind or connect errors.
pub async fn udp(
    platform: &impl Platform,
    adapter: Option<u32>,
    target: SocketAddr,
) -> io::Result<UdpSocket> {
    let bind = Bind::leaving_by(adapter);
    let socket = socket(platform, target, Type::DGRAM, Protocol::UDP, bind)?;
    connect_udp(socket, target).await
}

/// A TCP socket for a pinned service, bound to the WireGuard interface, not yet connected. The
/// pinned address is an IPv4 overlay address, so there is no IPv6 form.
///
/// # Errors
///
/// Socket or bind errors; the bind is [`Platform::bind_overlay`].
pub fn overlay_tcp(platform: &impl Platform, target: SocketAddrV4) -> io::Result<Socket> {
    let target = SocketAddr::V4(target);
    socket(platform, target, Type::STREAM, Protocol::TCP, Bind::Overlay)
}

/// As [`overlay_tcp`], for UDP.
///
/// # Errors
///
/// Socket or bind errors.
pub fn overlay_udp(platform: &impl Platform, target: SocketAddrV4) -> io::Result<Socket> {
    let target = SocketAddr::V4(target);
    socket(platform, target, Type::DGRAM, Protocol::UDP, Bind::Overlay)
}

/// Connects a socket from [`overlay_tcp`], or one the platform bound.
///
/// # Errors
///
/// Connect errors, or a timeout.
pub async fn connect_tcp(socket: Socket, target: SocketAddr) -> io::Result<TcpStream> {
    let socket = TcpSocket::from_std_stream(socket.into());
    let stream = timeout(DIAL_TIMEOUT, socket.connect(target))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// As [`connect_tcp`], for a datagram socket.
///
/// # Errors
///
/// Bind or connect errors.
pub async fn connect_udp(socket: Socket, target: SocketAddr) -> io::Result<UdpSocket> {
    let any = match target {
        SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
        SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
    };
    socket.bind(&any.into())?;
    let socket = UdpSocket::from_std(socket.into())?;
    socket.connect(target).await?;
    Ok(socket)
}

/// Which interface a flow's socket is kept on.
#[derive(Debug, Clone, Copy)]
enum Bind {
    Physical,
    Adapter(u32),
    Overlay,
}

impl Bind {
    fn leaving_by(adapter: Option<u32>) -> Self {
        adapter.map_or(Self::Physical, Self::Adapter)
    }
}

fn socket(
    platform: &impl Platform,
    target: SocketAddr,
    kind: Type,
    protocol: Protocol,
    bind: Bind,
) -> io::Result<Socket> {
    let domain = Domain::for_address(target);
    let socket = Socket::new(domain, kind, Some(protocol))?;
    match bind {
        Bind::Physical => platform.bind(&socket, domain)?,
        Bind::Adapter(adapter) => platform.bind_to(&socket, domain, adapter)?,
        Bind::Overlay => platform.bind_overlay(&socket, domain)?,
    }
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// The name's first IPv4 address, asked of the physical network's resolvers, or of `adapter`'s own
/// through it; the system's would answer with the router's own FakeIP.
///
/// # Errors
///
/// The last resolver's error, or `NotFound` when the name has no address.
pub async fn resolve(
    platform: &impl Platform,
    adapter: Option<u32>,
    name: &str,
) -> io::Result<Ipv4Addr> {
    let id = getrandom::u32().map_err(io::Error::other)? as u16;
    let query = dns::address_query(id, name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a name"))?;
    let mut reply = forward(platform, adapter, &query, false).await?;
    if dns::is_truncated(&reply) {
        reply = forward(platform, adapter, &query, true).await?;
    }
    dns::addresses(&reply).first().copied().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{name} has no IPv4 address"),
        )
    })
}

/// Asks the physical network's resolvers, or `adapter`'s own through it, in turn and returns the
/// first reply as it is.
///
/// # Errors
///
/// The last resolver's error, or `NotFound` when there is no resolver.
pub async fn forward(
    platform: &impl Platform,
    adapter: Option<u32>,
    query: &[u8],
    over_tcp: bool,
) -> io::Result<Vec<u8>> {
    let mut last = io::Error::new(
        io::ErrorKind::NotFound,
        "the physical network has no resolver",
    );
    let resolvers = match adapter {
        Some(adapter) => platform.resolvers_of(adapter),
        None => platform.resolvers(),
    };
    for resolver in resolvers {
        let asked = async {
            if over_tcp {
                ask_tcp(platform, adapter, resolver, query).await
            } else {
                ask_udp(platform, adapter, resolver, query).await
            }
        };
        match timeout(RESOLVER_TIMEOUT, asked).await {
            Ok(Ok(reply)) => return Ok(reply),
            Ok(Err(error)) => last = error,
            Err(_) => last = io::ErrorKind::TimedOut.into(),
        }
    }
    Err(last)
}

async fn ask_udp(
    platform: &impl Platform,
    adapter: Option<u32>,
    resolver: SocketAddr,
    query: &[u8],
) -> io::Result<Vec<u8>> {
    let parsed = parse(query)?;
    let socket = udp(platform, adapter, resolver).await?;
    socket.send(query).await?;
    let mut reply = vec![0; MAX_MESSAGE];
    loop {
        let len = socket.recv(&mut reply).await?;
        if parsed.is_answered_by(&reply[..len]) {
            reply.truncate(len);
            return Ok(reply);
        }
    }
}

async fn ask_tcp(
    platform: &impl Platform,
    adapter: Option<u32>,
    resolver: SocketAddr,
    query: &[u8],
) -> io::Result<Vec<u8>> {
    let parsed = parse(query)?;
    let mut stream = tcp(platform, adapter, resolver).await?;
    write_message(&mut stream, query).await?;
    let reply = read_message(&mut stream).await?;
    if parsed.is_answered_by(&reply) {
        Ok(reply)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn parse(query: &[u8]) -> io::Result<Query<'_>> {
    Query::parse(query).ok_or_else(|| io::ErrorKind::InvalidInput.into())
}

/// Writes a DNS message as TCP carries it, after its length.
async fn write_message(stream: &mut (impl AsyncWrite + Unpin), message: &[u8]) -> io::Result<()> {
    stream.write_all(&dns::frame(message)?).await?;
    stream.flush().await
}

async fn read_message(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let len = stream.read_u16().await?;
    let mut message = vec![0; usize::from(len)];
    stream.read_exact(&mut message).await?;
    Ok(message)
}

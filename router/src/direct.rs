//! The direct way out, on the physical interface: a destination the TUN routes in cannot loop back
//! into it, and names are asked of the physical network's own resolvers.

use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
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

/// # Errors
///
/// Socket, bind or connect errors, or a timeout.
pub async fn tcp(platform: &impl Platform, target: SocketAddr) -> io::Result<TcpStream> {
    let socket = socket(platform, target, Type::STREAM, Protocol::TCP)?;
    let socket = TcpSocket::from_std_stream(socket.into());
    let stream = timeout(DIAL_TIMEOUT, socket.connect(target))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// # Errors
///
/// Socket, bind or connect errors.
pub async fn udp(platform: &impl Platform, target: SocketAddr) -> io::Result<UdpSocket> {
    let socket = socket(platform, target, Type::DGRAM, Protocol::UDP)?;
    let any = match target {
        SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
        SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
    };
    socket.bind(&any.into())?;
    let socket = UdpSocket::from_std(socket.into())?;
    socket.connect(target).await?;
    Ok(socket)
}

fn socket(
    platform: &impl Platform,
    target: SocketAddr,
    kind: Type,
    protocol: Protocol,
) -> io::Result<Socket> {
    let domain = Domain::for_address(target);
    let socket = Socket::new(domain, kind, Some(protocol))?;
    platform.bind(&socket, domain)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// The name's first IPv4 address, asked of the physical network's resolvers; the system's would
/// answer with the router's own FakeIP.
///
/// # Errors
///
/// The last resolver's error, or `NotFound` when the name has no address.
pub async fn resolve(platform: &impl Platform, name: &str) -> io::Result<Ipv4Addr> {
    let id = getrandom::u32().map_err(io::Error::other)? as u16;
    let query = dns::address_query(id, name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a name"))?;
    let mut reply = forward(platform, &query, false).await?;
    if dns::is_truncated(&reply) {
        reply = forward(platform, &query, true).await?;
    }
    dns::addresses(&reply).first().copied().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{name} has no IPv4 address"),
        )
    })
}

/// Asks the physical network's resolvers in turn and returns the first reply as it is.
///
/// # Errors
///
/// The last resolver's error, or `NotFound` when there is no resolver.
pub async fn forward(
    platform: &impl Platform,
    query: &[u8],
    over_tcp: bool,
) -> io::Result<Vec<u8>> {
    let mut last = io::Error::new(
        io::ErrorKind::NotFound,
        "the physical network has no resolver",
    );
    for resolver in platform.resolvers() {
        let asked = async {
            if over_tcp {
                ask_tcp(platform, resolver, query).await
            } else {
                ask_udp(platform, resolver, query).await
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
    resolver: SocketAddr,
    query: &[u8],
) -> io::Result<Vec<u8>> {
    let parsed = parse(query)?;
    let socket = udp(platform, resolver).await?;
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
    resolver: SocketAddr,
    query: &[u8],
) -> io::Result<Vec<u8>> {
    let parsed = parse(query)?;
    let mut stream = tcp(platform, resolver).await?;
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

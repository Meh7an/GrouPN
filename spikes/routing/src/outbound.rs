//! The two ways out: direct on the physical interface, and through the transport's SOCKS5
//! door (shoes in the spike; in-process in M2.2).

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    num::NonZeroU32,
    time::Duration,
};

use simple_dns::{CLASS, Packet, PacketFlag, QCLASS, QTYPE, Question, TYPE, rdata::RData};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, TcpStream, UdpSocket},
    time::timeout,
};

use crate::os;

const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
const DNS_TIMEOUT: Duration = Duration::from_secs(3);

const SOCKS_VERSION: u8 = 5;
const SOCKS_NO_AUTH: u8 = 0;
const SOCKS_CONNECT: u8 = 1;
const SOCKS_UDP_ASSOCIATE: u8 = 3;
const SOCKS_IPV4: u8 = 1;
const SOCKS_DOMAIN: u8 = 3;
const SOCKS_SUCCEEDED: u8 = 0;

/// Where a flow is going: an address, or a name the far side resolves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Address(SocketAddrV4),
    Name(String, u16),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Address(address) => write!(f, "{address}"),
            Self::Name(name, port) => write!(f, "{name}:{port}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Outbound {
    /// The physical interface direct sockets are bound to, so a destination the TUN routes in
    /// cannot loop back into it.
    pub interface: Option<NonZeroU32>,
    pub socks: SocketAddr,
    pub upstream_dns: SocketAddrV4,
}

impl Outbound {
    /// # Errors
    ///
    /// Socket, bind or connect errors, or a timeout.
    pub async fn direct_tcp(&self, target: SocketAddrV4) -> io::Result<TcpStream> {
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        os::bind_to_interface(&socket, self.interface)?;
        socket.set_nonblocking(true)?;
        let socket = TcpSocket::from_std_stream(socket.into());
        let stream = timeout(DIAL_TIMEOUT, socket.connect(SocketAddr::V4(target)))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        stream.set_nodelay(true)?;
        Ok(stream)
    }

    /// # Errors
    ///
    /// Socket or bind errors.
    pub async fn direct_udp(&self) -> io::Result<UdpSocket> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        os::bind_to_interface(&socket, self.interface)?;
        socket.set_nonblocking(true)?;
        socket.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
        UdpSocket::from_std(socket.into())
    }

    /// A stream through the transport. Fails if the transport cannot reach the target, which
    /// is how the router learns the tunnel is down.
    ///
    /// # Errors
    ///
    /// Connect errors, a refusal from the SOCKS server, or a timeout.
    pub async fn vpn_tcp(&self, target: &Target) -> io::Result<TcpStream> {
        timeout(DIAL_TIMEOUT, self.socks_request(SOCKS_CONNECT, target))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
            .map(|(stream, _)| stream)
    }

    /// A UDP association through the transport: the control stream (the association ends
    /// with it) and the relay address datagrams go to.
    ///
    /// # Errors
    ///
    /// As [`Self::vpn_tcp`].
    pub async fn vpn_udp(&self) -> io::Result<(TcpStream, SocketAddr)> {
        let any = Target::Address(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0));
        let (stream, relay) = timeout(DIAL_TIMEOUT, self.socks_request(SOCKS_UDP_ASSOCIATE, &any))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        // A server that answers 0.0.0.0 means "the address you reached me on".
        let relay = match relay {
            SocketAddr::V4(address) if address.ip().is_unspecified() => {
                SocketAddr::new(self.socks.ip(), address.port())
            }
            other => other,
        };
        Ok((stream, relay))
    }

    async fn socks_request(
        &self,
        command: u8,
        target: &Target,
    ) -> io::Result<(TcpStream, SocketAddr)> {
        let mut stream = TcpStream::connect(self.socks).await?;
        stream.set_nodelay(true)?;
        stream.write_all(&[SOCKS_VERSION, 1, SOCKS_NO_AUTH]).await?;
        let mut choice = [0; 2];
        stream.read_exact(&mut choice).await?;
        if choice != [SOCKS_VERSION, SOCKS_NO_AUTH] {
            return Err(io::Error::other("the SOCKS server wants authentication"));
        }
        let mut request = vec![SOCKS_VERSION, command, 0];
        request.extend(socks_address(target));
        stream.write_all(&request).await?;
        let mut head = [0; 4];
        stream.read_exact(&mut head).await?;
        if head[1] != SOCKS_SUCCEEDED {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("the transport refused {target} (SOCKS reply {})", head[1]),
            ));
        }
        let bound = match head[3] {
            SOCKS_IPV4 => {
                let mut rest = [0; 6];
                stream.read_exact(&mut rest).await?;
                SocketAddr::from((
                    Ipv4Addr::new(rest[0], rest[1], rest[2], rest[3]),
                    u16::from_be_bytes([rest[4], rest[5]]),
                ))
            }
            _ => {
                return Err(io::Error::other(
                    "the SOCKS server bound a non-IPv4 address",
                ));
            }
        };
        Ok((stream, bound))
    }

    /// The name's first IPv4 address, asked of the upstream resolver on the physical
    /// interface; the system resolver would answer with this agent's own FakeIP.
    ///
    /// # Errors
    ///
    /// Socket errors, a timeout, or no address in the answer.
    pub async fn resolve(&self, name: &str) -> io::Result<Ipv4Addr> {
        let mut query = Packet::new_query(rand_id());
        query.set_flags(PacketFlag::RECURSION_DESIRED);
        query.questions.push(Question::new(
            simple_dns::Name::new(name).map_err(io::Error::other)?,
            QTYPE::TYPE(TYPE::A),
            QCLASS::CLASS(CLASS::IN),
            false,
        ));
        let bytes = query.build_bytes_vec().map_err(io::Error::other)?;
        let reply = self.forward_dns(&bytes).await?;
        let reply = Packet::parse(&reply).map_err(io::Error::other)?;
        reply
            .answers
            .iter()
            .find_map(|record| match &record.rdata {
                RData::A(a) => Some(Ipv4Addr::from(a.address)),
                _ => None,
            })
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("no address for {name}"))
            })
    }

    /// Sends a DNS query to the upstream resolver and returns its reply as it is.
    ///
    /// # Errors
    ///
    /// Socket errors or a timeout.
    pub async fn forward_dns(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        let socket = self.direct_udp().await?;
        socket.connect(self.upstream_dns).await?;
        socket.send(query).await?;
        let mut reply = vec![0; 4096];
        let len = timeout(DNS_TIMEOUT, socket.recv(&mut reply))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        reply.truncate(len);
        Ok(reply)
    }
}

/// A SOCKS5 address field: type, address, port.
pub fn socks_address(target: &Target) -> Vec<u8> {
    let mut field = Vec::new();
    let port = match target {
        Target::Address(address) => {
            field.push(SOCKS_IPV4);
            field.extend_from_slice(&address.ip().octets());
            address.port()
        }
        Target::Name(name, port) => {
            field.push(SOCKS_DOMAIN);
            // Names come from the rules or a sniffer, both of which hold them to DNS lengths.
            field.push(u8::try_from(name.len()).unwrap_or(u8::MAX));
            field.extend_from_slice(name.as_bytes());
            *port
        }
    };
    field.extend_from_slice(&port.to_be_bytes());
    field
}

fn rand_id() -> u16 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    (nanos ^ (nanos >> 16)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_socks_address_encodes_both_kinds() {
        let address = Target::Address(SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443));
        let name = Target::Name("ifconfig.me".to_owned(), 80);

        assert_eq!(socks_address(&address), vec![1, 203, 0, 113, 7, 1, 187]);
        let mut expected = vec![3, 11];
        expected.extend_from_slice(b"ifconfig.me");
        expected.extend_from_slice(&[0, 80]);
        assert_eq!(socks_address(&name), expected);
    }
}

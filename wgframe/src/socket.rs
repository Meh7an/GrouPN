//! Socket setup shared by the client and the server, with the Go tool's options.

use std::{io, net::SocketAddr};

use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::net::{TcpStream, UdpSocket};
use tracing::{debug, warn};

const TCP_BUFFER: usize = 4 << 20;
const UDP_BUFFER: usize = 8 << 20;
/// The smallest buffer worth asking for when the OS refuses a larger one.
const MIN_BUFFER: usize = 256 << 10;

/// Sets TCP_NODELAY and 4 MiB socket buffers on a new stream.
pub(crate) fn tune_tcp(stream: &TcpStream) {
    if let Err(error) = stream.set_nodelay(true) {
        warn!(%error, "setting TCP_NODELAY failed");
    }
    set_buffers(&SockRef::from(stream), TCP_BUFFER);
}

/// Binds a UDP socket with 8 MiB buffers.
///
/// # Errors
/// Returns the OS error from creating or binding the socket.
pub(crate) fn bind_udp(addr: SocketAddr) -> io::Result<UdpSocket> {
    let socket = new_udp(addr)?;
    socket.bind(&addr.into())?;
    UdpSocket::from_std(socket.into())
}

/// Opens a UDP socket with 8 MiB buffers, connected to `peer`.
///
/// # Errors
/// Returns the OS error from creating or connecting the socket.
pub(crate) fn connect_udp(peer: SocketAddr) -> io::Result<UdpSocket> {
    let socket = new_udp(peer)?;
    socket.connect(&peer.into())?;
    UdpSocket::from_std(socket.into())
}

fn new_udp(addr: SocketAddr) -> io::Result<Socket> {
    let socket = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_nonblocking(true)?;
    set_buffers(&SockRef::from(&socket), UDP_BUFFER);
    Ok(socket)
}

/// Asks for `size`-byte send and receive buffers, halving where the OS refuses (macOS refuses
/// 8 MiB by default). The OS may still clamp a size it accepts, as Linux does to
/// `net.core.rmem_max` and `wmem_max`; the Go tool gets the same clamp.
fn set_buffers(socket: &SockRef<'_>, size: usize) {
    set_buffer(size, "receive", |size| socket.set_recv_buffer_size(size));
    set_buffer(size, "send", |size| socket.set_send_buffer_size(size));
}

fn set_buffer(mut size: usize, direction: &str, set: impl Fn(usize) -> io::Result<()>) {
    loop {
        match set(size) {
            Ok(()) => return,
            Err(error) if size / 2 >= MIN_BUFFER => {
                debug!(%error, size, direction, "socket buffer refused, trying half");
                size /= 2;
            }
            Err(error) => {
                warn!(%error, size, direction, "setting the socket buffer failed");
                return;
            }
        }
    }
}

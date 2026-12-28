//! What only the trial needs: the stack's limits from outside, and the ways a socket of the
//! extension may get into the extension's own tunnel.

use std::{
    io,
    net::{IpAddr, SocketAddr},
    num::NonZeroU32,
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant},
};

use router::{
    Limits,
    socket2::{Domain, Socket, Type},
};

use crate::CoreError;

/// How much the router's stack may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct StackLimits {
    /// The buffer of one connection in one direction.
    pub tcp_buffer_kib: u32,
    pub max_flows: u32,
    /// The largest piece a connection moves at once, and how many wait in each direction.
    pub chunk_kib: u32,
    pub depth: u32,
}

impl From<StackLimits> for Limits {
    fn from(limits: StackLimits) -> Self {
        router::set_flow_buffers(limits.chunk_kib as usize * 1024, limits.depth as usize);
        Self {
            tcp_buffer: limits.tcp_buffer_kib as usize * 1024,
            max_flows: limits.max_flows as usize,
        }
    }
}

/// How a socket of the core is sent into the tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InsideWay {
    /// `IP_BOUND_IF` with the index of the tunnel's interface.
    Bound,
    /// Nothing: iOS decides by its routes.
    Free,
}

static WAY: AtomicU8 = AtomicU8::new(0);

/// Sets the way every later socket of the core takes for the hub's companion.
#[uniffi::export]
pub fn set_inside_way(way: InsideWay) {
    WAY.store(
        match way {
            InsideWay::Bound => 0,
            InsideWay::Free => 1,
        },
        Ordering::Relaxed,
    );
}

/// Binds `socket` to the interface `index` unless the trial leaves sockets free.
pub fn keep_inside(socket: &Socket, index: u32) -> io::Result<()> {
    if WAY.load(Ordering::Relaxed) == 1 {
        return Ok(());
    }
    let index = NonZeroU32::new(index).ok_or(io::ErrorKind::NotConnected)?;
    bind_index(socket, index)
}

#[cfg(target_vendor = "apple")]
fn bind_index(socket: &Socket, index: NonZeroU32) -> io::Result<()> {
    socket.bind_device_by_index_v4(Some(index))
}

#[cfg(not(target_vendor = "apple"))]
fn bind_index(_socket: &Socket, _index: NonZeroU32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Opens one TCP connection to `target` from this process, bound to the interface `index` unless
/// it is 0 and to `source` if given, and says from where it left and how long it took.
///
/// # Errors
/// Says at which step it failed and why.
#[uniffi::export]
pub fn probe_inside(
    target: String,
    index: u32,
    source: Option<String>,
    limit_ms: u32,
) -> Result<String, CoreError> {
    let failed = |step: &str, error: &dyn std::fmt::Display| CoreError::Failed {
        reason: format!("{step}: {error}"),
    };
    let target: SocketAddr = target.parse().map_err(|error| failed("target", &error))?;
    let socket =
        Socket::new(Domain::IPV4, Type::STREAM, None).map_err(|error| failed("socket", &error))?;
    if let Some(index) = NonZeroU32::new(index) {
        bind_index(&socket, index).map_err(|error| failed("bound interface", &error))?;
    }
    if let Some(source) = source {
        let source: IpAddr = source.parse().map_err(|error| failed("source", &error))?;
        socket
            .bind(&SocketAddr::new(source, 0).into())
            .map_err(|error| failed("bind", &error))?;
    }
    let started = Instant::now();
    socket
        .connect_timeout(&target.into(), Duration::from_millis(limit_ms.into()))
        .map_err(|error| failed("connect", &error))?;
    let took = started.elapsed().as_millis();
    let local = socket
        .local_addr()
        .map_err(|error| failed("local address", &error))?
        .as_socket()
        .map_or_else(|| "unknown".to_owned(), |address| address.to_string());
    Ok(format!("from {local} in {took} ms"))
}

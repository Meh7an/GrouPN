//! Keeping an IPv4 socket on one adapter, whatever the routes say: `SO_BINDTOIFINDEX` on Linux
//! (root), `IP_BOUND_IF` on macOS, `IP_UNICAST_IF` on Windows. And `bind`, the check that a
//! connect really leaves from the adapter it was bound to.

use std::{
    io,
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use socket2::{Domain, Protocol, SockRef, Socket, Type};

use crate::{adapters, args::Args};

/// How the adapter's index is handed to `IP_UNICAST_IF` for IPv4; elsewhere only `Network` is
/// used and the order means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// What Microsoft's documentation asks for IPv4.
    Network,
    /// The IPv6 option's order, used by mistake for IPv4.
    Host,
}

/// Keeps `socket` on the adapter with `index` for IPv4.
///
/// # Errors
/// Returns why the OS refused.
pub fn bind_v4(socket: SockRef<'_>, index: u32, order: Order) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = order;
        let index = std::num::NonZeroU32::new(index).ok_or(io::ErrorKind::InvalidInput)?;
        socket.bind_device_by_index_v4(Some(index))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;

        use windows_sys::Win32::Networking::WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, SOCKET, setsockopt,
        };

        let value = match order {
            Order::Network => index.to_be(),
            Order::Host => index,
        };
        let raw = SOCKET::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
        let length = i32::try_from(size_of::<u32>()).map_err(io::Error::other)?;
        // SAFETY: `value` outlives the call and `length` is its size.
        let result = unsafe {
            setsockopt(
                raw,
                IPPROTO_IP,
                IP_UNICAST_IF,
                (&raw const value).cast(),
                length,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// `bind --adapter <id|name> --to <ip:port> [--order host]`: one TCP connect bound to the
/// adapter, and which adapter's address it left from.
///
/// # Errors
/// Bad options, or no such adapter.
pub fn check(args: &Args) -> Result<()> {
    let wanted: String = args.required("adapter")?;
    let to: SocketAddr = args.required("to")?;
    let order = match args.text("order") {
        Some("host") => Order::Host,
        _ => Order::Network,
    };
    let table = adapters::read().context("reading the adapters failed")?;
    let adapter = table
        .iter()
        .find(|adapter| adapter.matches(&wanted))
        .with_context(|| format!("no adapter {wanted:?}"))?;
    println!("binding to {}", adapters::line(adapter));
    if !adapter.usable() {
        println!("note: the spike would never choose this adapter");
    }
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    let started = Instant::now();
    let outcome = bind_v4(SockRef::from(&socket), adapter.index, order)
        .map_err(|error| format!("bind refused: {error}"))
        .and_then(|()| {
            socket
                .connect_timeout(&to.into(), Duration::from_secs(3))
                .map_err(|error| format!("connect failed: {error}"))
        });
    let elapsed = started.elapsed().as_millis();
    match outcome {
        Ok(()) => {
            let local = socket
                .local_addr()?
                .as_socket()
                .context("the socket has no IP address")?;
            let from = table.iter().find(|candidate| match local.ip() {
                IpAddr::V4(address) => candidate.ipv4.contains(&address),
                IpAddr::V6(_) => false,
            });
            let verdict = match from {
                Some(from) if from.index == adapter.index => "on the bound adapter".to_owned(),
                Some(from) => format!("on ANOTHER adapter, {}", from.name),
                None => "from an address of no adapter".to_owned(),
            };
            println!("connected in {elapsed} ms from {local}: {verdict}");
        }
        Err(problem) => println!("{problem} after {elapsed} ms"),
    }
    Ok(())
}

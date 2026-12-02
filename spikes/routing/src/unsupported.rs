//! The Linux half of M0.7 comes later; until then the spike runs on macOS and Windows only and
//! this stub keeps the workspace building on every CI runner.

use std::{
    io, marker::PhantomData, net::Ipv4Addr, num::NonZeroU32, path::Path, str::FromStr, sync::Arc,
    time::Duration,
};

use socket2::Socket;

use crate::stack::{PacketIo, Wake};

fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "routing-spike runs on macOS and Windows only so far",
    )
}

#[derive(Debug)]
pub struct Tun;

impl Tun {
    /// # Errors
    ///
    /// Always: not built for this OS yet.
    pub fn open(
        _os_address: Ipv4Addr,
        _stack_address: Ipv4Addr,
        _prefix_len: u8,
        _mtu: u16,
        _wintun: Option<&Path>,
    ) -> io::Result<Self> {
        Err(unsupported())
    }

    pub fn name(&self) -> &str {
        ""
    }

    pub fn waker(&self) -> Arc<dyn Wake> {
        Arc::new(NoWaker)
    }

    pub fn io(&self) -> TunIo<'_> {
        TunIo(PhantomData)
    }
}

#[derive(Debug)]
pub struct TunIo<'a>(PhantomData<&'a Tun>);

impl PacketIo for TunIo<'_> {
    fn try_recv(&mut self, _buf: &mut [u8]) -> io::Result<Option<usize>> {
        Err(unsupported())
    }

    fn send(&mut self, _packet: &[u8]) -> io::Result<()> {
        Err(unsupported())
    }

    fn wait(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
        Err(unsupported())
    }
}

#[derive(Debug)]
struct NoWaker;

impl Wake for NoWaker {
    fn wake(&self) {}
}

#[derive(Debug, Clone)]
pub struct DefaultRoute {
    pub gateway: Ipv4Addr,
    pub interface: String,
    pub index: u32,
}

/// # Errors
///
/// Always: not built for this OS yet.
pub fn default_route() -> io::Result<DefaultRoute> {
    Err(unsupported())
}

/// # Errors
///
/// Always: not built for this OS yet.
pub fn bind_to_interface(_socket: &Socket, _index: Option<NonZeroU32>) -> io::Result<()> {
    Err(unsupported())
}

#[derive(Debug, Default)]
pub struct Routes;

impl Routes {
    /// # Errors
    ///
    /// Always: not built for this OS yet.
    pub fn via_tun(&mut self, _network: Ipv4Addr, _prefix_len: u8, _tun: &str) -> io::Result<()> {
        Err(unsupported())
    }

    /// # Errors
    ///
    /// Always: not built for this OS yet.
    pub fn via_gateway(
        &mut self,
        _network: Ipv4Addr,
        _prefix_len: u8,
        _gateway: Ipv4Addr,
    ) -> io::Result<()> {
        Err(unsupported())
    }

    /// # Errors
    ///
    /// Always: not built for this OS yet.
    pub fn scoped_via_gateway(
        &mut self,
        _network: Ipv4Addr,
        _prefix_len: u8,
        _gateway: Ipv4Addr,
        _interface: &str,
    ) -> io::Result<()> {
        Err(unsupported())
    }

    pub fn undo_line(&self) -> String {
        String::new()
    }
}

/// Only `off` until this OS has split DNS.
#[derive(Debug, Clone, Copy, Default)]
pub enum ResolverKind {
    #[default]
    Off,
}

impl FromStr for ResolverKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "off" => Ok(Self::Off),
            _ => Err(format!("unknown resolver {value:?}")),
        }
    }
}

#[derive(Debug)]
pub enum ScopedDns {}

impl ScopedDns {
    /// # Errors
    ///
    /// Never: `off` sets nothing.
    pub fn set(
        _kind: ResolverKind,
        _domains: &[String],
        _nameserver: Ipv4Addr,
    ) -> io::Result<Option<Self>> {
        Ok(None)
    }

    pub fn undo_line(&self) -> String {
        match *self {}
    }
}

/// # Errors
///
/// Never: nothing was ever added on this OS.
pub fn sweep_leftovers() -> io::Result<()> {
    Ok(())
}

//! Who owns a flow: one OS table read per lookup, no process spawned.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    time::Instant,
};

use anyhow::{Result, bail};

use crate::{
    args::Args,
    flow::{FlowKey, Protocol},
};

#[derive(Debug, Clone, Default)]
pub struct Owner {
    pub pid: Option<u32>,
    /// macOS: the pid the socket works for, when another process opened it on its behalf.
    pub effective_pid: Option<u32>,
    pub uid: Option<u32>,
    /// Linux: the cgroup v2 id the socket was made in.
    pub cgroup: Option<u64>,
    pub name: Option<String>,
    /// The match is what a closed socket left (TCP TIME_WAIT): the flow ended before the lookup
    /// and its owner is gone.
    pub closed: bool,
}

/// One IPv4 socket of a table read.
#[derive(Debug, Clone)]
pub struct Socket {
    pub local: SocketAddrV4,
    /// Unspecified for a UDP socket that never connected.
    pub remote: SocketAddrV4,
    pub owner: Owner,
}

pub trait Lookup: Send {
    /// Reads every IPv4 socket of `protocol` into `out`, which it clears first. One read can
    /// answer every flow waiting at that moment.
    ///
    /// # Errors
    /// The OS refused the table read.
    fn snapshot(&mut self, protocol: Protocol, out: &mut Vec<Socket>) -> io::Result<()>;
}

/// The owner of the socket behind `key` in `sockets`; a live socket wins over what a closed one
/// left with the same addresses.
pub fn find(sockets: &[Socket], key: &FlowKey) -> Option<Owner> {
    let mut best: Option<&Socket> = None;
    for socket in sockets {
        if !matches(key, key.protocol, socket.local, socket.remote) {
            continue;
        }
        if best.is_none_or(|best| best.owner.closed && !socket.owner.closed) {
            best = Some(socket);
        }
    }
    let mut owner = best?.owner.clone();
    owner.name = owner.pid.and_then(process_name);
    Some(owner)
}

fn process_name(pid: u32) -> Option<String> {
    #[cfg(target_os = "macos")]
    return macos::process_name(pid);
    #[cfg(not(target_os = "macos"))]
    return std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|name| name.trim().to_owned());
}

/// The lookups this OS has: the first is the default.
pub fn methods() -> &'static [&'static str] {
    #[cfg(windows)]
    return &["iphelper"];
    #[cfg(target_os = "macos")]
    return &["pcblist", "libproc"];
    #[cfg(target_os = "linux")]
    return &["sockdiag"];
}

/// # Errors
/// An unknown method, or one the OS refused to open.
pub fn open(method: &str) -> Result<Box<dyn Lookup>> {
    match method {
        #[cfg(windows)]
        "iphelper" => Ok(Box::new(windows::IpHelper::default())),
        #[cfg(target_os = "macos")]
        "pcblist" => Ok(Box::new(macos::PcbList::default())),
        #[cfg(target_os = "macos")]
        "libproc" => Ok(Box::new(macos::LibProc::default())),
        #[cfg(target_os = "linux")]
        "sockdiag" => Ok(Box::new(linux::SockDiag::open()?)),
        other => bail!("unknown lookup {other:?}; this OS has {:?}", methods()),
    }
}

/// This process's open descriptors, where the OS can count them without opening one.
pub fn descriptors() -> Option<usize> {
    #[cfg(target_os = "macos")]
    return macos::descriptors();
    #[cfg(target_os = "linux")]
    return linux::descriptors();
    #[cfg(windows)]
    return None;
}

/// Whether a socket at `local` (bound to `bound`) can be the TUN side of `key`.
fn matches_local(key: &FlowKey, bound: SocketAddrV4) -> bool {
    bound.port() == key.local.port()
        && (bound.ip() == key.local.ip() || bound.ip().is_unspecified())
}

/// Whether a socket with these addresses is the one behind `key`. A UDP socket that never
/// connected has no remote address, so its local one decides.
fn matches(key: &FlowKey, protocol: Protocol, local: SocketAddrV4, remote: SocketAddrV4) -> bool {
    if protocol != key.protocol || !matches_local(key, local) {
        return false;
    }
    remote == key.remote
        || (protocol == Protocol::Udp && remote.ip().is_unspecified() && remote.port() == 0)
}

/// `bench`: the cost of one lookup with the sockets open now, and the descriptors it holds.
///
/// # Errors
/// The lookup could not be opened or read.
pub fn bench(args: &mut Args) -> Result<()> {
    let method = args.or("lookup", methods()[0].to_owned())?;
    let rounds: usize = args.or("rounds", 1000)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let client = TcpStream::connect(listener.local_addr()?)?;
    let (_server, _) = listener.accept()?;
    let as_v4 = |address| match address {
        std::net::SocketAddr::V4(address) => Ok(address),
        std::net::SocketAddr::V6(_) => bail!("loopback came back as IPv6"),
    };
    let own = FlowKey {
        protocol: Protocol::Tcp,
        local: as_v4(client.local_addr()?)?,
        remote: as_v4(client.peer_addr()?)?,
    };
    let mut lookup = open(&method)?;
    let mut sockets = Vec::new();
    let before = descriptors();
    lookup.snapshot(Protocol::Tcp, &mut sockets)?;
    let found = find(&sockets, &own);
    println!(
        "own socket {own}: {found:?} (this pid {})",
        std::process::id()
    );
    let mut micros = Vec::with_capacity(rounds);
    let mut peak = before;
    for _ in 0..rounds {
        let start = Instant::now();
        lookup.snapshot(Protocol::Tcp, &mut sockets)?;
        find(&sockets, &own);
        micros.push(start.elapsed().as_micros());
        peak = peak.max(descriptors());
    }
    micros.sort_unstable();
    println!(
        "{method}: {rounds} TCP table reads, {} sockets each, median {} us, p99 {} us, max {} us; \
         descriptors before {before:?}, peak {peak:?}, after {:?}",
        sockets.len(),
        micros[rounds / 2],
        micros[rounds * 99 / 100],
        micros[rounds - 1],
        descriptors(),
    );
    Ok(())
}

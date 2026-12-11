//! Two spawn-free lookups on macOS: one `pcblist_n` sysctl that lists every socket with the pid
//! that last used it (as `netstat -anv` reads it), and the libproc walk of every process's
//! descriptors (as `lsof` does, in-process).

use std::{
    ffi::CString,
    io, mem,
    net::{Ipv4Addr, SocketAddrV4},
    ptr,
};

use super::{Lookup, Owner, Socket};
use crate::flow::Protocol;

const XSO_SOCKET: u32 = 0x001;
const XSO_INPCB: u32 = 0x010;
const INP_IPV4: u8 = 0x1;
/// `so_state`: no descriptor refers to the socket any more; its process closed it.
const SS_NOFDREF: i16 = 0x001;
/// `struct xinpgen`'s size: a record this short ends the list.
const XINPGEN_LEN: u32 = 24;

/// `struct xsocket_n` (xnu `bsd/sys/socketvar.h`, `#pragma pack(4)`).
#[allow(dead_code)]
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct XSocketN {
    xso_len: u32,
    xso_kind: u32,
    xso_so: u64,
    so_type: i16,
    so_options: u32,
    so_linger: i16,
    so_state: i16,
    so_pcb: u64,
    xso_protocol: i32,
    xso_family: i32,
    so_qlen: i16,
    so_incqlen: i16,
    so_qlimit: i16,
    so_timeo: i16,
    so_error: u16,
    so_pgid: i32,
    so_oobmark: u32,
    so_uid: u32,
    so_last_pid: i32,
    so_e_pid: i32,
}

/// The head of `struct xinpcb_n` (xnu `bsd/netinet/in_pcb.h`, `#pragma pack(4)`), up to the
/// addresses; each address is an `in_addr_4in6` with the IPv4 address in its last word.
#[allow(dead_code)]
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct XInpcbN {
    xi_len: u32,
    xi_kind: u32,
    xi_inpp: u64,
    inp_fport: u16,
    inp_lport: u16,
    inp_ppcb: u64,
    inp_gencnt: u64,
    inp_flags: i32,
    inp_flow: u32,
    inp_vflag: u8,
    inp_ip_ttl: u8,
    inp_ip_p: u8,
    foreign: [u32; 4],
    local: [u32; 4],
}

fn round_up_64(len: usize) -> usize {
    if len == 0 { 8 } else { 1 + ((len - 1) | 7) }
}

fn read<T: Copy>(buffer: &[u8], at: usize) -> Option<T> {
    let bytes = buffer.get(at..at.checked_add(mem::size_of::<T>())?)?;
    // SAFETY: the slice holds size_of::<T>() bytes and T is plain data read unaligned.
    Some(unsafe { ptr::read_unaligned(bytes.as_ptr().cast::<T>()) })
}

fn v4(word: u32) -> Ipv4Addr {
    Ipv4Addr::from(word.to_ne_bytes())
}

fn sysctl(name: &str, buffer: &mut Vec<u8>) -> io::Result<()> {
    let name = CString::new(name).map_err(io::Error::other)?;
    loop {
        let mut len = 0usize;
        // SAFETY: a size query with no output buffer.
        let status = unsafe {
            libc::sysctlbyname(name.as_ptr(), ptr::null_mut(), &mut len, ptr::null_mut(), 0)
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
        // Room for sockets opened between the two calls.
        buffer.resize(len + len / 4 + 4096, 0);
        let mut filled = buffer.len();
        // SAFETY: `buffer` holds `filled` writable bytes.
        let status = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut filled,
                ptr::null_mut(),
                0,
            )
        };
        if status == 0 {
            buffer.truncate(filled);
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ENOMEM) {
            return Err(error);
        }
    }
}

fn ip_protocol(protocol: Protocol) -> i32 {
    match protocol {
        Protocol::Tcp => libc::IPPROTO_TCP,
        Protocol::Udp => libc::IPPROTO_UDP,
    }
}

#[derive(Debug, Default)]
pub struct PcbList {
    buffer: Vec<u8>,
}

impl Lookup for PcbList {
    fn snapshot(&mut self, protocol: Protocol, out: &mut Vec<Socket>) -> io::Result<()> {
        out.clear();
        let name = match protocol {
            Protocol::Tcp => "net.inet.tcp.pcblist_n",
            Protocol::Udp => "net.inet.udp.pcblist_n",
        };
        sysctl(name, &mut self.buffer)?;
        let buffer = &self.buffer;
        let Some(head_len) = read::<u32>(buffer, 0) else {
            return Ok(());
        };
        let mut at = round_up_64(head_len as usize);
        // A pcb's records follow its XSO_SOCKET record. Not every pcb carries every kind
        // (netstat waits for all of them), so the next XSO_SOCKET record ends a pcb.
        let mut socket: Option<XSocketN> = None;
        let mut pcb: Option<XInpcbN> = None;
        loop {
            let record = (read::<u32>(buffer, at), read::<u32>(buffer, at + 4));
            let next = match record {
                (Some(len), Some(kind)) if len > XINPGEN_LEN => Some((len, kind)),
                _ => None,
            };
            if next.is_none_or(|(_, kind)| kind == XSO_SOCKET)
                && let (Some(so), Some(inp)) = (socket.take(), pcb.take())
            {
                out.extend(pcb_socket(ip_protocol(protocol), &so, &inp));
            }
            let Some((len, kind)) = next else {
                return Ok(());
            };
            match kind {
                XSO_SOCKET => socket = read(buffer, at),
                XSO_INPCB => pcb = read(buffer, at),
                _ => {}
            }
            at += round_up_64(len as usize);
        }
    }
}

fn pcb_socket(protocol: i32, so: &XSocketN, inp: &XInpcbN) -> Option<Socket> {
    if so.xso_protocol != protocol || inp.inp_vflag & INP_IPV4 == 0 {
        return None;
    }
    Some(Socket {
        local: SocketAddrV4::new(v4(inp.local[3]), u16::from_be(inp.inp_lport)),
        remote: SocketAddrV4::new(v4(inp.foreign[3]), u16::from_be(inp.inp_fport)),
        owner: Owner {
            pid: u32::try_from(so.so_last_pid).ok().filter(|&pid| pid != 0),
            effective_pid: u32::try_from(so.so_e_pid).ok().filter(|&pid| pid != 0),
            uid: Some(so.so_uid),
            closed: so.so_state & SS_NOFDREF != 0,
            ..Owner::default()
        },
    })
}

/// Offsets in `struct socket_fdinfo` (792 bytes), printed from the SDK's `sys/proc_info.h`
/// with `offsetof`. `pri_in` and `pri_tcp.tcpsi_ini` start at the same place.
const SOCKET_FDINFO_SIZE: usize = 792;
const SOI_PROTOCOL: usize = 180;
const SOI_KIND: usize = 256;
const INSI_FPORT: usize = 264;
const INSI_LPORT: usize = 268;
const INSI_VFLAG: usize = 288;
const INSI_FADDR4: usize = 308;
const INSI_LADDR4: usize = 324;
const SOCKINFO_IN: i32 = 1;
const SOCKINFO_TCP: i32 = 2;
const PROC_PIDFDSOCKETINFO: i32 = 3;

#[derive(Debug, Default)]
pub struct LibProc {
    pids: Vec<i32>,
    fds: Vec<libc::proc_fdinfo>,
}

impl LibProc {
    fn list_pids(&mut self) -> io::Result<()> {
        // SAFETY: a size query with no output buffer.
        let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
        if count <= 0 {
            return Err(io::Error::last_os_error());
        }
        self.pids.resize(count as usize + 256, 0);
        let bytes = (self.pids.len() * mem::size_of::<i32>()) as i32;
        // SAFETY: `pids` holds `bytes` writable bytes.
        let count = unsafe { libc::proc_listallpids(self.pids.as_mut_ptr().cast(), bytes) };
        if count <= 0 {
            return Err(io::Error::last_os_error());
        }
        self.pids.truncate(count as usize);
        Ok(())
    }

    /// The descriptors of `pid`; empty when it is gone or not ours to read.
    fn list_fds(&mut self, pid: i32) {
        self.fds.clear();
        let size = mem::size_of::<libc::proc_fdinfo>();
        // SAFETY: a size query with no output buffer.
        let bytes =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
        if bytes <= 0 {
            return;
        }
        let room = bytes as usize / size + 32;
        self.fds.reserve(room);
        // SAFETY: `fds` has capacity for `room` entries; the length is set from what was written.
        unsafe {
            let written = libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                self.fds.as_mut_ptr().cast(),
                (room * size) as i32,
            );
            if written > 0 {
                self.fds.set_len(written as usize / size);
            }
        }
    }
}

fn socket_info(pid: i32, fd: i32, out: &mut [u8; SOCKET_FDINFO_SIZE]) -> bool {
    // SAFETY: `out` holds SOCKET_FDINFO_SIZE writable bytes.
    let written = unsafe {
        libc::proc_pidfdinfo(
            pid,
            fd,
            PROC_PIDFDSOCKETINFO,
            out.as_mut_ptr().cast(),
            SOCKET_FDINFO_SIZE as i32,
        )
    };
    written as usize == SOCKET_FDINFO_SIZE
}

impl Lookup for LibProc {
    fn snapshot(&mut self, protocol: Protocol, out: &mut Vec<Socket>) -> io::Result<()> {
        out.clear();
        self.list_pids()?;
        let protocol = ip_protocol(protocol);
        let mut info = [0u8; SOCKET_FDINFO_SIZE];
        let pids = mem::take(&mut self.pids);
        for &pid in &pids {
            self.list_fds(pid);
            for fd in &self.fds {
                if fd.proc_fdtype != libc::PROX_FDTYPE_SOCKET as u32
                    || !socket_info(pid, fd.proc_fd, &mut info)
                {
                    continue;
                }
                let field = |at| read::<i32>(&info, at).unwrap_or_default();
                let kind = field(SOI_KIND);
                if (kind != SOCKINFO_IN && kind != SOCKINFO_TCP) || field(SOI_PROTOCOL) != protocol
                {
                    continue;
                }
                if read::<u8>(&info, INSI_VFLAG).unwrap_or_default() & INP_IPV4 == 0 {
                    continue;
                }
                let port = |at| u16::from_be(field(at) as u16);
                let address = |at| v4(read::<u32>(&info, at).unwrap_or_default());
                out.push(Socket {
                    local: SocketAddrV4::new(address(INSI_LADDR4), port(INSI_LPORT)),
                    remote: SocketAddrV4::new(address(INSI_FADDR4), port(INSI_FPORT)),
                    owner: Owner {
                        pid: Some(pid as u32),
                        ..Owner::default()
                    },
                });
            }
        }
        self.pids = pids;
        Ok(())
    }
}

pub fn process_name(pid: u32) -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: `name` holds 256 writable bytes.
    let len = unsafe { libc::proc_name(pid as i32, name.as_mut_ptr().cast(), 256) };
    (len > 0).then(|| String::from_utf8_lossy(&name[..len as usize]).into_owned())
}

pub fn descriptors() -> Option<usize> {
    let pid = std::process::id() as i32;
    let size = mem::size_of::<libc::proc_fdinfo>();
    let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(4096);
    // SAFETY: `fds` has capacity for 4096 entries.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            (fds.capacity() * size) as i32,
        )
    };
    (written > 0).then(|| written as usize / size)
}

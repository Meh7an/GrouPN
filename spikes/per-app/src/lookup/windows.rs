//! The IP Helper tables, which carry the owning pid of every TCP and UDP socket.

use std::{
    io, mem,
    net::{Ipv4Addr, SocketAddrV4},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_TIME_WAIT, MIB_TCPROW_OWNER_PID,
        MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::AF_INET,
};

use super::{Lookup, Owner, Socket};
use crate::flow::Protocol;

#[derive(Debug, Default)]
pub struct IpHelper {
    /// u32 words, so the table's rows are aligned.
    buffer: Vec<u32>,
}

impl IpHelper {
    /// Reads one table into `buffer`, growing it until the table fits.
    fn read(&mut self, protocol: Protocol) -> io::Result<()> {
        loop {
            let mut size = (self.buffer.len() * 4) as u32;
            let table = if self.buffer.is_empty() {
                ptr::null_mut()
            } else {
                self.buffer.as_mut_ptr().cast()
            };
            // SAFETY: `table` holds `size` writable bytes, or is null with a size of 0.
            let status = unsafe {
                match protocol {
                    Protocol::Tcp => GetExtendedTcpTable(
                        table,
                        &mut size,
                        0,
                        u32::from(AF_INET),
                        TCP_TABLE_OWNER_PID_ALL,
                        0,
                    ),
                    Protocol::Udp => GetExtendedUdpTable(
                        table,
                        &mut size,
                        0,
                        u32::from(AF_INET),
                        UDP_TABLE_OWNER_PID,
                        0,
                    ),
                }
            };
            match status {
                NO_ERROR => return Ok(()),
                ERROR_INSUFFICIENT_BUFFER => {
                    // Room for sockets opened before the next call.
                    self.buffer.resize(size as usize / 4 + 1024, 0);
                }
                code => return Err(io::Error::from_raw_os_error(code as i32)),
            }
        }
    }

    /// The table's rows: a u32 count, then the rows.
    fn rows<T: Copy>(&self) -> &[T] {
        let count = self.buffer.first().copied().unwrap_or(0) as usize;
        let room = (self.buffer.len().saturating_sub(1) * 4) / mem::size_of::<T>();
        // SAFETY: rows start after the count, are u32-aligned plain data, and `count` is capped
        // by the buffer's room.
        unsafe {
            std::slice::from_raw_parts(self.buffer.as_ptr().add(1).cast::<T>(), count.min(room))
        }
    }
}

fn address(word: u32) -> Ipv4Addr {
    Ipv4Addr::from(word.to_ne_bytes())
}

fn port(word: u32) -> u16 {
    u16::from_be(word as u16)
}

fn owner(pid: u32, time_wait: bool) -> Owner {
    Owner {
        pid: Some(pid).filter(|&pid| pid != 0),
        closed: time_wait || pid == 0,
        ..Owner::default()
    }
}

impl Lookup for IpHelper {
    fn snapshot(&mut self, protocol: Protocol, out: &mut Vec<Socket>) -> io::Result<()> {
        out.clear();
        self.read(protocol)?;
        match protocol {
            Protocol::Tcp => {
                out.extend(
                    self.rows::<MIB_TCPROW_OWNER_PID>()
                        .iter()
                        .map(|row| Socket {
                            local: SocketAddrV4::new(
                                address(row.dwLocalAddr),
                                port(row.dwLocalPort),
                            ),
                            remote: SocketAddrV4::new(
                                address(row.dwRemoteAddr),
                                port(row.dwRemotePort),
                            ),
                            owner: owner(
                                row.dwOwningPid,
                                row.dwState == MIB_TCP_STATE_TIME_WAIT as u32,
                            ),
                        }),
                );
            }
            Protocol::Udp => {
                out.extend(
                    self.rows::<MIB_UDPROW_OWNER_PID>()
                        .iter()
                        .map(|row| Socket {
                            local: SocketAddrV4::new(
                                address(row.dwLocalAddr),
                                port(row.dwLocalPort),
                            ),
                            remote: SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0),
                            owner: owner(row.dwOwningPid, false),
                        }),
                );
            }
        }
        Ok(())
    }
}

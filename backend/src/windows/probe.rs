//! Read-only checks of this machine: who holds a UDP port.

use std::{io, ptr};

use shared::PortHealth;
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    NetworkManagement::IpHelper::{
        GetExtendedUdpTable, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::AF_INET,
};

use super::sys::check;

/// The system checks of this machine.
#[derive(Debug, Default)]
pub struct WindowsProbe;

impl WindowsProbe {
    pub fn new() -> Self {
        Self
    }

    /// Reports loopback UDP `port`: free, held by this process, or held by another.
    pub fn udp_port(&self, port: u16) -> PortHealth {
        match udp_owner(port) {
            Ok(Some(pid)) if pid == std::process::id() => PortHealth::Listening,
            Ok(Some(pid)) => PortHealth::InUse {
                by: Some(format!("process {pid}")),
            },
            Ok(None) => PortHealth::NotListening,
            Err(error) => {
                tracing::warn!(%error, port, "reading the UDP sockets failed");
                PortHealth::NotListening
            }
        }
    }
}

/// The process with a UDP socket on `port`, if any.
fn udp_owner(port: u16) -> io::Result<Option<u32>> {
    let mut size = 0;
    loop {
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        // SAFETY: `buffer` holds `size` bytes; with a null pointer the size is asked for.
        let code = unsafe {
            GetExtendedUdpTable(
                if buffer.is_empty() {
                    ptr::null_mut()
                } else {
                    buffer.as_mut_ptr().cast()
                },
                &mut size,
                0,
                u32::from(AF_INET),
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        match code {
            ERROR_SUCCESS => {
                // SAFETY: the call filled the buffer with a table of `dwNumEntries` rows.
                return Ok(unsafe { owner_in(buffer.as_ptr().cast(), port) });
            }
            ERROR_INSUFFICIENT_BUFFER => {}
            code => check(code)?,
        }
    }
}

/// # Safety
/// `table` must be a table as `GetExtendedUdpTable` writes it.
unsafe fn owner_in(table: *const MIB_UDPTABLE_OWNER_PID, port: u16) -> Option<u32> {
    // SAFETY: the caller promises a valid table.
    let rows = unsafe {
        let count = (*table).dwNumEntries as usize;
        let first = (&raw const (*table).table).cast::<MIB_UDPROW_OWNER_PID>();
        std::slice::from_raw_parts(first, count)
    };
    rows.iter()
        .find(|row| {
            // The port is in network order in the low half.
            let bytes = row.dwLocalPort.to_le_bytes();
            let held = u16::from_be_bytes([bytes[0], bytes[1]]);
            let address = std::net::Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes());
            held == port && (address.is_loopback() || address.is_unspecified())
        })
        .map(|row| row.dwOwningPid)
}

#[cfg(test)]
mod tests {
    use std::net::UdpSocket;

    use super::*;

    #[test]
    fn test_udp_port_tells_ours_from_free() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let probe = WindowsProbe::new();
        assert_eq!(probe.udp_port(port), PortHealth::Listening);
        drop(socket);
        assert_eq!(probe.udp_port(port), PortHealth::NotListening);
    }
}

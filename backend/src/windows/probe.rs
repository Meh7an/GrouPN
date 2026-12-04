//! Read-only checks of this machine: who holds a UDP port, and which stealth-lan parts are
//! installed.

use std::{io, path::Path, ptr, sync::Mutex};

use shared::PortHealth;
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    NetworkManagement::IpHelper::{
        GetExtendedUdpTable, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::AF_INET,
};

use super::{service, sys::check};

/// The services stealth-lan installs on Windows: the old NSSM and WireGuard tunnel ones.
const LEGACY_SERVICES: [&str; 5] = [
    "StealthSingBox",
    "wgframe",
    "sb-client",
    "StealthWgframe",
    "WireGuardTunnel$wg0",
];
const LEGACY_DIR: &str = r"C:\stealth-lan";

/// The system checks of this machine.
#[derive(Debug, Default)]
pub struct WindowsProbe {
    /// What the last look found, so each change is logged once.
    seen: Mutex<Vec<String>>,
}

impl WindowsProbe {
    pub fn new() -> Self {
        Self::default()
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

    /// Names the stealth-lan services installed here. Nothing is stopped or changed.
    pub fn legacy_services(&self) -> Vec<String> {
        let mut installed = Vec::new();
        for name in LEGACY_SERVICES {
            match service::state(name) {
                Ok(Some(state)) => installed.push((name, state)),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, name, "reading a service's state failed"),
            }
        }
        let mut described: Vec<String> = installed
            .iter()
            .map(|(name, state)| format!("{name} ({state})"))
            .collect();
        if Path::new(LEGACY_DIR).is_dir() {
            described.push(LEGACY_DIR.to_owned());
        }
        // A poisoned lock only means a panic while logging; what it holds is still the last look.
        let mut seen = self.seen.lock().unwrap_or_else(|error| error.into_inner());
        if *seen != described {
            tracing::info!(found = %described.join(", "), "stealth-lan on this machine");
            *seen = described;
        }
        installed
            .into_iter()
            .map(|(name, _)| name.to_owned())
            .collect()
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

    #[test]
    fn test_legacy_services_reads_without_failing() {
        let services = WindowsProbe::new().legacy_services();
        assert!(
            services
                .iter()
                .all(|name| LEGACY_SERVICES.contains(&name.as_str()))
        );
    }
}

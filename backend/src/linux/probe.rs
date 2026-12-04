//! Read-only checks of this machine: who holds a UDP port, and which stealth-lan parts are
//! installed.

use std::{fs, io, path::Path, sync::Mutex};

use shared::PortHealth;

use crate::proc_net::{socket_inode, udp_inodes};

/// The units stealth-lan installs on Linux, and where systemd keeps each.
const LEGACY_UNITS: [(&str, &str); 3] = [
    ("wgframe.service", "/etc/systemd/system/wgframe.service"),
    ("sing-box.service", "/etc/systemd/system/sing-box.service"),
    (
        "wg-quick@wg0",
        "/etc/systemd/system/multi-user.target.wants/wg-quick@wg0.service",
    ),
];
/// Logged when present, never touched.
const LEGACY_PATHS: [&str; 4] = [
    "/sys/class/net/wg0",
    "/etc/wireguard/wg0.conf",
    "/etc/stealth-lan",
    "/usr/local/etc/stealth-lan",
];
const UDP_TABLES: [&str; 2] = ["/proc/net/udp", "/proc/net/udp6"];

/// The system checks of this machine.
#[derive(Debug, Default)]
pub struct LinuxProbe {
    /// What the last look found, so each change is logged once.
    seen: Mutex<Vec<String>>,
}

impl LinuxProbe {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reports UDP `port`: free, held by this process, or held by another.
    pub fn udp_port(&self, port: u16) -> PortHealth {
        match udp_owner(port) {
            Ok(Some(Owner::This)) => PortHealth::Listening,
            Ok(Some(Owner::Process(pid))) => PortHealth::InUse {
                by: Some(format!("process {pid}")),
            },
            Ok(Some(Owner::Unknown)) => PortHealth::InUse { by: None },
            Ok(None) => PortHealth::NotListening,
            Err(error) => {
                tracing::warn!(%error, port, "reading the UDP sockets failed");
                PortHealth::NotListening
            }
        }
    }

    /// Names the stealth-lan units installed here. Nothing is stopped or changed.
    pub fn legacy_services(&self) -> Vec<String> {
        let installed: Vec<&str> = LEGACY_UNITS
            .iter()
            .filter(|(_, path)| Path::new(path).exists())
            .map(|(name, _)| *name)
            .collect();
        let described: Vec<String> = installed
            .iter()
            .copied()
            .chain(
                LEGACY_PATHS
                    .into_iter()
                    .filter(|path| Path::new(path).exists()),
            )
            .map(str::to_owned)
            .collect();
        // A poisoned lock only means a panic while logging; what it holds is still the last look.
        let mut seen = self.seen.lock().unwrap_or_else(|error| error.into_inner());
        if *seen != described {
            tracing::info!(found = %described.join(", "), "stealth-lan on this machine");
            *seen = described;
        }
        installed.into_iter().map(str::to_owned).collect()
    }
}

enum Owner {
    This,
    Process(u32),
    /// A socket no readable process holds, such as one in another network namespace's view.
    Unknown,
}

fn udp_owner(port: u16) -> io::Result<Option<Owner>> {
    let mut inodes = Vec::new();
    for table in UDP_TABLES {
        match fs::read_to_string(table) {
            Ok(text) => inodes.extend(udp_inodes(&text, port)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if inodes.is_empty() {
        return Ok(None);
    }
    if holds(Path::new("/proc/self/fd"), &inodes) {
        return Ok(Some(Owner::This));
    }
    for entry in fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        if holds(&entry.path().join("fd"), &inodes) {
            return Ok(Some(Owner::Process(pid)));
        }
    }
    Ok(Some(Owner::Unknown))
}

/// Whether a descriptor in `fds` is one of the sockets `inodes`. Unreadable folders hold none.
fn holds(fds: &Path, inodes: &[u64]) -> bool {
    let Ok(entries) = fs::read_dir(fds) else {
        return false;
    };
    entries.flatten().any(|entry| {
        fs::read_link(entry.path())
            .ok()
            .and_then(|link| socket_inode(&link.to_string_lossy()))
            .is_some_and(|inode| inodes.contains(&inode))
    })
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, UdpSocket};

    use super::*;

    #[test]
    fn test_a_port_this_process_holds_is_listening() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(LinuxProbe::new().udp_port(port), PortHealth::Listening);
        drop(socket);
        assert_eq!(LinuxProbe::new().udp_port(port), PortHealth::NotListening);
    }
}

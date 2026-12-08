//! Read-only checks of this machine: who holds a UDP port.

use std::{fs, io, path::Path};

use shared::PortHealth;

use crate::proc_net::{socket_inode, udp_inodes};

const UDP_TABLES: [&str; 2] = ["/proc/net/udp", "/proc/net/udp6"];

/// The system checks of this machine.
#[derive(Debug, Default)]
pub struct LinuxProbe;

impl LinuxProbe {
    pub fn new() -> Self {
        Self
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

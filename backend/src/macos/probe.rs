//! Read-only checks of this Mac: who holds a UDP port.

use std::process::Command;

use shared::PortHealth;

use crate::macos_output::lsof_pids;

/// The system checks of this Mac.
#[derive(Debug, Default)]
pub struct MacProbe;

impl MacProbe {
    pub fn new() -> Self {
        Self
    }

    /// Reports UDP `port`: free, held by this process, or held by another.
    pub fn udp_port(&self, port: u16) -> PortHealth {
        // lsof exits with 1 when nothing matches, so only its output counts.
        match Command::new("lsof")
            .args(["-nP", &format!("-iUDP:{port}"), "-F", "p"])
            .output()
        {
            Ok(output) => holder(&lsof_pids(&String::from_utf8_lossy(&output.stdout))),
            Err(error) => {
                tracing::warn!(%error, port, "starting lsof failed");
                PortHealth::NotListening
            }
        }
    }
}

fn holder(pids: &[u32]) -> PortHealth {
    let this = std::process::id();
    if pids.contains(&this) {
        return PortHealth::Listening;
    }
    match pids.first() {
        Some(pid) => PortHealth::InUse {
            by: Some(format!("process {pid}")),
        },
        None => PortHealth::NotListening,
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, UdpSocket};

    use super::*;

    #[test]
    fn test_holder_tells_this_process_from_another() {
        assert_eq!(holder(&[]), PortHealth::NotListening);
        assert_eq!(holder(&[std::process::id()]), PortHealth::Listening);
        assert_eq!(
            holder(&[1]),
            PortHealth::InUse {
                by: Some("process 1".to_owned())
            }
        );
    }

    #[test]
    fn test_a_port_this_process_holds_is_listening() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(MacProbe::new().udp_port(port), PortHealth::Listening);
        drop(socket);
        assert_eq!(MacProbe::new().udp_port(port), PortHealth::NotListening);
    }
}

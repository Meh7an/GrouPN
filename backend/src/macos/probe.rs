//! Read-only checks of this Mac: who holds a UDP port.

use std::io;

use shared::{PortHealth, Protocol};
use tokio::task::spawn_blocking;

use super::owners::LibProc;
use crate::{app_owners::Walk, batch::Table};

/// The system checks of this Mac.
#[derive(Debug, Default)]
pub struct MacProbe;

impl MacProbe {
    pub fn new() -> Self {
        Self
    }

    /// Reports UDP `port`: free, held by this process, or held by another. It reads the
    /// processes' descriptors itself: the agent's start and its health pass wait for the answer,
    /// and on a busy Mac a run of `lsof` took more than 5 s.
    pub async fn udp_port(&self, port: u16) -> PortHealth {
        let read = spawn_blocking(move || holders(port))
            .await
            .map_err(io::Error::other)
            .and_then(|read| read);
        match read {
            Ok(pids) => holder(&pids),
            Err(error) => {
                tracing::warn!(%error, port, "reading the UDP sockets failed");
                PortHealth::NotListening
            }
        }
    }
}

/// The processes with a UDP socket on `port`. Only root sees those of other users.
fn holders(port: u16) -> io::Result<Vec<u32>> {
    let sockets = Walk::new(LibProc::default()).read(Protocol::Udp)?;
    Ok(sockets
        .into_iter()
        .filter(|socket| socket.local.port() == port && !socket.closed)
        .map(|socket| socket.pid)
        .collect())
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

    #[tokio::test]
    async fn test_a_port_this_process_holds_is_listening() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert_eq!(MacProbe::new().udp_port(port).await, PortHealth::Listening);
    }

    #[tokio::test]
    async fn test_a_port_only_a_tcp_socket_holds_is_free() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert_ne!(MacProbe::new().udp_port(port).await, PortHealth::Listening);
    }
}

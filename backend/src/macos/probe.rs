//! Read-only checks of this Mac: who holds a UDP port, and which stealth-lan parts are installed
//! or running (its launchd daemons, the WireGuard app's tunnel).

use std::{fs, io, process::Command, sync::Mutex};

use shared::PortHealth;

use super::sys;
use crate::macos_output::{active_wireguard_tunnels, lsof_pids};

const LAUNCH_DAEMONS: &str = "/Library/LaunchDaemons";
const LEGACY_PREFIX: &str = "stealth-lan.";

/// The system checks of this Mac.
#[derive(Debug, Default)]
pub struct MacProbe {
    /// What the last look found, so each change is logged once.
    seen: Mutex<Vec<String>>,
}

impl MacProbe {
    pub fn new() -> Self {
        Self::default()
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

    /// Names the stealth-lan daemons installed here and the WireGuard app tunnels that are up.
    /// Nothing is stopped or changed.
    pub fn legacy_services(&self) -> Vec<String> {
        let daemons = legacy_daemons().unwrap_or_else(|error| {
            tracing::warn!(%error, "listing {LAUNCH_DAEMONS} failed");
            Vec::new()
        });
        let tunnels = sys::run("scutil", &["--nc", "list"])
            .map(|output| active_wireguard_tunnels(&output))
            .unwrap_or_default();
        let found: Vec<String> = daemons
            .into_iter()
            .chain(
                tunnels
                    .into_iter()
                    .map(|name| format!("WireGuard app tunnel {name}")),
            )
            .collect();
        // A poisoned lock only means a panic while logging; what it holds is still the last look.
        let mut seen = self.seen.lock().unwrap_or_else(|error| error.into_inner());
        if *seen != found {
            let loaded: Vec<&String> = found
                .iter()
                .filter(|name| {
                    name.starts_with(LEGACY_PREFIX)
                        && sys::run("launchctl", &["print", &format!("system/{name}")]).is_ok()
                })
                .collect();
            tracing::info!(
                found = %found.join(", "),
                loaded = ?loaded,
                "stealth-lan on this Mac"
            );
            seen.clone_from(&found);
        }
        found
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

/// The labels of the `stealth-lan.*` plists in `/Library/LaunchDaemons`.
fn legacy_daemons() -> io::Result<Vec<String>> {
    let mut labels: Vec<String> = fs::read_dir(LAUNCH_DAEMONS)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let label = name.strip_suffix(".plist")?;
            label.starts_with(LEGACY_PREFIX).then(|| label.to_owned())
        })
        .collect();
    labels.sort();
    Ok(labels)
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

    #[test]
    fn test_legacy_daemons_reads_the_launch_daemons_folder() {
        assert!(legacy_daemons().is_ok());
    }
}

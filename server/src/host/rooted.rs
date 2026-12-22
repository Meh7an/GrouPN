use std::{
    fs,
    io::ErrorKind,
    net::SocketAddrV4,
    path::{Path, PathBuf},
    time::Duration,
};

use overlay_core::FileMode;
use shared::HostNumber;

use super::{DirMode, Host, HostError, UnitAction, UnitState};
use crate::link::Link;

/// A copy of the hub's installed files in a local folder, read-only: `/etc/wireguard/wg0.conf`
/// is read from `<root>/etc/wireguard/wg0.conf`. The import and the installed-files check run
/// against it away from the hub; every change and command is refused.
#[derive(Debug, Clone)]
pub struct RootedHost {
    root: PathBuf,
}

impl RootedHost {
    /// Reads the hub's files under `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn local_path(&self, path: &Path) -> PathBuf {
        self.root.join(path.strip_prefix("/").unwrap_or(path))
    }
}

impl Host for RootedHost {
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError> {
        let local = self.local_path(path);
        match fs::read(&local) {
            Ok(contents) => Ok(Some(contents)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(source) => Err(HostError::File {
                action: "read",
                path: local.display().to_string(),
                source,
            }),
        }
    }

    fn write_file(&self, _path: &Path, _contents: &[u8], _mode: FileMode) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "write a file",
        })
    }

    fn wg_latest_handshakes(&self, _link: &Link) -> Result<String, HostError> {
        Err(HostError::ReadOnly {
            action: "run wg show",
        })
    }

    fn wg_syncconf(&self, _link: &Link, _config: &str) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "run wg syncconf",
        })
    }

    fn set_phone_route(&self, _link: &Link, _host: HostNumber, _mtu: u16) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "change a route",
        })
    }

    fn remove_phone_route(&self, _link: &Link, _host: HostNumber) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "change a route",
        })
    }

    fn reload_sing_box(&self) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "reload sing-box",
        })
    }

    fn reload_hub(&self) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "reload the hub server",
        })
    }

    fn file_exists(&self, path: &Path) -> Result<bool, HostError> {
        let local = self.local_path(path);
        local.try_exists().map_err(|source| HostError::File {
            action: "look for",
            path: local.display().to_string(),
            source,
        })
    }

    fn unit_action(&self, _action: UnitAction, _unit: &str) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "change a unit",
        })
    }

    fn daemon_reload(&self) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "reload systemd",
        })
    }

    fn unit_state(&self, _unit: &str) -> Result<UnitState, HostError> {
        Err(HostError::ReadOnly {
            action: "ask systemd about a unit",
        })
    }

    fn check_hub_config(&self, _binary: &str) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "run groupn-hub check",
        })
    }

    fn ensure_dir(&self, _path: &Path, _mode: DirMode) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "create a directory",
        })
    }

    fn wg_available(&self) -> Result<(), HostError> {
        Err(HostError::ReadOnly { action: "run wg" })
    }

    fn tcp_reachable(&self, _address: SocketAddrV4, _timeout: Duration) -> bool {
        false
    }

    fn load_sysctl(&self, _path: &Path) -> Result<(), HostError> {
        Err(HostError::ReadOnly {
            action: "run sysctl",
        })
    }

    fn run(&self, _command: &[&str]) -> Result<String, HostError> {
        Err(HostError::ReadOnly {
            action: "run a setup command",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rooted_host_reads_under_its_root_and_refuses_changes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("etc/wireguard")).unwrap();
        fs::write(dir.path().join("etc/wireguard/wg0.conf"), "[Interface]\n").unwrap();
        let host = RootedHost::new(dir.path());

        let read = host
            .read_file(Path::new("/etc/wireguard/wg0.conf"))
            .unwrap();
        assert_eq!(read.as_deref(), Some(&b"[Interface]\n"[..]));
        assert_eq!(
            host.read_file(Path::new("/etc/groupn/cdn.key")).unwrap(),
            None
        );
        assert!(matches!(
            host.write_file(Path::new("/etc/wireguard/wg0.conf"), b"", FileMode::Secret),
            Err(HostError::ReadOnly { .. })
        ));
        assert!(matches!(
            host.wg_syncconf(
                &Link {
                    interface: crate::link::WgInterface::default(),
                    overlay: shared::Overlay::DEFAULT,
                },
                ""
            ),
            Err(HostError::ReadOnly { .. })
        ));
        assert!(
            !fs::read_to_string(dir.path().join("etc/wireguard/wg0.conf"))
                .unwrap()
                .is_empty()
        );
    }
}

//! What the companion does on the hub outside its database: the installed files, WireGuard,
//! the phones' MTU routes, sing-box and the service probes.
//!
//! The logic only talks to the hub through [`Host`], so every test runs on a recording fake.
//! [`SystemHost`] is the real one, on std; [`RootedHost`] reads a local copy of the hub's
//! files and changes nothing.

#[cfg(any(test, feature = "test-support"))]
pub mod fake;
mod rooted;

use std::{net::SocketAddrV4, path::Path, time::Duration};

use overlay_core::FileMode;
pub use rooted::RootedHost;
use shared::HostNumber;

/// The hub's WireGuard interface.
pub const WG_INTERFACE: &str = "wg0";

/// The systemd unit that runs the server's sing-box.
pub const SING_BOX_UNIT: &str = "sing-box.service";

/// Why a step on the hub failed. Command output is kept only from stderr, which never holds
/// a key for the commands run here.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("cannot {action} {path}: {source}")]
    File {
        action: &'static str,
        path: String,
        source: std::io::Error,
    },
    #[error("cannot run {command}: {source}")]
    Spawn {
        command: &'static str,
        source: std::io::Error,
    },
    #[error("{command} failed ({status}): {stderr}")]
    Command {
        command: &'static str,
        status: String,
        stderr: String,
    },
    #[error("{command} printed line {line} in a form the server cannot read")]
    Output { command: &'static str, line: usize },
    #[error("cannot {action}: the hub is a read-only copy")]
    ReadOnly { action: &'static str },
}

/// The hub, as the companion changes and observes it.
pub trait Host: Sync {
    /// Reads an installed file; `None` when it does not exist.
    ///
    /// # Errors
    /// [`HostError::File`] for any other failure.
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError>;

    /// Replaces a file in one step with `contents` and `mode`.
    ///
    /// # Errors
    /// [`HostError::File`].
    fn write_file(&self, path: &Path, contents: &[u8], mode: FileMode) -> Result<(), HostError>;

    /// Returns `wg show wg0 latest-handshakes`: one line per peer, its public key and the Unix
    /// time of its latest handshake (0 if none). Unlike `dump`, it never prints a private key.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn wg_latest_handshakes(&self) -> Result<String, HostError>;

    /// Hands WireGuard a new configuration through `wg syncconf`, which adds, changes and
    /// removes peers without touching the sessions of the others.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn wg_syncconf(&self, config: &str) -> Result<(), HostError>;

    /// Adds or replaces the route to a phone, capped at `mtu`, as the server's PostUp does.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn set_phone_route(&self, host: HostNumber, mtu: u16) -> Result<(), HostError>;

    /// Removes the route to a phone; a route that is already gone is not an error.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn remove_phone_route(&self, host: HostNumber) -> Result<(), HostError>;

    /// Makes sing-box read its config again. Its live connections drop either way (measured
    /// on sing-box 1.14.4), so the nodes' streams redial.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn reload_sing_box(&self) -> Result<(), HostError>;

    /// Whether a TCP connection to `address` opens within `timeout`.
    fn tcp_reachable(&self, address: SocketAddrV4, timeout: Duration) -> bool;
}

#[cfg(unix)]
pub use system::SystemHost;

#[cfg(unix)]
mod system {
    use std::{
        fs::{self, OpenOptions, Permissions},
        io::{ErrorKind, Write},
        net::{SocketAddrV4, TcpStream},
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        time::Duration,
    };

    use overlay_core::FileMode;
    use shared::HostNumber;

    use super::{Host, HostError, SING_BOX_UNIT, WG_INTERFACE};

    /// The hub itself: files through std, commands through `wg`, `ip` and `systemctl`.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct SystemHost;

    impl Host for SystemHost {
        fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError> {
            match fs::read(path) {
                Ok(contents) => Ok(Some(contents)),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
                Err(source) => Err(file_error("read", path, source)),
            }
        }

        fn write_file(
            &self,
            path: &Path,
            contents: &[u8],
            mode: FileMode,
        ) -> Result<(), HostError> {
            let staged = staged_path(path);
            let write = || -> std::io::Result<()> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(mode.unix_mode())
                    .open(&staged)?;
                file.set_permissions(Permissions::from_mode(mode.unix_mode()))?;
                file.write_all(contents)?;
                file.sync_all()?;
                fs::rename(&staged, path)
            };
            write().map_err(|source| file_error("write", path, source))
        }

        fn wg_latest_handshakes(&self) -> Result<String, HostError> {
            run(
                "wg show latest-handshakes",
                "wg",
                &["show", WG_INTERFACE, "latest-handshakes"],
                None,
            )
        }

        fn wg_syncconf(&self, config: &str) -> Result<(), HostError> {
            run(
                "wg syncconf",
                "wg",
                &["syncconf", WG_INTERFACE, "/dev/stdin"],
                Some(config),
            )
            .map(drop)
        }

        fn set_phone_route(&self, host: HostNumber, mtu: u16) -> Result<(), HostError> {
            let route = host_route(host);
            let mtu = mtu.to_string();
            run(
                "ip route replace",
                "ip",
                &["route", "replace", &route, "dev", WG_INTERFACE, "mtu", &mtu],
                None,
            )
            .map(drop)
        }

        fn remove_phone_route(&self, host: HostNumber) -> Result<(), HostError> {
            let route = host_route(host);
            match run(
                "ip route del",
                "ip",
                &["route", "del", &route, "dev", WG_INTERFACE],
                None,
            ) {
                Err(HostError::Command { stderr, .. }) if stderr.contains("No such process") => {
                    Ok(())
                }
                result => result.map(drop),
            }
        }

        fn reload_sing_box(&self) -> Result<(), HostError> {
            run(
                "systemctl kill",
                "systemctl",
                &["kill", "--kill-whom=main", "--signal=HUP", SING_BOX_UNIT],
                None,
            )
            .map(drop)
        }

        fn tcp_reachable(&self, address: SocketAddrV4, timeout: Duration) -> bool {
            TcpStream::connect_timeout(&address.into(), timeout).is_ok()
        }
    }

    fn file_error(action: &'static str, path: &Path, source: std::io::Error) -> HostError {
        HostError::File {
            action,
            path: path.display().to_string(),
            source,
        }
    }

    /// The new contents are written beside the target and renamed over it, so a reader never
    /// sees half a file.
    fn staged_path(path: &Path) -> PathBuf {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        path.with_file_name(format!(".{name}.groupn-new"))
    }

    fn host_route(host: HostNumber) -> String {
        format!("{}/32", host.address())
    }

    fn run(
        command: &'static str,
        program: &str,
        args: &[&str],
        stdin: Option<&str>,
    ) -> Result<String, HostError> {
        let spawn_error = |source| HostError::Spawn { command, source };
        let mut child = Command::new(program)
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(spawn_error)?;
        if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(input.as_bytes()).map_err(spawn_error)?;
        }
        let output = child.wait_with_output().map_err(spawn_error)?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(HostError::Command {
                command,
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            })
        }
    }
}

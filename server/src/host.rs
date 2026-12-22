//! What the companion does on the hub outside its database: the installed files, WireGuard,
//! the phones' MTU routes, the engine's systemd units (sing-box or `groupn-hub`) and the
//! service probes.
//!
//! The logic only talks to the hub through [`Host`], so every test runs on a recording fake.
//! [`SystemHost`] is the real one, on std; [`RootedHost`] reads a local copy of the hub's
//! files and changes nothing.

#[cfg(any(test, feature = "test-support"))]
pub mod fake;
mod rooted;

use std::{
    fmt,
    net::SocketAddrV4,
    path::Path,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use overlay_core::FileMode;
pub use rooted::RootedHost;
use shared::HostNumber;

use crate::{engine::Engine, link::Link};

/// The systemd unit that runs the server's sing-box.
pub const SING_BOX_UNIT: &str = "sing-box.service";

/// The systemd unit that runs wgframe beside sing-box.
pub const WGFRAME_UNIT: &str = "wgframe.service";

/// The systemd unit that runs the hub server, in sing-box's place.
pub const HUB_UNIT: &str = "groupn-hub.service";

/// The systemd unit that runs the companion itself.
pub const COMPANION_UNIT: &str = "groupn-server.service";

/// Who may use a directory the companion creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirMode {
    /// 0700: keys and bundles live in it.
    Private,
    /// 0755: configuration that is not secret by itself.
    Public,
}

impl DirMode {
    /// Returns the Unix permission bits.
    pub const fn unix_mode(self) -> u32 {
        match self {
            Self::Private => 0o700,
            Self::Public => 0o755,
        }
    }
}

/// What `systemctl` does to one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitAction {
    Start,
    Stop,
    Enable,
    Disable,
}

impl UnitAction {
    /// The `systemctl` subcommand.
    pub const fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }
}

/// What `systemctl is-active` says about one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitState {
    Active,
    /// Starting, or, for a unit with `Restart=always` that was started, waiting to restart
    /// after it exited.
    Activating,
    Failed,
    Inactive,
    /// Any other word, or none: `deactivating`, `reloading`, `unknown`.
    Other,
}

impl UnitState {
    /// Reads the output of `systemctl is-active`.
    pub fn parse(output: &str) -> Self {
        match output.trim() {
            "active" => Self::Active,
            "activating" => Self::Activating,
            "failed" => Self::Failed,
            "inactive" => Self::Inactive,
            _ => Self::Other,
        }
    }
}

impl fmt::Display for UnitState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Active => "active",
            Self::Activating => "activating",
            Self::Failed => "failed",
            Self::Inactive => "inactive",
            Self::Other => "in an unknown state",
        })
    }
}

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
    #[error("`{command}` failed: {detail}")]
    Run { command: String, detail: String },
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

    /// Returns `wg show <interface> latest-handshakes`: one line per peer, its public key and
    /// the Unix time of its latest handshake (0 if none). Unlike `dump`, it never prints a
    /// private key.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn wg_latest_handshakes(&self, link: &Link) -> Result<String, HostError>;

    /// Hands WireGuard a new configuration through `wg syncconf`, which adds, changes and
    /// removes peers without touching the sessions of the others.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn wg_syncconf(&self, link: &Link, config: &str) -> Result<(), HostError>;

    /// Adds or replaces the route to a phone, capped at `mtu`, as the server's PostUp does.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn set_phone_route(&self, link: &Link, host: HostNumber, mtu: u16) -> Result<(), HostError>;

    /// Removes the route to a phone; a route that is already gone is not an error.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn remove_phone_route(&self, link: &Link, host: HostNumber) -> Result<(), HostError>;

    /// Makes sing-box read its config again. Its live connections drop either way (measured
    /// on sing-box 1.14.4), so the nodes' streams redial.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn reload_sing_box(&self) -> Result<(), HostError>;

    /// Makes the hub server read `hub.json` and the CDN certificate again with a SIGHUP to its
    /// main process; live connections stay up.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn reload_hub(&self) -> Result<(), HostError>;

    /// Whether a file exists.
    ///
    /// # Errors
    /// [`HostError::File`] for a failure other than the file being absent.
    fn file_exists(&self, path: &Path) -> Result<bool, HostError>;

    /// Starts, stops, enables or disables a systemd unit.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn unit_action(&self, action: UnitAction, unit: &str) -> Result<(), HostError>;

    /// Makes systemd read the unit files again.
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn daemon_reload(&self) -> Result<(), HostError>;

    /// A unit's state (`systemctl is-active`); a unit that is not active, or does not exist,
    /// is not an error.
    ///
    /// # Errors
    /// [`HostError::Spawn`].
    fn unit_state(&self, unit: &str) -> Result<UnitState, HostError>;

    /// Whether a unit is active.
    ///
    /// # Errors
    /// As [`Host::unit_state`].
    fn unit_active(&self, unit: &str) -> Result<bool, HostError> {
        Ok(self.unit_state(unit)? == UnitState::Active)
    }

    /// Runs `<binary> check --config /etc/groupn/hub.json`, with the hub binary found by
    /// [`crate::hub_binary::resolve`].
    ///
    /// # Errors
    /// [`HostError::Spawn`] when the binary cannot run; [`HostError::Command`], with its
    /// stderr, when it rejects the config.
    fn check_hub_config(&self, binary: &str) -> Result<(), HostError>;

    /// Makes the directory, and any missing parents, with `mode`. A directory that exists is
    /// left as it is.
    ///
    /// # Errors
    /// [`HostError::File`].
    fn ensure_dir(&self, path: &Path, mode: DirMode) -> Result<(), HostError>;

    /// Checks that `wg` runs (`wg --version`).
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn wg_available(&self) -> Result<(), HostError>;

    /// Whether a TCP connection to `address` opens within `timeout`.
    fn tcp_reachable(&self, address: SocketAddrV4, timeout: Duration) -> bool;

    /// Applies the settings in a `sysctl.d` file now (`sysctl -p FILE`).
    ///
    /// # Errors
    /// [`HostError::Spawn`] or [`HostError::Command`].
    fn load_sysctl(&self, path: &Path) -> Result<(), HostError>;

    /// Runs one of the setup's commands (a package manager, `tar`, `install`, a firewall tool)
    /// and returns its standard output. `command[0]` is the program.
    ///
    /// # Errors
    /// [`HostError::Run`] when it cannot start or exits with a failure, with its stderr.
    fn run(&self, command: &[&str]) -> Result<String, HostError>;
}

/// A [`Host`] that holds back the engine's reload, sing-box's or the hub server's, and passes
/// every other step to `host`, so a request can be answered before the reload drops the REALITY
/// stream the answer travels on.
#[derive(Debug)]
pub struct HeldReload<'a, H> {
    host: &'a H,
    owed: Mutex<Option<Engine>>,
}

impl<'a, H: Host> HeldReload<'a, H> {
    pub fn new(host: &'a H) -> Self {
        Self {
            host,
            owed: Mutex::new(None),
        }
    }

    /// The engine a step asked to reload, if any; the caller reloads it later.
    pub fn owed(&self) -> Option<Engine> {
        *self.owed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hold(&self, engine: Engine) {
        *self.owed.lock().unwrap_or_else(PoisonError::into_inner) = Some(engine);
    }
}

impl<H: Host> Host for HeldReload<'_, H> {
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError> {
        self.host.read_file(path)
    }

    fn write_file(&self, path: &Path, contents: &[u8], mode: FileMode) -> Result<(), HostError> {
        self.host.write_file(path, contents, mode)
    }

    fn wg_latest_handshakes(&self, link: &Link) -> Result<String, HostError> {
        self.host.wg_latest_handshakes(link)
    }

    fn wg_syncconf(&self, link: &Link, config: &str) -> Result<(), HostError> {
        self.host.wg_syncconf(link, config)
    }

    fn set_phone_route(&self, link: &Link, host: HostNumber, mtu: u16) -> Result<(), HostError> {
        self.host.set_phone_route(link, host, mtu)
    }

    fn remove_phone_route(&self, link: &Link, host: HostNumber) -> Result<(), HostError> {
        self.host.remove_phone_route(link, host)
    }

    fn reload_sing_box(&self) -> Result<(), HostError> {
        self.hold(Engine::SingBox);
        Ok(())
    }

    fn reload_hub(&self) -> Result<(), HostError> {
        self.hold(Engine::Hub);
        Ok(())
    }

    fn file_exists(&self, path: &Path) -> Result<bool, HostError> {
        self.host.file_exists(path)
    }

    fn unit_action(&self, action: UnitAction, unit: &str) -> Result<(), HostError> {
        self.host.unit_action(action, unit)
    }

    fn daemon_reload(&self) -> Result<(), HostError> {
        self.host.daemon_reload()
    }

    fn unit_state(&self, unit: &str) -> Result<UnitState, HostError> {
        self.host.unit_state(unit)
    }

    fn check_hub_config(&self, binary: &str) -> Result<(), HostError> {
        self.host.check_hub_config(binary)
    }

    fn ensure_dir(&self, path: &Path, mode: DirMode) -> Result<(), HostError> {
        self.host.ensure_dir(path, mode)
    }

    fn wg_available(&self) -> Result<(), HostError> {
        self.host.wg_available()
    }

    fn tcp_reachable(&self, address: SocketAddrV4, timeout: Duration) -> bool {
        self.host.tcp_reachable(address, timeout)
    }

    fn load_sysctl(&self, path: &Path) -> Result<(), HostError> {
        self.host.load_sysctl(path)
    }

    fn run(&self, command: &[&str]) -> Result<String, HostError> {
        self.host.run(command)
    }
}

#[cfg(test)]
mod tests {
    use fake::{Call, FakeHost};

    use super::*;

    #[test]
    fn test_unit_state_reads_the_word_systemctl_prints() {
        for (output, state) in [
            ("active\n", UnitState::Active),
            ("activating\n", UnitState::Activating),
            ("failed\n", UnitState::Failed),
            ("inactive\n", UnitState::Inactive),
            ("deactivating\n", UnitState::Other),
            ("unknown\n", UnitState::Other),
            ("", UnitState::Other),
        ] {
            assert_eq!(UnitState::parse(output), state, "{output:?}");
        }
        assert_eq!(UnitState::Failed.to_string(), "failed");
    }

    #[test]
    fn test_fake_unit_state_follows_the_script_then_keeps_its_last_state() {
        let fake = FakeHost::default()
            .with_active_unit("a.service")
            .with_unit_states("b.service", &[UnitState::Inactive, UnitState::Failed]);
        assert_eq!(fake.unit_state("a.service").unwrap(), UnitState::Active);
        assert!(fake.unit_active("a.service").unwrap());
        assert_eq!(fake.unit_state("c.service").unwrap(), UnitState::Inactive);
        for expected in [UnitState::Inactive, UnitState::Failed, UnitState::Failed] {
            assert_eq!(fake.unit_state("b.service").unwrap(), expected);
        }
        assert_eq!(fake.state_reads("b.service"), 3);
    }

    #[test]
    fn test_failed_hub_check_error_carries_the_hosts_stderr() {
        let fake = FakeHost::default().failing_hub_check("parsing hub.json: unknown field");
        let error = fake.check_hub_config("/usr/bin/groupn-hub").unwrap_err();
        assert!(matches!(error, HostError::Command { .. }));
        assert!(
            error
                .to_string()
                .contains("parsing hub.json: unknown field")
        );
    }

    #[test]
    fn test_held_reload_holds_either_engines_reload_and_passes_the_rest() {
        let fake = FakeHost::default();
        let held = HeldReload::new(&fake);
        assert_eq!(held.owed(), None);
        held.daemon_reload().unwrap();
        held.reload_hub().unwrap();
        assert_eq!(held.owed(), Some(Engine::Hub));

        let held = HeldReload::new(&fake);
        held.reload_sing_box().unwrap();
        assert_eq!(held.owed(), Some(Engine::SingBox));
        assert_eq!(fake.take_calls(), [Call::DaemonReload]);
    }
}

#[cfg(unix)]
pub use system::SystemHost;

#[cfg(unix)]
mod system {
    use std::{
        fs::{self, DirBuilder, OpenOptions, Permissions},
        io::{ErrorKind, Write},
        net::{SocketAddrV4, TcpStream},
        os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        time::Duration,
    };

    use overlay_core::FileMode;
    use shared::{HostNumber, hub::HUB_CONFIG_PATH};

    use super::{DirMode, HUB_UNIT, Host, HostError, SING_BOX_UNIT, UnitAction, UnitState};
    use crate::link::Link;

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
            write().map_err(|source| {
                let _ = fs::remove_file(&staged);
                file_error("write", path, source)
            })
        }

        fn wg_latest_handshakes(&self, link: &Link) -> Result<String, HostError> {
            run(
                "wg show latest-handshakes",
                "wg",
                &["show", link.interface.name(), "latest-handshakes"],
                None,
            )
        }

        fn wg_syncconf(&self, link: &Link, config: &str) -> Result<(), HostError> {
            run(
                "wg syncconf",
                "wg",
                &["syncconf", link.interface.name(), "/dev/stdin"],
                Some(config),
            )
            .map(drop)
        }

        fn set_phone_route(
            &self,
            link: &Link,
            host: HostNumber,
            mtu: u16,
        ) -> Result<(), HostError> {
            let route = host_route(link, host);
            let mtu = mtu.to_string();
            let device = link.interface.name();
            run(
                "ip route replace",
                "ip",
                &["route", "replace", &route, "dev", device, "mtu", &mtu],
                None,
            )
            .map(drop)
        }

        fn remove_phone_route(&self, link: &Link, host: HostNumber) -> Result<(), HostError> {
            let route = host_route(link, host);
            match run(
                "ip route del",
                "ip",
                &["route", "del", &route, "dev", link.interface.name()],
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

        fn reload_hub(&self) -> Result<(), HostError> {
            run(
                "systemctl kill",
                "systemctl",
                &["kill", "--kill-whom=main", "--signal=HUP", HUB_UNIT],
                None,
            )
            .map(drop)
        }

        fn file_exists(&self, path: &Path) -> Result<bool, HostError> {
            path.try_exists()
                .map_err(|source| file_error("look for", path, source))
        }

        fn unit_action(&self, action: UnitAction, unit: &str) -> Result<(), HostError> {
            let command = match action {
                UnitAction::Start => "systemctl start",
                UnitAction::Stop => "systemctl stop",
                UnitAction::Enable => "systemctl enable",
                UnitAction::Disable => "systemctl disable",
            };
            run(command, "systemctl", &[action.verb(), unit], None).map(drop)
        }

        fn daemon_reload(&self) -> Result<(), HostError> {
            run(
                "systemctl daemon-reload",
                "systemctl",
                &["daemon-reload"],
                None,
            )
            .map(drop)
        }

        fn unit_state(&self, unit: &str) -> Result<UnitState, HostError> {
            // The exit status is non-zero for every state but `active`, so only stdout counts.
            let output = Command::new("systemctl")
                .args(["is-active", unit])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .map_err(|source| HostError::Spawn {
                    command: "systemctl is-active",
                    source,
                })?;
            Ok(UnitState::parse(&String::from_utf8_lossy(&output.stdout)))
        }

        fn check_hub_config(&self, binary: &str) -> Result<(), HostError> {
            run(
                "groupn-hub check",
                binary,
                &["check", "--config", HUB_CONFIG_PATH],
                None,
            )
            .map(drop)
        }

        fn ensure_dir(&self, path: &Path, mode: DirMode) -> Result<(), HostError> {
            let exists = path
                .try_exists()
                .map_err(|source| file_error("look for", path, source))?;
            if exists {
                return Ok(());
            }
            let create = || -> std::io::Result<()> {
                DirBuilder::new()
                    .recursive(true)
                    .mode(mode.unix_mode())
                    .create(path)?;
                fs::set_permissions(path, Permissions::from_mode(mode.unix_mode()))
            };
            create().map_err(|source| file_error("create", path, source))
        }

        fn wg_available(&self) -> Result<(), HostError> {
            run("wg --version", "wg", &["--version"], None).map(drop)
        }

        fn tcp_reachable(&self, address: SocketAddrV4, timeout: Duration) -> bool {
            TcpStream::connect_timeout(&address.into(), timeout).is_ok()
        }

        fn load_sysctl(&self, path: &Path) -> Result<(), HostError> {
            let path = path.to_string_lossy();
            run("sysctl -p", "sysctl", &["-p", &path], None).map(drop)
        }

        fn run(&self, command: &[&str]) -> Result<String, HostError> {
            let failed = |detail: String| HostError::Run {
                command: command.join(" "),
                detail,
            };
            let (program, args) = command
                .split_first()
                .ok_or_else(|| failed("no program".to_owned()))?;
            let output = Command::new(program)
                .args(args)
                .stdin(Stdio::null())
                .output()
                .map_err(|error| failed(error.to_string()))?;
            if output.status.success() {
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(failed(format!("{}: {}", output.status, stderr.trim())))
            }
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

    fn host_route(link: &Link, host: HostNumber) -> String {
        format!("{}/32", host.address(link.overlay))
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

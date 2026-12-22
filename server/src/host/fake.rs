use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::SocketAddrV4,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use overlay_core::FileMode;
use shared::HostNumber;

use super::{DirMode, Host, HostError, UnitAction, UnitState};
use crate::link::Link;

/// One step the companion took on the fake hub, in order. Questions (a unit's state, a file's
/// existence, a port) are not steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Write(PathBuf),
    /// A directory that did not exist was made.
    EnsureDir(PathBuf),
    SyncConf(String),
    SetRoute(HostNumber, u16),
    RemoveRoute(HostNumber),
    ReloadSingBox,
    ReloadHub,
    Unit(UnitAction, String),
    DaemonReload,
    /// `groupn-hub check` ran, with this binary.
    CheckHubConfig(String),
    /// `sysctl -p` loaded this file.
    LoadSysctl(PathBuf),
    /// A setup command ran, with its words.
    Run(String),
}

impl Call {
    /// A [`Call::Unit`] on `unit`.
    pub fn unit(action: UnitAction, unit: &str) -> Self {
        Self::Unit(action, unit.to_owned())
    }
}

/// A hub in memory: its files, the handshakes `wg` reports, the TCP ports that answer and the
/// units that are active.
#[derive(Debug, Default)]
pub struct FakeHost {
    files: Mutex<BTreeMap<PathBuf, (Vec<u8>, FileMode)>>,
    dirs: Mutex<BTreeMap<PathBuf, DirMode>>,
    calls: Mutex<Vec<Call>>,
    handshakes: Mutex<String>,
    reachable: HashSet<SocketAddrV4>,
    listeners: Vec<(SocketAddrV4, String)>,
    active: Mutex<HashSet<String>>,
    scripted_states: Mutex<HashMap<String, Vec<UnitState>>>,
    state_reads: Mutex<HashMap<String, usize>>,
    fail_syncconf: bool,
    failing_units: HashSet<(UnitAction, String)>,
    inert_units: HashSet<String>,
    hub_check_stderr: Option<String>,
    wg_missing: bool,
    unreadable: HashSet<PathBuf>,
    /// Setup commands whose words start with one of these fail.
    failing_runs: Vec<String>,
    /// What a setup command whose words start with the key prints.
    run_output: Vec<(String, String)>,
}

impl FakeHost {
    /// Makes every setup command that starts with `prefix` fail.
    pub fn failing_run(mut self, prefix: &str) -> Self {
        self.failing_runs.push(prefix.to_owned());
        self
    }

    /// Makes a setup command that starts with `prefix` print `output`.
    pub fn with_run_output(mut self, prefix: &str, output: &str) -> Self {
        self.run_output.push((prefix.to_owned(), output.to_owned()));
        self
    }

    /// The setup commands run so far, in order, without taking the other calls.
    pub fn runs(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|call| match call {
                Call::Run(words) => Some(words.clone()),
                _ => None,
            })
            .collect()
    }

    /// A TCP port that answers while `unit` is active.
    pub fn with_listener(mut self, address: SocketAddrV4, unit: &str) -> Self {
        self.listeners.push((address, unit.to_owned()));
        self
    }

    /// The states `unit` reports, one per read in order, the last one for every read after:
    /// what a unit does after it starts, whatever the fake otherwise knows of it.
    pub fn with_unit_states(self, unit: &str, states: &[UnitState]) -> Self {
        self.scripted_states
            .lock()
            .unwrap()
            .insert(unit.to_owned(), states.to_vec());
        self
    }

    /// How many times the state of `unit` was read.
    pub fn state_reads(&self, unit: &str) -> usize {
        self.state_reads
            .lock()
            .unwrap()
            .get(unit)
            .copied()
            .unwrap_or(0)
    }

    /// A unit that is running from the start.
    pub fn with_active_unit(self, unit: &str) -> Self {
        self.active.lock().unwrap().insert(unit.to_owned());
        self
    }

    /// Makes `action` on `unit` fail, so nothing changes.
    pub fn failing_unit(mut self, action: UnitAction, unit: &str) -> Self {
        self.failing_units.insert((action, unit.to_owned()));
        self
    }

    /// A unit whose start succeeds but which never becomes active.
    pub fn inert_unit(mut self, unit: &str) -> Self {
        self.inert_units.insert(unit.to_owned());
        self
    }

    /// Makes `groupn-hub check` reject the config with `stderr`.
    pub fn failing_hub_check(mut self, stderr: &str) -> Self {
        self.hub_check_stderr = Some(stderr.to_owned());
        self
    }

    /// A hub where `wg` does not run.
    pub fn without_wg(mut self) -> Self {
        self.wg_missing = true;
        self
    }

    /// A path that cannot be read or looked for: the access is denied.
    pub fn with_unreadable(mut self, path: &str) -> Self {
        self.unreadable.insert(PathBuf::from(path));
        self
    }

    /// A directory that exists from the start.
    pub fn with_dir(self, path: &str) -> Self {
        self.dirs
            .lock()
            .unwrap()
            .insert(PathBuf::from(path), DirMode::Public);
        self
    }

    pub fn without_dir(self, path: &str) -> Self {
        self.dirs.lock().unwrap().remove(Path::new(path));
        self
    }

    pub fn is_active(&self, unit: &str) -> bool {
        self.active.lock().unwrap().contains(unit)
    }

    pub fn dir_mode(&self, path: &str) -> Option<DirMode> {
        self.dirs.lock().unwrap().get(Path::new(path)).copied()
    }

    pub fn with_file(self, path: &str, contents: &str) -> Self {
        self.files.lock().unwrap().insert(
            PathBuf::from(path),
            (contents.as_bytes().to_vec(), FileMode::Secret),
        );
        self
    }

    pub fn without_file(self, path: &str) -> Self {
        self.files.lock().unwrap().remove(Path::new(path));
        self
    }

    pub fn with_handshakes(self, text: &str) -> Self {
        *self.handshakes.lock().unwrap() = text.to_owned();
        self
    }

    pub fn with_reachable(mut self, address: SocketAddrV4) -> Self {
        self.reachable.insert(address);
        self
    }

    pub fn failing_syncconf(mut self) -> Self {
        self.fail_syncconf = true;
        self
    }

    pub fn file(&self, path: &str) -> Option<String> {
        self.files
            .lock()
            .unwrap()
            .get(Path::new(path))
            .map(|(contents, _)| String::from_utf8(contents.clone()).unwrap())
    }

    pub fn mode(&self, path: &str) -> Option<FileMode> {
        self.files
            .lock()
            .unwrap()
            .get(Path::new(path))
            .map(|(_, mode)| *mode)
    }

    pub fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    fn check_access(&self, action: &'static str, path: &Path) -> Result<(), HostError> {
        if self.unreadable.contains(path) {
            return Err(HostError::File {
                action,
                path: path.display().to_string(),
                source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            });
        }
        Ok(())
    }
}

impl Host for FakeHost {
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError> {
        self.check_access("read", path)?;
        Ok(self
            .files
            .lock()
            .unwrap()
            .get(path)
            .map(|(contents, _)| contents.clone()))
    }

    fn write_file(&self, path: &Path, contents: &[u8], mode: FileMode) -> Result<(), HostError> {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_owned(), (contents.to_vec(), mode));
        self.record(Call::Write(path.to_owned()));
        Ok(())
    }

    fn wg_latest_handshakes(&self, _link: &Link) -> Result<String, HostError> {
        Ok(self.handshakes.lock().unwrap().clone())
    }

    fn wg_syncconf(&self, _link: &Link, config: &str) -> Result<(), HostError> {
        if self.fail_syncconf {
            return Err(HostError::Command {
                command: "wg syncconf",
                status: "exit status: 1".to_owned(),
                stderr: "Unable to modify interface: Operation not permitted".to_owned(),
            });
        }
        self.record(Call::SyncConf(config.to_owned()));
        Ok(())
    }

    fn set_phone_route(&self, _link: &Link, host: HostNumber, mtu: u16) -> Result<(), HostError> {
        self.record(Call::SetRoute(host, mtu));
        Ok(())
    }

    fn remove_phone_route(&self, _link: &Link, host: HostNumber) -> Result<(), HostError> {
        self.record(Call::RemoveRoute(host));
        Ok(())
    }

    fn reload_sing_box(&self) -> Result<(), HostError> {
        self.record(Call::ReloadSingBox);
        Ok(())
    }

    fn reload_hub(&self) -> Result<(), HostError> {
        self.record(Call::ReloadHub);
        Ok(())
    }

    fn file_exists(&self, path: &Path) -> Result<bool, HostError> {
        self.check_access("look for", path)?;
        Ok(self.files.lock().unwrap().contains_key(path)
            || self.dirs.lock().unwrap().contains_key(path))
    }

    fn unit_action(&self, action: UnitAction, unit: &str) -> Result<(), HostError> {
        if self.failing_units.contains(&(action, unit.to_owned())) {
            return Err(HostError::Command {
                command: "systemctl",
                status: "exit status: 1".to_owned(),
                stderr: format!("Failed to {} {unit}", action.verb()),
            });
        }
        self.record(Call::unit(action, unit));
        let mut active = self.active.lock().unwrap();
        match action {
            UnitAction::Start if !self.inert_units.contains(unit) => {
                active.insert(unit.to_owned());
            }
            UnitAction::Stop => {
                active.remove(unit);
            }
            UnitAction::Start | UnitAction::Enable | UnitAction::Disable => {}
        }
        Ok(())
    }

    fn daemon_reload(&self) -> Result<(), HostError> {
        self.record(Call::DaemonReload);
        Ok(())
    }

    fn unit_state(&self, unit: &str) -> Result<UnitState, HostError> {
        *self
            .state_reads
            .lock()
            .unwrap()
            .entry(unit.to_owned())
            .or_default() += 1;
        let mut scripted = self.scripted_states.lock().unwrap();
        if let Some(states) = scripted.get_mut(unit) {
            let state = states[0];
            if states.len() > 1 {
                states.remove(0);
            }
            return Ok(state);
        }
        Ok(if self.is_active(unit) {
            UnitState::Active
        } else {
            UnitState::Inactive
        })
    }

    fn ensure_dir(&self, path: &Path, mode: DirMode) -> Result<(), HostError> {
        let mut dirs = self.dirs.lock().unwrap();
        if !dirs.contains_key(path) {
            dirs.insert(path.to_owned(), mode);
            self.record(Call::EnsureDir(path.to_owned()));
        }
        Ok(())
    }

    fn wg_available(&self) -> Result<(), HostError> {
        if self.wg_missing {
            return Err(HostError::Spawn {
                command: "wg --version",
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            });
        }
        Ok(())
    }

    fn check_hub_config(&self, binary: &str) -> Result<(), HostError> {
        self.record(Call::CheckHubConfig(binary.to_owned()));
        match &self.hub_check_stderr {
            Some(stderr) => Err(HostError::Command {
                command: "groupn-hub check",
                status: "exit status: 1".to_owned(),
                stderr: stderr.clone(),
            }),
            None => Ok(()),
        }
    }

    fn tcp_reachable(&self, address: SocketAddrV4, _timeout: Duration) -> bool {
        self.reachable.contains(&address)
            || self
                .listeners
                .iter()
                .any(|(listening, unit)| *listening == address && self.is_active(unit))
    }

    fn load_sysctl(&self, path: &Path) -> Result<(), HostError> {
        self.record(Call::LoadSysctl(path.to_owned()));
        Ok(())
    }

    fn run(&self, command: &[&str]) -> Result<String, HostError> {
        let words = command.join(" ");
        if self
            .failing_runs
            .iter()
            .any(|prefix| words.starts_with(prefix))
        {
            return Err(HostError::Run {
                command: words,
                detail: "exit status: 1: the fake was told to fail".to_owned(),
            });
        }
        self.record(Call::Run(words.clone()));
        Ok(self
            .run_output
            .iter()
            .find(|(prefix, _)| words.starts_with(prefix))
            .map(|(_, output)| output.clone())
            .unwrap_or_default())
    }
}

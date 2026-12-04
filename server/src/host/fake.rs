use std::{
    collections::{BTreeMap, HashSet},
    net::SocketAddrV4,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use overlay_core::FileMode;
use shared::HostNumber;

use super::{Host, HostError};

/// One step the companion took on the fake hub, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    Write(PathBuf),
    SyncConf(String),
    SetRoute(HostNumber, u16),
    RemoveRoute(HostNumber),
    ReloadSingBox,
}

/// A hub in memory: its files, the handshakes `wg` reports and the TCP ports that answer.
#[derive(Debug, Default)]
pub(crate) struct FakeHost {
    files: Mutex<BTreeMap<PathBuf, (Vec<u8>, FileMode)>>,
    calls: Mutex<Vec<Call>>,
    handshakes: Mutex<String>,
    reachable: HashSet<SocketAddrV4>,
    fail_syncconf: bool,
}

impl FakeHost {
    pub(crate) fn with_file(self, path: &str, contents: &str) -> Self {
        self.files.lock().unwrap().insert(
            PathBuf::from(path),
            (contents.as_bytes().to_vec(), FileMode::Secret),
        );
        self
    }

    pub(crate) fn with_handshakes(self, text: &str) -> Self {
        *self.handshakes.lock().unwrap() = text.to_owned();
        self
    }

    pub(crate) fn with_reachable(mut self, address: SocketAddrV4) -> Self {
        self.reachable.insert(address);
        self
    }

    pub(crate) fn failing_syncconf(mut self) -> Self {
        self.fail_syncconf = true;
        self
    }

    pub(crate) fn file(&self, path: &str) -> Option<String> {
        self.files
            .lock()
            .unwrap()
            .get(Path::new(path))
            .map(|(contents, _)| String::from_utf8(contents.clone()).unwrap())
    }

    pub(crate) fn mode(&self, path: &str) -> Option<FileMode> {
        self.files
            .lock()
            .unwrap()
            .get(Path::new(path))
            .map(|(_, mode)| *mode)
    }

    pub(crate) fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }
}

impl Host for FakeHost {
    fn read_file(&self, path: &Path) -> Result<Option<Vec<u8>>, HostError> {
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

    fn wg_latest_handshakes(&self) -> Result<String, HostError> {
        Ok(self.handshakes.lock().unwrap().clone())
    }

    fn wg_syncconf(&self, config: &str) -> Result<(), HostError> {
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

    fn set_phone_route(&self, host: HostNumber, mtu: u16) -> Result<(), HostError> {
        self.record(Call::SetRoute(host, mtu));
        Ok(())
    }

    fn remove_phone_route(&self, host: HostNumber) -> Result<(), HostError> {
        self.record(Call::RemoveRoute(host));
        Ok(())
    }

    fn reload_sing_box(&self) -> Result<(), HostError> {
        self.record(Call::ReloadSingBox);
        Ok(())
    }

    fn tcp_reachable(&self, address: SocketAddrV4, _timeout: Duration) -> bool {
        self.reachable.contains(&address)
    }
}

//! `groupn-agent purge`: deletes what an uninstall keeps on purpose, the saved profile with the
//! device's keys and the logs (M7.1). Installers run it before removing the program, since it is
//! gone afterwards.

use std::{
    io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use ipc::Endpoint;

#[cfg(windows)]
const STOP_HINT: &str = "stop it with: sc.exe stop GrouPNAgent";
#[cfg(target_os = "linux")]
const STOP_HINT: &str = "stop it with: systemctl stop groupn-agent";
#[cfg(target_os = "macos")]
const STOP_HINT: &str = "stop it with: launchctl bootout system/groupn.agent";

/// What happened to one folder.
#[derive(Debug, PartialEq, Eq)]
enum Removed {
    Deleted,
    Missing,
}

/// Deletes the kept folders unless the agent still answers on its endpoint.
pub fn purge() -> ExitCode {
    if agent_answers() {
        eprintln!("the agent is running; {STOP_HINT}, then run purge again");
        return ExitCode::FAILURE;
    }
    let folders = match crate::system::kept_folders() {
        Ok(folders) => folders,
        Err(error) => {
            eprintln!("{error:#}");
            return ExitCode::FAILURE;
        }
    };
    if remove_all(&folders) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Removes each folder and reports it; true when none failed.
fn remove_all(folders: &[PathBuf]) -> bool {
    let mut all_removed = true;
    for folder in folders {
        match remove(folder) {
            Ok(Removed::Deleted) => println!("deleted {}", folder.display()),
            Ok(Removed::Missing) => println!("nothing at {}", folder.display()),
            Err(error) => {
                all_removed = false;
                eprintln!("cannot delete {}: {error}", folder.display());
            }
        }
    }
    all_removed
}

/// A symlink in the folder's place is removed itself, never followed (`remove_dir_all`).
fn remove(folder: &Path) -> io::Result<Removed> {
    match std::fs::remove_dir_all(folder) {
        Ok(()) => Ok(Removed::Deleted),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Removed::Missing),
        Err(error) => Err(error),
    }
}

/// A stale socket file refuses the connection, so only a live agent counts.
#[cfg(unix)]
fn agent_answers() -> bool {
    std::os::unix::net::UnixStream::connect(Endpoint::agent().socket()).is_ok()
}

/// Any answer but "no such pipe" counts as running: a busy or refused pipe exists.
#[cfg(windows)]
fn agent_answers() -> bool {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(Endpoint::agent().pipe());
    !matches!(opened, Err(error) if error.kind() == io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remove_present_then_missing() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state");
        std::fs::create_dir_all(state.join("inner")).unwrap();
        std::fs::write(state.join("inner").join("agent.json"), b"{}").unwrap();

        assert_eq!(remove(&state).unwrap(), Removed::Deleted);
        assert!(!state.exists());
        assert_eq!(remove(&state).unwrap(), Removed::Missing);
    }

    #[test]
    fn test_remove_all_reports_each_folder() {
        let temp = tempfile::tempdir().unwrap();
        let present = temp.path().join("logs");
        std::fs::create_dir(&present).unwrap();

        assert!(remove_all(&[present.clone(), temp.path().join("absent")]));
        assert!(!present.exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_remove_symlink_keeps_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep"), b"x").unwrap();
        let link = temp.path().join("state");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert_eq!(remove(&link).unwrap(), Removed::Deleted);
        assert!(target.join("keep").exists());
    }
}

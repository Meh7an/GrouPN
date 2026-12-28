//! How this device was installed, and handing a verified release to its installer. The
//! installer restarts the agent part way through, so it never runs as the agent's own child on
//! Linux (systemd would stop it with the agent's unit), and on every OS its result is read by
//! whichever agent runs afterwards ([`super::state::Pending`]).

use std::{
    io,
    path::{Path, PathBuf},
};

use update_core::release::{Arch, Device, Package};

/// What an installer start gave back.
#[derive(Debug)]
pub enum Launched {
    /// Running on its own; its end is not seen from here.
    #[cfg(target_os = "linux")]
    Detached,
    /// Running as this agent's child, whose exit code shows a failure before the restart.
    #[cfg(any(target_os = "macos", windows))]
    Child(std::process::Child),
}

/// This device, or `None` when GrouPN was not installed by one of the release's packages (a
/// build run by hand, an unknown package manager, a processor with no build).
pub fn detect() -> Option<Device> {
    let arch = Arch::current()?;
    let (package, desktop) = installed()?;
    Some(Device {
        package,
        arch,
        desktop,
    })
}

#[cfg(target_os = "linux")]
fn installed() -> Option<(Package, bool)> {
    use std::process::Command;

    const AGENT: &str = "/usr/bin/groupn-agent";
    let quiet = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    if std::env::current_exe().ok()? != Path::new(AGENT) {
        return None;
    }
    if quiet("dpkg-query", &["-S", AGENT]) {
        let desktop = Command::new("dpkg-query")
            .args(["-W", "-f=${db:Status-Status}", "groupn-desktop"])
            .output()
            .is_ok_and(|output| deb_present(&output.stdout));
        return Some((Package::Deb, desktop));
    }
    if quiet("rpm", &["-qf", AGENT]) {
        return Some((Package::Rpm, quiet("rpm", &["-q", "groupn-desktop"])));
    }
    None
}

/// Whether dpkg's status word for a package means its files are there. A rolled-back upgrade
/// leaves `unpacked` or `half-configured`, and the next upgrade must take that package along.
#[cfg(any(target_os = "linux", test))]
fn deb_present(status: &[u8]) -> bool {
    !matches!(status, b"" | b"not-installed" | b"config-files")
}

#[cfg(target_os = "macos")]
fn installed() -> Option<(Package, bool)> {
    const AGENT: &str = "/Library/Application Support/GrouPN/groupn-agent";
    (std::env::current_exe().ok()? == Path::new(AGENT)).then_some((Package::Pkg, false))
}

#[cfg(windows)]
fn installed() -> Option<(Package, bool)> {
    let program_files = std::env::var_os("ProgramFiles")?;
    let folder = PathBuf::from(program_files).join("GrouPN");
    let exe = std::env::current_exe().ok()?;
    (exe.parent()? == folder).then_some((Package::Msi, false))
}

/// A phone updates through its app store, never through the agent.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn installed() -> Option<(Package, bool)> {
    None
}

/// Starts the installer on `files` (the agent's package first), logging beside them in `dir`
/// where the installer does not log on its own.
///
/// # Errors
/// Returns the OS error from starting it.
pub fn launch(device: Device, files: &[PathBuf], dir: &Path) -> io::Result<Launched> {
    let _ = (files, dir);
    match device.package {
        #[cfg(target_os = "linux")]
        Package::Deb | Package::Rpm => linux(device.package, files),
        #[cfg(target_os = "macos")]
        Package::Pkg => macos(files, dir),
        #[cfg(windows)]
        Package::Msi => windows(files, dir),
        other => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("a {} package is not installed on this OS", other.as_str()),
        )),
    }
}

/// In a transient unit of its own: the postinstall restarts `groupn-agent.service`, which stops
/// everything in that unit's cgroup. Its output goes to the journal (`journalctl -u
/// groupn-update`). rpm 6 refuses the unsigned packages; dnf installs local files with a
/// warning instead, and with every repository off it reads no metadata, so it needs no network.
#[cfg(target_os = "linux")]
fn linux(package: Package, files: &[PathBuf]) -> io::Result<Launched> {
    use std::process::Command;

    let mut command = Command::new("systemd-run");
    command.args([
        "--unit=groupn-update",
        "--collect",
        "--quiet",
        "--description=GrouPN automatic update",
        "--setenv=DEBIAN_FRONTEND=noninteractive",
        "--",
    ]);
    match package {
        Package::Deb => command.args(["dpkg", "-i"]),
        _ => command.args(["dnf", dnf_verb(files), "-y", "--disablerepo=*"]),
    };
    let output = command.args(files).output()?;
    if output.status.success() {
        return Ok(Launched::Detached);
    }
    Err(io::Error::other(format!(
        "systemd-run failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// How dnf takes `files`. A rolled-back upgrade leaves its version in the rpm database, though the
/// agent that runs is the old one, and `dnf install` then finds nothing to do: another try of
/// that version is a reinstall.
#[cfg(target_os = "linux")]
fn dnf_verb(files: &[PathBuf]) -> &'static str {
    use std::process::Command;

    const NAME: &str = "%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}";
    let listed = files.iter().all(|file| {
        let named = Command::new("rpm")
            .args(["-qp", "--nosignature", "--qf", NAME])
            .arg(file)
            .output();
        named.is_ok_and(|named| {
            named.status.success()
                && Command::new("rpm")
                    .arg("-q")
                    .arg(String::from_utf8_lossy(&named.stdout).trim())
                    .output()
                    .is_ok_and(|installed| installed.status.success())
        })
    });
    if listed { "reinstall" } else { "install" }
}

/// The daemon's plist sets `AbandonProcessGroup`, so launchd leaves the installer running when
/// the postinstall boots the agent out.
#[cfg(target_os = "macos")]
fn macos(files: &[PathBuf], dir: &Path) -> io::Result<Launched> {
    use std::{fs::File, os::unix::process::CommandExt, process::Command};

    let [pkg] = files else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a pkg update is one file",
        ));
    };
    let log = File::create(dir.join("install.log"))?;
    let child = Command::new("/usr/sbin/installer")
        .arg("-pkg")
        .arg(pkg)
        .args(["-target", "/"])
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()?;
    Ok(Launched::Child(child))
}

/// Quiet and without a reboot; the MSI's own actions restart the agent and wait for it.
#[cfg(windows)]
fn windows(files: &[PathBuf], dir: &Path) -> io::Result<Launched> {
    use std::{os::windows::process::CommandExt, process::Command};

    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};

    let [msi] = files else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an MSI update is one file",
        ));
    };
    let system =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let child = Command::new(system.join("System32").join("msiexec.exe"))
        .arg("/i")
        .arg(msi)
        .args(["/qn", "/norestart", "/l*v"])
        .arg(dir.join("install.log"))
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()?;
    Ok(Launched::Child(child))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_desktop_package_left_by_a_rollback_still_counts() {
        for status in ["installed", "unpacked", "half-configured", "half-installed"] {
            assert!(deb_present(status.as_bytes()), "{status}");
        }
        for status in ["", "not-installed", "config-files"] {
            assert!(!deb_present(status.as_bytes()), "{status:?}");
        }
    }
}

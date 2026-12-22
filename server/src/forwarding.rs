//! IPv4 forwarding, which device-to-device traffic through the hub needs. It is turned on by a
//! `sysctl.d` file that the companion writes and loads, so it holds at boot and no profile can
//! block it: on Ubuntu 26.04, AppArmor's `wg-quick//sysctl` denies the `sysctl -w` in
//! `wg0.conf`'s PostUp, and a 0.2.6 hub then forwards nothing (v0.3 M0.2).

use std::path::Path;

use overlay_core::FileMode;

use crate::{
    error::Error,
    host::{Host, HostError},
};

/// The file that turns forwarding on at boot.
pub const SYSCTL_FILE: &str = "/etc/sysctl.d/90-groupn-forwarding.conf";

/// What the file holds.
pub const SYSCTL_CONTENTS: &str =
    "# Written by groupn-server: the hub forwards between its devices.\nnet.ipv4.ip_forward = 1\n";

/// Where the kernel shows the effective setting.
const PROC_FILE: &str = "/proc/sys/net/ipv4/ip_forward";

/// Writes [`SYSCTL_FILE`] where it differs and loads it, every time, so a setting changed since
/// boot is put back. Returns whether the file was written.
///
/// # Errors
/// [`Error::Host`] when the file cannot be written or `sysctl` fails.
pub fn ensure(host: &impl Host) -> Result<bool, Error> {
    let path = Path::new(SYSCTL_FILE);
    let written = host.read_file(path)?.as_deref() != Some(SYSCTL_CONTENTS.as_bytes());
    if written {
        host.write_file(path, SYSCTL_CONTENTS.as_bytes(), FileMode::Public)?;
    }
    host.load_sysctl(path)?;
    Ok(written)
}

/// Whether the kernel forwards IPv4 now.
///
/// # Errors
/// [`HostError::File`] when `/proc` cannot be read.
pub fn enabled(host: &impl Host) -> Result<bool, HostError> {
    Ok(host
        .read_file(Path::new(PROC_FILE))?
        .is_some_and(|value| value.trim_ascii() == b"1"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::{Call, FakeHost};

    #[test]
    fn test_ensure_writes_once_and_loads_every_time() {
        let host = FakeHost::default();
        assert!(ensure(&host).unwrap());
        assert_eq!(host.file(SYSCTL_FILE).as_deref(), Some(SYSCTL_CONTENTS));
        assert!(!ensure(&host).unwrap());
        assert_eq!(
            host.take_calls(),
            [
                Call::Write(SYSCTL_FILE.into()),
                Call::LoadSysctl(SYSCTL_FILE.into()),
                Call::LoadSysctl(SYSCTL_FILE.into()),
            ]
        );
    }

    #[test]
    fn test_enabled_reads_the_kernels_value() {
        assert!(!enabled(&FakeHost::default()).unwrap());
        let on = FakeHost::default().with_file(PROC_FILE, "1\n");
        assert!(enabled(&on).unwrap());
        let off = FakeHost::default().with_file(PROC_FILE, "0\n");
        assert!(!enabled(&off).unwrap());
    }
}

//! Where the hub server's binary is installed: `/usr/bin/groupn-hub` from the package, or
//! `/usr/local/bin/groupn-hub` where it was put by hand. The unit the companion renders, the
//! config check and the switch's preflight all use the one path found here.

use std::path::Path;

use crate::{
    host::{Host, HostError},
    render::HUB_UNIT_PATH,
};

/// Where the `groupn-server` package installs the hub binary.
pub const PACKAGED: &str = "/usr/bin/groupn-hub";

/// Where a release's binary was copied by hand, and where earlier hubs run it from.
pub const MANUAL: &str = "/usr/local/bin/groupn-hub";

const CANDIDATES: [&str; 2] = [PACKAGED, MANUAL];

/// The binary to run: the one the installed unit names, if that file exists, so a hub with
/// both never changes its unit; else [`PACKAGED`], else [`MANUAL`], whichever exists.
///
/// # Errors
/// [`HostError::File`] when a file cannot be read or looked for.
pub fn resolve(host: &impl Host) -> Result<Option<&'static str>, HostError> {
    if let Some(named) = named_by_unit(host)?
        && host.file_exists(Path::new(named))?
    {
        return Ok(Some(named));
    }
    for candidate in CANDIDATES {
        if host.file_exists(Path::new(candidate))? {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// The path to write into a unit when the files are only compared or rendered: [`resolve`]'s,
/// else the one the installed unit names although its file is gone, else [`MANUAL`]. A hub
/// without its binary fails the switch's preflight before any of this is written.
///
/// # Errors
/// As [`resolve`].
pub fn for_rendering(host: &impl Host) -> Result<&'static str, HostError> {
    if let Some(found) = resolve(host)? {
        return Ok(found);
    }
    Ok(named_by_unit(host)?.unwrap_or(MANUAL))
}

/// The binary the installed unit's `ExecStart` runs, when it is one of the two known paths.
fn named_by_unit(host: &impl Host) -> Result<Option<&'static str>, HostError> {
    let Some(contents) = host.read_file(Path::new(HUB_UNIT_PATH))? else {
        return Ok(None);
    };
    let unit = String::from_utf8_lossy(&contents);
    let named = unit
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
        .and_then(|command| command.split_whitespace().next());
    Ok(CANDIDATES
        .into_iter()
        .find(|candidate| Some(*candidate) == named))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::fake::FakeHost;

    fn unit_running(binary: &str) -> String {
        format!("[Service]\nExecStart={binary} run --config /etc/groupn/hub.json\n")
    }

    #[test]
    fn test_resolve_without_either_binary_finds_nothing() {
        let host = FakeHost::default();
        assert_eq!(resolve(&host).unwrap(), None);
        assert_eq!(for_rendering(&host).unwrap(), MANUAL);
    }

    #[test]
    fn test_resolve_prefers_the_packaged_binary_over_the_manual_one() {
        let host = FakeHost::default()
            .with_file(MANUAL, "")
            .with_file(PACKAGED, "");
        assert_eq!(resolve(&host).unwrap(), Some(PACKAGED));
    }

    #[test]
    fn test_resolve_takes_the_one_binary_that_exists() {
        for binary in CANDIDATES {
            let host = FakeHost::default().with_file(binary, "");
            assert_eq!(resolve(&host).unwrap(), Some(binary));
            assert_eq!(for_rendering(&host).unwrap(), binary);
        }
    }

    #[test]
    fn test_resolve_keeps_the_path_the_installed_unit_names_while_both_exist() {
        let host = FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(MANUAL, "")
            .with_file(HUB_UNIT_PATH, &unit_running(MANUAL));
        assert_eq!(resolve(&host).unwrap(), Some(MANUAL));
        let host = host.with_file(HUB_UNIT_PATH, &unit_running(PACKAGED));
        assert_eq!(resolve(&host).unwrap(), Some(PACKAGED));
    }

    #[test]
    fn test_resolve_ignores_a_unit_whose_binary_is_gone() {
        let host = FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(HUB_UNIT_PATH, &unit_running(MANUAL));
        assert_eq!(resolve(&host).unwrap(), Some(PACKAGED));

        let neither = FakeHost::default().with_file(HUB_UNIT_PATH, &unit_running(PACKAGED));
        assert_eq!(resolve(&neither).unwrap(), None);
        assert_eq!(for_rendering(&neither).unwrap(), PACKAGED);
    }

    #[test]
    fn test_resolve_ignores_a_unit_that_names_another_path() {
        let host = FakeHost::default()
            .with_file("/opt/groupn-hub", "")
            .with_file(MANUAL, "")
            .with_file(HUB_UNIT_PATH, &unit_running("/opt/groupn-hub"));
        assert_eq!(resolve(&host).unwrap(), Some(MANUAL));
        assert_eq!(for_rendering(&host).unwrap(), MANUAL);

        let no_command = FakeHost::default()
            .with_file(PACKAGED, "")
            .with_file(HUB_UNIT_PATH, "[Service]\nRestart=always\n");
        assert_eq!(resolve(&no_command).unwrap(), Some(PACKAGED));
    }
}

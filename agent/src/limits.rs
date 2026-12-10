//! The open-files limit. launchd starts a daemon with a soft limit of 256 descriptors and systemd
//! with 1024, while every flow through the router holds one: a busy Mac ran out within a minute.

use std::io;

use libc::{RLIMIT_NOFILE, rlim_t, rlimit};
use tracing::{info, warn};

/// The soft limit the agent asks for; the hard limit caps it.
const WANTED: rlim_t = 65_536;
/// `OPEN_MAX`, the most macOS grants a process whose hard limit is unlimited when it refuses
/// [`WANTED`].
const FALLBACK: rlim_t = 10_240;

/// Raises the soft open-files limit toward [`WANTED`], never above the hard limit and never
/// lower than it was, and logs the outcome.
pub fn raise_open_files() {
    match raise(&[WANTED, FALLBACK]) {
        Ok((from, to)) if to > from => info!(from, to, "raised the open-files limit"),
        Ok((from, _)) => info!(limit = from, "the open-files limit is high enough"),
        Err(error) => warn!(%error, "raising the open-files limit failed"),
    }
}

/// Tries each of `targets` in turn, capped by the hard limit; returns the soft limit before and
/// after.
fn raise(targets: &[rlim_t]) -> io::Result<(rlim_t, rlim_t)> {
    let limit = current()?;
    let from = limit.rlim_cur;
    let mut refused = None;
    for &target in targets {
        let target = target.min(limit.rlim_max);
        if target <= from {
            return Ok((from, from));
        }
        let raised = rlimit {
            rlim_cur: target,
            rlim_max: limit.rlim_max,
        };
        // SAFETY: setrlimit only reads `raised`, which lives across the call.
        if unsafe { libc::setrlimit(RLIMIT_NOFILE, &raised) } == 0 {
            return Ok((from, target));
        }
        refused = Some(io::Error::last_os_error());
    }
    Err(refused.unwrap_or_else(|| io::ErrorKind::InvalidInput.into()))
}

fn current() -> io::Result<rlimit> {
    let mut limit = rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit only writes into `limit`, which lives across the call.
    if unsafe { libc::getrlimit(RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_soft(soft: rlim_t, hard: rlim_t) {
        let limit = rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: setrlimit only reads `limit`, which lives across the call.
        assert_eq!(unsafe { libc::setrlimit(RLIMIT_NOFILE, &limit) }, 0);
    }

    #[test]
    fn test_raise_lifts_launchds_default_within_the_hard_limit_and_never_lowers_it() {
        let original = current().unwrap();
        let launchd = 256.min(original.rlim_cur);
        set_soft(launchd, original.rlim_max);

        let (from, to) = raise(&[WANTED, FALLBACK]).unwrap();
        let after = current().unwrap();
        let lowered = raise(&[1]);
        set_soft(original.rlim_cur, original.rlim_max);

        assert_eq!(from, launchd);
        assert_eq!(after.rlim_cur, to);
        assert_eq!(after.rlim_max, original.rlim_max, "the hard limit stays");
        assert!(to >= FALLBACK.min(original.rlim_max), "raised only to {to}");
        assert_eq!(lowered.unwrap(), (to, to), "a lower target changes nothing");
    }
}

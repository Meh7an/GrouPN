//! What this device's agent does with application rules (M3.2): whether it enforces them, and
//! whether the router's TUN must take all traffic for them.
//!
//! Application rules are stored and listed on every OS. Enforcing them needs a way to tell which
//! application owns a flow, which each OS gives differently (see the router's `FlowOwners`): until
//! an OS has it, its constant below says [`AppEnforcement::NotYet`], the agent leaves the rules
//! out of what it enforces, and the status says so. Linux enforces them (marks by cgroup) and
//! Windows does its best (the IP Helper tables); a later step of M3.2 sets the constant of macOS
//! to what it can do.

use shared::{AppEnforcement, AppPlatform};

/// How far the Linux agent enforces application rules: exactly, for the applications that start
/// in the agent's cgroup (`groupn run`). The cgroup marks every one of their packets, and
/// `sock_diag` names the cgroup of the flows that still reach the TUN, so no flow of such an
/// application escapes its rule and no capture of all traffic is needed. An application that is
/// already running, or that no launcher started, is in no cgroup and follows the other rules.
pub const LINUX_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::Exact;

/// How far the Windows agent enforces application rules: best-effort. While an *always*
/// application rule exists the router takes all traffic and finds each new flow's process in the
/// IP Helper tables, which misses fire-and-forget UDP, short TCP flows that close before the
/// lookup, and processes the agent cannot open; such a flow follows the other rules.
pub const WINDOWS_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::BestEffort;

/// How far the macOS agent enforces application rules.
pub const MACOS_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::NotYet;

/// What an OS does with application rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppRuleSupport {
    /// How far the agent enforces the rules.
    pub enforcement: AppEnforcement,
    /// Whether the OS gives no way to mark an application's traffic, so that the router must see
    /// all of it to find each flow's owner: Windows and macOS.
    pub needs_capture: bool,
}

impl AppRuleSupport {
    /// What `platform` does with application rules.
    pub const fn for_platform(platform: AppPlatform) -> Self {
        match platform {
            AppPlatform::Linux => Self {
                enforcement: LINUX_APP_ENFORCEMENT,
                needs_capture: false,
            },
            AppPlatform::Windows => Self {
                enforcement: WINDOWS_APP_ENFORCEMENT,
                needs_capture: true,
            },
            AppPlatform::MacOs => Self {
                enforcement: MACOS_APP_ENFORCEMENT,
                needs_capture: true,
            },
        }
    }

    /// What this build's OS does with application rules.
    pub const fn current() -> Self {
        Self::for_platform(AppPlatform::current())
    }

    /// Whether the agent places a process in the group of an application rule list, which
    /// is what an OS that marks the traffic of a group itself (Linux) enforces its rules by.
    pub const fn places_processes(self) -> bool {
        self.enforcement.is_enforced() && !self.needs_capture
    }

    /// Whether the router's TUN takes all traffic while an *always* application rule exists.
    /// Never while the rules are not enforced, since the router then could not tell any flow's
    /// application and would only send everything back out.
    pub const fn captures_all(self) -> bool {
        self.needs_capture && self.enforcement.is_enforced()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_windows_and_macos_need_the_capture_and_linux_does_not() {
        assert!(AppRuleSupport::for_platform(AppPlatform::Windows).needs_capture);
        assert!(AppRuleSupport::for_platform(AppPlatform::MacOs).needs_capture);
        assert!(!AppRuleSupport::for_platform(AppPlatform::Linux).needs_capture);
        assert_eq!(
            AppRuleSupport::current().needs_capture,
            cfg!(any(windows, target_os = "macos"))
        );
    }

    #[test]
    fn test_linux_enforces_exactly_and_places_processes() {
        let linux = AppRuleSupport::for_platform(AppPlatform::Linux);

        assert_eq!(linux.enforcement, AppEnforcement::Exact);
        assert!(linux.places_processes());
        assert!(!linux.captures_all());
    }

    #[test]
    fn test_windows_does_its_best_and_captures_all_while_an_always_rule_exists() {
        let windows = AppRuleSupport::for_platform(AppPlatform::Windows);

        assert_eq!(windows.enforcement, AppEnforcement::BestEffort);
        assert!(windows.captures_all());
        assert!(!windows.places_processes());
    }

    #[test]
    fn test_macos_enforces_nothing_yet_and_captures_nothing() {
        let macos = AppRuleSupport::for_platform(AppPlatform::MacOs);

        assert_eq!(macos.enforcement, AppEnforcement::NotYet);
        assert!(!macos.captures_all());
        assert!(!macos.places_processes());
    }

    #[test]
    fn test_an_os_that_captures_or_does_not_enforce_places_no_process() {
        let places = |enforcement, needs_capture| {
            AppRuleSupport {
                enforcement,
                needs_capture,
            }
            .places_processes()
        };

        assert!(places(AppEnforcement::Exact, false));
        assert!(!places(AppEnforcement::NotYet, false));
        assert!(!places(AppEnforcement::Exact, true));
        assert!(!places(AppEnforcement::BestEffort, true));
    }

    #[test]
    fn test_the_capture_waits_for_enforcement() {
        let capture = |enforcement, needs_capture| {
            AppRuleSupport {
                enforcement,
                needs_capture,
            }
            .captures_all()
        };

        assert!(capture(AppEnforcement::Exact, true));
        assert!(capture(AppEnforcement::BestEffort, true));
        assert!(!capture(AppEnforcement::NotYet, true));
        assert!(!capture(AppEnforcement::Exact, false));
    }
}

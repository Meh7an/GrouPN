//! What this device's agent does with application rules (M3.2): whether it enforces them, and
//! whether the router's TUN must take all traffic for them.
//!
//! Application rules are stored and listed on every OS. Enforcing them needs a way to tell which
//! application owns a flow, which each OS gives differently (see the router's `FlowOwners`): until
//! an OS has it, its constant below says [`AppEnforcement::NotYet`], the agent leaves the rules
//! out of what it enforces, and the status says so. Linux enforces them (marks by cgroup),
//! Windows does its best (the IP Helper tables) and so does macOS (a walk of every process'
//! descriptors, which needs root and, with no Network Extension in v0.2, cannot tell the
//! applications of one shared process apart).

use shared::{AppEnforcement, AppId, AppPlatform};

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

/// How far the macOS agent enforces application rules: best-effort, as Windows does, with no
/// Network Extension. While an *always* application rule exists the router takes all traffic and
/// finds each new flow's process by a walk of every process' descriptors, which misses
/// fire-and-forget UDP and flows that close before the walk; such a flow follows the other rules.
/// A rule for an application whose traffic WebKit's shared networking process makes (Safari)
/// cannot be told from the other WebKit applications' and is not enforced at all.
pub const MACOS_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::BestEffort;

/// What an OS does with application rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppRuleSupport {
    /// The OS, which decides what a rule can name and which rules cannot be enforced.
    pub platform: AppPlatform,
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
                platform,
                enforcement: LINUX_APP_ENFORCEMENT,
                needs_capture: false,
            },
            AppPlatform::Windows => Self {
                platform,
                enforcement: WINDOWS_APP_ENFORCEMENT,
                needs_capture: true,
            },
            AppPlatform::MacOs => Self {
                platform,
                enforcement: MACOS_APP_ENFORCEMENT,
                needs_capture: true,
            },
        }
    }

    /// Whether this agent can enforce no rule for `app`, whatever its enforcement.
    pub fn cannot_enforce(self, app: &AppId) -> bool {
        app.not_enforceable(self.platform)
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
    fn test_macos_does_its_best_and_captures_all_while_an_always_rule_exists() {
        let macos = AppRuleSupport::for_platform(AppPlatform::MacOs);

        assert_eq!(macos.enforcement, AppEnforcement::BestEffort);
        assert!(macos.captures_all());
        assert!(!macos.places_processes());
    }

    #[test]
    fn test_only_macos_cannot_enforce_a_rule_for_a_webkit_application() {
        let safari: AppId = "com.apple.Safari".parse().unwrap();
        let firefox: AppId = "org.mozilla.firefox".parse().unwrap();

        let can_not = |platform| AppRuleSupport::for_platform(platform).cannot_enforce(&safari);

        assert!(can_not(AppPlatform::MacOs));
        assert!(!can_not(AppPlatform::Linux));
        assert!(!can_not(AppPlatform::Windows));
        assert!(!AppRuleSupport::for_platform(AppPlatform::MacOs).cannot_enforce(&firefox));
    }

    #[test]
    fn test_an_os_that_captures_or_does_not_enforce_places_no_process() {
        let places = |enforcement, needs_capture| {
            AppRuleSupport {
                platform: AppPlatform::Linux,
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
                platform: AppPlatform::Linux,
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

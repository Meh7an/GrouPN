//! What this device's agent does with application rules (M3.2): whether it enforces them, and
//! whether the router's TUN must take all traffic for them.
//!
//! Application rules are stored and listed on every OS. Enforcing them needs a way to tell which
//! application owns a flow, which each OS gives differently (see the router's `FlowOwners`): until
//! an OS has it, its constant below says [`AppEnforcement::NotYet`], the agent leaves the rules
//! out of what it enforces, and the status says so. A later step of M3.2 sets each constant to
//! what that OS can do.

use shared::{AppEnforcement, AppPlatform};

/// How far the Linux agent enforces application rules. Linux marks an application's traffic by
/// cgroup in a later step, with no capture of all traffic.
pub const LINUX_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::NotYet;

/// How far the Windows agent enforces application rules.
pub const WINDOWS_APP_ENFORCEMENT: AppEnforcement = AppEnforcement::NotYet;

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

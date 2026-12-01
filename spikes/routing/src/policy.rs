//! Where a flow goes, from the app's state, the tunnel's health and the rule it matched.

use std::{fmt, net::Ipv4Addr, str::FromStr};

use shared::RuleListKind;

/// The app's state: off, or connected with one of the method's profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Lan,
    Internet,
    Full,
}

impl Mode {
    /// Whether the TUN takes all internet traffic, not only the *always* entries.
    pub fn captures_all(self) -> bool {
        matches!(self, Self::Internet | Self::Full)
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input {
            "off" => Ok(Self::Off),
            "lan" => Ok(Self::Lan),
            "internet" => Ok(Self::Internet),
            "full" => Ok(Self::Full),
            _ => Err(format!(
                "unknown mode {input:?}: off, lan, internet or full"
            )),
        }
    }
}

/// What unmatched internet traffic does in `internet` and `full` while REALITY is down (the
/// open question from M4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenDown {
    /// Refused until the tunnel is back: nothing leaks to the direct path.
    Wait,
    /// Sent direct, as *always* entries are.
    Direct,
}

impl FromStr for WhenDown {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input {
            "wait" => Ok(Self::Wait),
            "direct" => Ok(Self::Direct),
            _ => Err(format!("unknown when-down {input:?}: wait or direct")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Vpn,
    Direct,
    /// Reset at once, so the app retries soon instead of waiting on a dead path.
    Refuse,
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Vpn => "vpn",
            Self::Direct => "direct",
            Self::Refuse => "refuse",
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub mode: Mode,
    pub when_down: WhenDown,
}

impl Policy {
    /// `verdict` is the domain's list if the flow's domain matched one, else the address's.
    pub fn route(&self, verdict: Option<RuleListKind>, target: Ipv4Addr, tunnel_up: bool) -> Route {
        match verdict {
            Some(RuleListKind::Never) => Route::Direct,
            Some(RuleListKind::Always) if tunnel_up => Route::Vpn,
            // Decision 9: *always* entries fail open until the tunnel recovers.
            Some(RuleListKind::Always) => Route::Direct,
            None if !self.mode.captures_all() || is_private(target) => Route::Direct,
            None if tunnel_up => Route::Vpn,
            None => match self.when_down {
                WhenDown::Wait => Route::Refuse,
                WhenDown::Direct => Route::Direct,
            },
        }
    }
}

/// The method sends `ip_is_private` traffic direct.
fn is_private(address: Ipv4Addr) -> bool {
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_multicast()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
    const ALWAYS: Option<RuleListKind> = Some(RuleListKind::Always);
    const NEVER: Option<RuleListKind> = Some(RuleListKind::Never);

    fn policy(mode: Mode, when_down: WhenDown) -> Policy {
        Policy { mode, when_down }
    }

    #[test]
    fn test_route_always_goes_vpn_then_fails_open() {
        for mode in [Mode::Off, Mode::Lan, Mode::Internet, Mode::Full] {
            let policy = policy(mode, WhenDown::Wait);

            assert_eq!(policy.route(ALWAYS, PUBLIC, true), Route::Vpn);
            assert_eq!(policy.route(ALWAYS, PUBLIC, false), Route::Direct);
        }
    }

    #[test]
    fn test_route_never_goes_direct_in_every_state() {
        for mode in [Mode::Off, Mode::Lan, Mode::Internet, Mode::Full] {
            let policy = policy(mode, WhenDown::Wait);

            assert_eq!(policy.route(NEVER, PUBLIC, true), Route::Direct);
            assert_eq!(policy.route(NEVER, PUBLIC, false), Route::Direct);
        }
    }

    #[test]
    fn test_route_unmatched_follows_mode_and_when_down() {
        assert_eq!(
            policy(Mode::Off, WhenDown::Wait).route(None, PUBLIC, true),
            Route::Direct
        );
        assert_eq!(
            policy(Mode::Full, WhenDown::Wait).route(None, PUBLIC, true),
            Route::Vpn
        );
        assert_eq!(
            policy(Mode::Internet, WhenDown::Wait).route(None, PUBLIC, false),
            Route::Refuse
        );
        assert_eq!(
            policy(Mode::Internet, WhenDown::Direct).route(None, PUBLIC, false),
            Route::Direct
        );
    }

    #[test]
    fn test_route_private_unmatched_goes_direct() {
        let policy = policy(Mode::Full, WhenDown::Wait);

        assert_eq!(
            policy.route(None, Ipv4Addr::new(192, 168, 1, 63), true),
            Route::Direct
        );
        assert_eq!(
            policy.route(ALWAYS, Ipv4Addr::new(192, 168, 1, 63), true),
            Route::Vpn
        );
    }
}

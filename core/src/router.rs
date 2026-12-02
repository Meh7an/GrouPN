//! The node router's rule set (decision 9, proven in M0.7): what the agent's TUN captures, which
//! names get FakeIP or local answers, and where each entry and all other traffic goes, for each
//! app state and tunnel state.

use std::{fmt, net::Ipv4Addr, str::FromStr};

use serde::Serialize;
use shared::{RoutingRule, RuleListKind, RuleLists};

use crate::rules::{self, cidr_text};

/// The FakeIP range the agent's DNS answers *always* names from (M0.7).
pub const ROUTER_FAKE_IP_RANGE: &str = "198.18.0.0/16";

/// The two halves of the default route, so the physical default stays in place (M0.7).
const SPLIT_DEFAULT: [&str; 2] = ["0.0.0.0/1", "128.0.0.0/1"];

/// The app's state: off, or connected with one of the method's profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Lan,
    Internet,
    Full,
}

impl Mode {
    /// Every state, off first.
    pub const ALL: [Self; 4] = [Self::Off, Self::Lan, Self::Internet, Self::Full];

    /// Whether the TUN takes all internet traffic, not only the *always* entries.
    pub fn captures_all(self) -> bool {
        matches!(self, Self::Internet | Self::Full)
    }

    /// The state's name, as in `off` or `full`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lan => "lan",
            Self::Internet => "internet",
            Self::Full => "full",
        }
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == input)
            .ok_or_else(|| format!("unknown mode {input:?}: off, lan, internet or full"))
    }
}

/// What unmatched internet traffic does in `internet` and `full` while REALITY is down. The
/// default is decided before M2.2 (PROGRESS.md, Waiting on Mehran).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WhenDown {
    /// Refused until the tunnel is back: nothing leaks to the direct path.
    Wait,
    /// Sent direct, as *always* entries are.
    Direct,
}

/// Whether REALITY (or the CDN exit) currently carries traffic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelState {
    Up,
    Down,
}

/// Where a flow goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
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

/// Decides a flow's route from the app's state and the tunnel's health.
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

/// What the router's rule set is made from.
#[derive(Debug, Clone, Copy)]
pub struct RouterInput<'a> {
    pub lists: &'a RuleLists,
    pub mode: Mode,
    pub tunnel: TunnelState,
    pub when_down: WhenDown,
    /// The exit's own address, kept out of the capture so the tunnel never loops into itself.
    pub server_address: Ipv4Addr,
}

/// One entry of the rule lists and where it sends a flow in this state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanEntry {
    pub rule: RoutingRule,
    pub list: RuleListKind,
    pub route: Route,
}

/// The router's whole configuration for one app state and tunnel state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouterPlan {
    pub mode: Mode,
    pub tunnel: TunnelState,
    /// The routes the TUN takes. Empty means the agent needs no TUN in this state.
    pub tun_routes: Vec<String>,
    /// Routes kept on the physical interface although a TUN route covers them.
    pub excluded_routes: Vec<String>,
    /// The range FakeIP answers come from, when any name gets one.
    pub fake_ip_range: Option<&'static str>,
    /// Names whose queries the agent answers with FakeIP, so their flows reach the TUN.
    pub fake_ip_domains: Vec<String>,
    /// Names the agent resolves with the system's resolver instead of through the tunnel.
    pub local_domains: Vec<String>,
    /// Every entry, most specific first; the first one that matches decides.
    pub entries: Vec<PlanEntry>,
    /// Where a flow that matches no entry goes, for a public address.
    pub unmatched: Route,
    /// Where a flow that matches no entry goes, for a private address.
    pub unmatched_private: Route,
}

impl RouterPlan {
    /// Builds the rule set for one state.
    pub fn new(input: RouterInput<'_>) -> Self {
        let RouterInput {
            lists,
            mode,
            tunnel,
            when_down,
            server_address,
        } = input;
        let policy = Policy { mode, when_down };
        let up = tunnel == TunnelState::Up;
        let public = Ipv4Addr::new(192, 0, 2, 1);
        let private = Ipv4Addr::new(192, 168, 0, 1);

        let always_domains = rules::domain_names(lists, RuleListKind::Always);
        let (tun_routes, excluded_routes, fake_ip_domains, local_domains) = if mode.captures_all() {
            let excluded = std::iter::once((server_address, 32))
                .chain(rules::excludable_never_networks(lists))
                .map(cidr_text)
                .collect();
            let routes = SPLIT_DEFAULT.map(str::to_owned).to_vec();
            let local = rules::domain_names(lists, RuleListKind::Never);
            (routes, excluded, Vec::new(), local)
        } else {
            let mut routes: Vec<String> = rules::networks(lists, RuleListKind::Always)
                .into_iter()
                .map(cidr_text)
                .collect();
            if !always_domains.is_empty() {
                routes.push(ROUTER_FAKE_IP_RANGE.to_owned());
            }
            (routes, Vec::new(), always_domains, Vec::new())
        };

        let entries = rules::most_specific_first(lists)
            .into_iter()
            .map(|(rule, list)| PlanEntry {
                rule: rule.clone(),
                list,
                route: policy.route(Some(list), public, up),
            })
            .collect();

        Self {
            mode,
            tunnel,
            tun_routes,
            excluded_routes,
            fake_ip_range: (!fake_ip_domains.is_empty()).then_some(ROUTER_FAKE_IP_RANGE),
            fake_ip_domains,
            local_domains,
            entries,
            unmatched: policy.route(None, public, up),
            unmatched_private: policy.route(None, private, up),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
    const ALWAYS: Option<RuleListKind> = Some(RuleListKind::Always);
    const NEVER: Option<RuleListKind> = Some(RuleListKind::Never);
    const SERVER: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 10);

    fn policy(mode: Mode, when_down: WhenDown) -> Policy {
        Policy { mode, when_down }
    }

    fn plan(lists: &RuleLists, mode: Mode, tunnel: TunnelState) -> RouterPlan {
        RouterPlan::new(RouterInput {
            lists,
            mode,
            tunnel,
            when_down: WhenDown::Wait,
            server_address: SERVER,
        })
    }

    #[test]
    fn test_route_always_goes_vpn_then_fails_open() {
        for mode in Mode::ALL {
            let policy = policy(mode, WhenDown::Wait);

            assert_eq!(policy.route(ALWAYS, PUBLIC, true), Route::Vpn);
            assert_eq!(policy.route(ALWAYS, PUBLIC, false), Route::Direct);
        }
    }

    #[test]
    fn test_route_never_goes_direct_in_every_state() {
        for mode in Mode::ALL {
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

    #[test]
    fn test_mode_parses_its_own_names() {
        for mode in Mode::ALL {
            assert_eq!(mode.as_str().parse::<Mode>(), Ok(mode));
        }
        assert!("on".parse::<Mode>().is_err());
    }

    #[test]
    fn test_plan_with_empty_lists_needs_no_tun_while_off_or_lan() {
        let lists = RuleLists::new();

        for mode in [Mode::Off, Mode::Lan] {
            let plan = plan(&lists, mode, TunnelState::Up);
            assert!(plan.tun_routes.is_empty());
            assert!(plan.entries.is_empty());
            assert_eq!(plan.fake_ip_range, None);
            assert_eq!(plan.unmatched, Route::Direct);
        }
        let full = plan(&lists, Mode::Full, TunnelState::Up);
        assert_eq!(full.tun_routes, ["0.0.0.0/1", "128.0.0.0/1"]);
        assert_eq!(full.excluded_routes, ["203.0.113.10/32"]);
        assert_eq!(full.unmatched, Route::Vpn);
    }
}

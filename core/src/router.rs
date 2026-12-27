//! The node router's rule set (decision 9, proven in M0.7): what the agent's TUN captures, which
//! names get FakeIP or local answers, and where each entry and all other traffic goes, for each
//! app state and tunnel state.
//!
//! Pinned services (M3.1, proven in M0.4) sit on top of that. A [`ServicePin`] is an overlay
//! address, a protocol and a port that stay reachable through WireGuard although the profile
//! would not route them. The agent passes the pins that apply in the current state; the plan then
//! puts the pinned address's `/32` into the TUN in every state, so the TUN is needed even in
//! `off` with no rules, and orders its entries as follows: one [`Route::Pinned`] entry per pin,
//! then one [`Route::Refuse`] entry per pinned address (any other port or protocol there is never
//! sent to the physical network), then the rule lists' entries. A pin's route does not depend on
//! the tunnel: it uses WireGuard directly, so it is [`Route::Pinned`] whether the exit is up or
//! down, and its dial fails, and the flow is reset, when WireGuard itself is down. A pin on the
//! exit's own address is dropped, as that address is never captured.
//!
//! Application rules (M3.2) come next in the order of decision: pins, then application rules,
//! then domain and address rules, then the profile. An application set *never* stays direct even
//! to a name on the *always* list; a flow whose owner is not known gets no application rule. Where
//! the OS cannot mark an application's traffic itself (Windows, macOS), the caller sets
//! [`RouterInput::apps_capture_all`], and while an *always* application rule exists the TUN
//! takes all traffic in every mode ([`RouterPlan::app_capture`]); the router sends what no rule
//! claims straight back out.
//!
//! Several hubs (v0.3 M2.1): [`Route::Vpn`] names the profile whose exit carries the flow, and
//! every connected hub's address stays out of the capture.
//!
//! Profile rules (v0.3 M2.2): an *always* rule goes through the selected profile, or through the
//! one it names. While the named profile's exit is down the rule is skipped: the flow goes where
//! it would without that rule. An *always* rule that names none fails open to the direct path as
//! before.
//!
//! Port rules (v0.3 M2.2) decide last of the rules, after domains and addresses, and for public
//! addresses only. An *always* one makes the TUN take all traffic in every mode and on every OS
//! ([`RouterPlan::port_capture`]), since its traffic goes to any address. A query to port 53 is
//! answered by the router itself before any rule, so no port rule moves DNS.
//!
//! Adapter exceptions (v0.3 M4.1) decide no route: they say which network adapter an application's
//! connections leave by, which only the router can do for one application. So the router must see
//! all of that application's flows in every mode, as for an *always* application rule, and no
//! *never* range is left out of the capture ([`RouterPlan::excepted`]).

use std::{fmt, net::Ipv4Addr, num::NonZeroU16, str::FromStr};

use serde::Serialize;
use shared::{
    AppId, AppPlatform, ProfileId, Protocol, RoutingRule, RuleEntry, RuleListKind, RuleLists,
};

use crate::rules::{self, AppMatcher, Matcher, Verdict, cidr_text};

/// The FakeIP range the agent's DNS answers the rules' names from (M0.7).
pub const ROUTER_FAKE_IP_RANGE: &str = "198.18.0.0/16";

/// [`ROUTER_FAKE_IP_RANGE`] as a network.
const FAKE_IP_NETWORK: (Ipv4Addr, u8) = (Ipv4Addr::new(198, 18, 0, 0), 16);

/// The two halves of each default route, so the physical default stays in place (M0.7). IPv6 is
/// captured to be rejected, as gen.py's profiles do.
const SPLIT_DEFAULT: [&str; 4] = ["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"];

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
    /// Through the exit of this profile's hub.
    Vpn(ProfileId),
    Direct,
    /// Reset at once, so the app retries soon instead of waiting on a dead path.
    Refuse,
    /// Through WireGuard to a pinned service, on a socket bound to the WireGuard interface,
    /// whatever the profile and the exit's state.
    Pinned,
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Vpn(_) => "vpn",
            Self::Direct => "direct",
            Self::Refuse => "refuse",
            Self::Pinned => "pinned",
        })
    }
}

/// A service on the overlay that stays reachable through WireGuard: a peer's overlay address,
/// and the protocol and port the service listens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct ServicePin {
    pub address: Ipv4Addr,
    pub protocol: Protocol,
    pub port: NonZeroU16,
}

/// Decides a flow's route from the app's state and the tunnel's health.
#[derive(Debug, Clone, Copy)]
pub struct Policy {
    pub mode: Mode,
    pub when_down: WhenDown,
    /// The selected profile, whose exit carries every VPN flow no rule sends elsewhere; `None`
    /// without a profile, which no such flow goes through.
    pub exit: Option<ProfileId>,
}

impl Policy {
    /// Where a flow to `target` goes. `verdicts` are what the rules it matches say, in the order
    /// of decision; `up` tells whether a profile's exit carries traffic.
    pub fn route(
        &self,
        verdicts: impl IntoIterator<Item = Verdict>,
        target: Ipv4Addr,
        up: impl Fn(ProfileId) -> bool,
    ) -> Route {
        let selected = self.exit.filter(|&profile| up(profile)).map(Route::Vpn);
        for verdict in verdicts {
            match (verdict.list, verdict.via) {
                (RuleListKind::Never, _) => return Route::Direct,
                // Decision 9: *always* entries fail open until the tunnel recovers.
                (RuleListKind::Always, None) => return selected.unwrap_or(Route::Direct),
                (RuleListKind::Always, Some(profile)) if up(profile) => {
                    return Route::Vpn(profile);
                }
                // The hub it names is not there, so the rule is not either.
                (RuleListKind::Always, Some(_)) => {}
            }
        }
        if !self.mode.captures_all() || is_private(target) {
            return Route::Direct;
        }
        selected.unwrap_or(match self.when_down {
            WhenDown::Wait => Route::Refuse,
            WhenDown::Direct => Route::Direct,
        })
    }
}

/// Whether `address` is on no public network: the method sends `ip_is_private` traffic direct,
/// and no port rule is for it.
pub fn is_private(address: Ipv4Addr) -> bool {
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
    /// The selected profile, as [`Policy::exit`]; `tunnel` is its exit's state.
    pub exit: Option<ProfileId>,
    /// The other profiles whose exits carry traffic now, for the rules that name them.
    pub others_up: &'a [ProfileId],
    /// Every connected hub's own address, kept out of the capture so no tunnel loops into
    /// itself.
    pub hub_addresses: &'a [Ipv4Addr],
    /// The pinned services that apply in this state, already chosen by the caller: none where the
    /// overlay is routed anyway.
    pub pins: &'a [ServicePin],
    /// Whether this platform can only tell applications apart inside the router, so that the TUN
    /// must take all traffic, in every mode, while an *always* application rule exists (Windows
    /// and macOS). False where the OS marks an application's traffic itself (Linux).
    pub apps_capture_all: bool,
}

/// What an entry of the plan matches. A rule list entry serializes as it always has, with `rule`
/// and `list`; a pin as its `address`, `protocol` and `port`; the refusal of a pinned address's
/// other flows as its `address` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PlanMatch {
    /// An entry of a rule list.
    List {
        rule: RoutingRule,
        list: RuleListKind,
        /// The profile an *always* rule names.
        #[serde(skip_serializing_if = "Option::is_none")]
        via: Option<ProfileId>,
    },
    /// Exactly this address, protocol and port.
    Pin(ServicePin),
    /// Every other flow to a pinned address.
    Address { address: Ipv4Addr },
}

/// One entry of the plan and where it sends a flow in this state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanEntry {
    #[serde(flatten)]
    pub matches: PlanMatch,
    pub route: Route,
}

impl PlanEntry {
    /// The rule with its list and profile, when this is an entry of a rule list.
    pub fn list_entry(&self) -> Option<RuleEntry<'_>> {
        match &self.matches {
            PlanMatch::List { rule, list, via } => Some(RuleEntry {
                rule,
                list: *list,
                via: *via,
            }),
            PlanMatch::Pin(_) | PlanMatch::Address { .. } => None,
        }
    }
}

/// The router's whole configuration for one app state and tunnel state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouterPlan {
    pub mode: Mode,
    pub tunnel: TunnelState,
    /// What unmatched internet traffic does while the tunnel is down.
    pub when_down: WhenDown,
    /// The selected profile, as [`Policy::exit`].
    pub exit: Option<ProfileId>,
    /// The other profiles whose exits carry traffic.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub others_up: Vec<ProfileId>,
    /// The routes the TUN takes. Empty means the agent needs no TUN in this state.
    pub tun_routes: Vec<String>,
    /// Routes kept on the physical interface although a TUN route covers them.
    pub excluded_routes: Vec<String>,
    /// The range FakeIP answers come from, when any name gets one.
    pub fake_ip_range: Option<&'static str>,
    /// Names whose queries the agent answers with FakeIP, so their flows reach the TUN: every
    /// name of both lists.
    pub fake_ip_domains: Vec<String>,
    /// The pinned services, sorted and without duplicates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<ServicePin>,
    /// Whether the TUN takes all traffic only because an *always* application rule or an adapter
    /// exception needs the router to see every flow's owner. Then every flow no pin or rule
    /// claims goes direct, whatever the mode.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub app_capture: bool,
    /// The applications with an adapter exception, whose flows must all reach the router.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excepted: Vec<AppId>,
    /// Whether the TUN takes all traffic for an *always* port rule, whatever the mode.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub port_capture: bool,
    /// Whether the router answers the peers' names (v0.3 M5.1), which may need its TUN where
    /// nothing else does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub peer_names: bool,
    /// Every entry, in the order that decides: pins, then application rules, then the rest most
    /// specific first. The first one that matches decides, one for a profile that is down left
    /// out; such an entry has the route of a flow that matches nothing else.
    pub entries: Vec<PlanEntry>,
    /// Where a flow that matches no entry goes, for a public address.
    pub unmatched: Route,
    /// Where a flow that matches no entry goes, for a private address.
    pub unmatched_private: Route,
}

impl RouterPlan {
    /// Builds the rule set for one state, with no adapter exceptions.
    pub fn new(input: RouterInput<'_>) -> Self {
        Self::with_exceptions(input, Vec::new())
    }

    /// Builds the rule set for one state, where the applications in `excepted` have an adapter
    /// exception.
    pub fn with_exceptions(input: RouterInput<'_>, excepted: Vec<AppId>) -> Self {
        let RouterInput {
            lists,
            mode,
            tunnel,
            when_down,
            exit,
            others_up,
            hub_addresses,
            pins,
            apps_capture_all,
        } = input;
        let policy = Policy {
            mode,
            when_down,
            exit,
        };
        let up = |profile| is_up(profile, exit, tunnel, others_up);
        let public = Ipv4Addr::new(192, 0, 2, 1);
        let private = Ipv4Addr::new(192, 168, 0, 1);

        let always_app = rules::apps(lists).any(|(_, list)| list == RuleListKind::Always);
        let app_capture = apps_capture_all && (always_app || !excepted.is_empty());
        let port_capture = rules::has_always_port(lists);
        let mut hubs: Vec<(Ipv4Addr, u8)> =
            hub_addresses.iter().map(|&address| (address, 32)).collect();
        hubs.sort_unstable();
        hubs.dedup();
        let mut fake_ip_domains = rules::domain_names(lists, RuleListKind::Always);
        let captures_all = mode.captures_all() || app_capture || port_capture;
        let (mut tun_routes, excluded_routes) = if captures_all {
            // An *always* application rule decides before an address rule, so no *never* range
            // may leave the capture while the router has to tell applications apart. A port rule
            // decides after it, so for one alone they may.
            let tells_apps = app_capture || !excepted.is_empty();
            let never = rules::excludable_never_networks(lists)
                .into_iter()
                .filter(|&network| !tells_apps && !rules::holds(FAKE_IP_NETWORK, network));
            let excluded = hubs.iter().copied().chain(never).map(cidr_text).collect();
            (SPLIT_DEFAULT.map(str::to_owned).to_vec(), excluded)
        } else {
            let mut captured = rules::networks(lists, RuleListKind::Always);
            captured.retain(|network| !hubs.contains(network));
            let excluded = hubs
                .iter()
                .copied()
                .filter(|&hub| captured.iter().any(|&network| rules::holds(network, hub)))
                .map(cidr_text)
                .collect();
            let routes = captured.into_iter().map(cidr_text).collect();
            (routes, excluded)
        };
        // With no *always* entry in `off` and `lan` nothing is captured, so *never* names need no
        // stand-in either.
        if !tun_routes.is_empty() || !fake_ip_domains.is_empty() {
            fake_ip_domains.extend(rules::domain_names(lists, RuleListKind::Never));
        }
        if !fake_ip_domains.is_empty() {
            tun_routes.push(ROUTER_FAKE_IP_RANGE.to_owned());
        }

        let pins = distinct_pins(pins, hub_addresses);
        let mut addresses: Vec<Ipv4Addr> = pins.iter().map(|pin| pin.address).collect();
        addresses.dedup();
        // After the FakeIP logic above: a pin opens the TUN but gives the names no stand-ins.
        for &address in &addresses {
            let route = cidr_text((address, 32));
            if !tun_routes.contains(&route) {
                tun_routes.push(route);
            }
        }

        let pinned = pins.iter().map(|&pin| PlanEntry {
            matches: PlanMatch::Pin(pin),
            route: Route::Pinned,
        });
        let refused = addresses.iter().map(|&address| PlanEntry {
            matches: PlanMatch::Address { address },
            route: Route::Refuse,
        });
        let listed = rules::most_specific_first(lists)
            .into_iter()
            .map(|entry| PlanEntry {
                matches: PlanMatch::List {
                    rule: entry.rule.clone(),
                    list: entry.list,
                    via: entry.via,
                },
                route: policy.route([Verdict::from(entry)], public, up),
            });
        let entries = pinned.chain(refused).chain(listed).collect();

        Self {
            mode,
            tunnel,
            when_down,
            exit,
            others_up: others_up.to_vec(),
            tun_routes,
            excluded_routes,
            fake_ip_range: (!fake_ip_domains.is_empty()).then_some(ROUTER_FAKE_IP_RANGE),
            fake_ip_domains,
            pins,
            app_capture,
            excepted,
            port_capture,
            peer_names: false,
            entries,
            unmatched: policy.route([], public, up),
            unmatched_private: policy.route([], private, up),
        }
    }

    /// The same plan, with the peers' names answered or not.
    #[must_use]
    pub fn with_peer_names(self, peer_names: bool) -> Self {
        Self { peer_names, ..self }
    }

    /// Whether the TUN takes all internet traffic: in `internet` and `full`, and while an
    /// *always* application or port rule needs the router to see every flow.
    pub fn captures_all(&self) -> bool {
        self.mode.captures_all() || self.app_capture || self.port_capture
    }

    /// Whether `profile`'s exit carries traffic, as the plan was told.
    pub fn is_up(&self, profile: ProfileId) -> bool {
        is_up(profile, self.exit, self.tunnel, &self.others_up)
    }

    /// The lookup for the plan's application rules, compared as `platform` compares them.
    pub fn app_matcher(&self, platform: AppPlatform) -> AppMatcher {
        AppMatcher::from_entries(
            platform,
            self.entries.iter().filter_map(PlanEntry::list_entry),
        )
    }

    /// The policy that decides each flow, also one whose dial has just failed.
    pub fn policy(&self) -> Policy {
        Policy {
            mode: self.mode,
            when_down: self.when_down,
            exit: self.exit,
        }
    }

    /// The lookup tables for the plan's rule list entries; pins are not in them.
    pub fn matcher(&self) -> Matcher {
        Matcher::from_entries(self.entries.iter().filter_map(PlanEntry::list_entry))
    }
}

/// Whether `profile`'s exit carries traffic: the selected one's by `tunnel`, another's by its
/// place in `others_up`.
fn is_up(
    profile: ProfileId,
    selected: Option<ProfileId>,
    tunnel: TunnelState,
    others_up: &[ProfileId],
) -> bool {
    if selected == Some(profile) {
        tunnel == TunnelState::Up
    } else {
        others_up.contains(&profile)
    }
}

/// `pins` sorted by address, port and protocol, without duplicates and without a hub's own
/// address.
fn distinct_pins(pins: &[ServicePin], hub_addresses: &[Ipv4Addr]) -> Vec<ServicePin> {
    let mut pins: Vec<ServicePin> = pins
        .iter()
        .copied()
        .filter(|pin| !hub_addresses.contains(&pin.address))
        .collect();
    pins.sort_by_key(|pin| (pin.address, pin.port, pin.protocol.as_str()));
    pins.dedup();
    pins
}

#[cfg(test)]
mod tests {
    use shared::DomainMatch;

    use super::*;

    const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
    const ALWAYS: Option<RuleListKind> = Some(RuleListKind::Always);
    const NEVER: Option<RuleListKind> = Some(RuleListKind::Never);
    const SERVER: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 10);
    const EXIT: ProfileId = ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([4; 32]));
    const VPN: Route = Route::Vpn(EXIT);

    fn policy(mode: Mode, when_down: WhenDown) -> Policy {
        Policy {
            mode,
            when_down,
            exit: Some(EXIT),
        }
    }

    /// Where a flow whose first match is a rule on `list` that names no profile goes.
    fn route(policy: Policy, list: Option<RuleListKind>, target: Ipv4Addr, up: bool) -> Route {
        policy.route(list.map(Verdict::from), target, |_| up)
    }

    fn plan(lists: &RuleLists, mode: Mode, tunnel: TunnelState) -> RouterPlan {
        pinned_plan(lists, mode, tunnel, &[])
    }

    fn pinned_plan(
        lists: &RuleLists,
        mode: Mode,
        tunnel: TunnelState,
        pins: &[ServicePin],
    ) -> RouterPlan {
        RouterPlan::new(RouterInput {
            lists,
            mode,
            tunnel,
            when_down: WhenDown::Wait,
            exit: Some(EXIT),
            others_up: &[],
            hub_addresses: &[SERVER],
            pins,
            apps_capture_all: false,
        })
    }

    fn app_plan(lists: &RuleLists, mode: Mode, apps_capture_all: bool) -> RouterPlan {
        RouterPlan::new(RouterInput {
            lists,
            mode,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: Some(EXIT),
            others_up: &[],
            hub_addresses: &[SERVER],
            pins: &[],
            apps_capture_all,
        })
    }

    fn app_lists(always: &[&str], never: &[&str], others: &[&str]) -> RuleLists {
        let mut lists = lists(others, &[]);
        for (kind, ids) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for id in ids {
                let rule = RoutingRule::parse(&format!("app:{id}"), DomainMatch::Exact).unwrap();
                lists.add(kind, rule).unwrap();
            }
        }
        lists
    }

    fn pin(last: u8, protocol: Protocol, port: u16) -> ServicePin {
        ServicePin {
            address: Ipv4Addr::new(10, 66, 0, last),
            protocol,
            port: NonZeroU16::new(port).unwrap(),
        }
    }

    #[test]
    fn test_route_always_goes_vpn_then_fails_open() {
        for mode in Mode::ALL {
            let policy = policy(mode, WhenDown::Wait);

            assert_eq!(route(policy, ALWAYS, PUBLIC, true), VPN);
            assert_eq!(route(policy, ALWAYS, PUBLIC, false), Route::Direct);
        }
    }

    #[test]
    fn test_route_never_goes_direct_in_every_state() {
        for mode in Mode::ALL {
            let policy = policy(mode, WhenDown::Wait);

            assert_eq!(route(policy, NEVER, PUBLIC, true), Route::Direct);
            assert_eq!(route(policy, NEVER, PUBLIC, false), Route::Direct);
        }
    }

    const OTHER: ProfileId = ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([7; 32]));

    fn via(profile: ProfileId) -> Verdict {
        Verdict {
            list: RuleListKind::Always,
            via: Some(profile),
        }
    }

    #[test]
    fn test_route_a_named_profile_carries_the_flow_in_every_mode() {
        for mode in Mode::ALL {
            let policy = policy(mode, WhenDown::Wait);

            let both = policy.route([via(OTHER)], PUBLIC, |_| true);
            let alone = policy.route([via(OTHER)], PUBLIC, |profile| profile == OTHER);

            assert_eq!(both, Route::Vpn(OTHER), "{mode:?}");
            assert_eq!(alone, Route::Vpn(OTHER), "{mode:?}");
        }
    }

    #[test]
    fn test_route_a_rule_for_a_profile_that_is_down_is_skipped() {
        let selected_up = |profile| profile == EXIT;
        let always = Verdict::from(RuleListKind::Always);
        let never = Verdict::from(RuleListKind::Never);

        for mode in Mode::ALL {
            let policy = policy(mode, WhenDown::Wait);
            let route = |next: &[Verdict]| {
                let verdicts = [via(OTHER)].into_iter().chain(next.iter().copied());
                policy.route(verdicts, PUBLIC, selected_up)
            };

            assert_eq!(route(&[]), policy.route([], PUBLIC, selected_up));
            assert_eq!(route(&[always]), VPN, "{mode:?}");
            assert_eq!(route(&[never]), Route::Direct, "{mode:?}");
            assert_eq!(route(&[via(EXIT), never]), VPN, "{mode:?}");
        }
    }

    #[test]
    fn test_route_a_rule_that_names_the_selected_profile_waits_with_the_rest_when_it_is_down() {
        let full = policy(Mode::Full, WhenDown::Wait);

        assert_eq!(full.route([via(EXIT)], PUBLIC, |_| false), Route::Refuse);
        assert_eq!(route(full, ALWAYS, PUBLIC, false), Route::Direct);
    }

    #[test]
    fn test_route_unmatched_follows_mode_and_when_down() {
        assert_eq!(
            route(policy(Mode::Off, WhenDown::Wait), None, PUBLIC, true),
            Route::Direct
        );
        assert_eq!(
            route(policy(Mode::Full, WhenDown::Wait), None, PUBLIC, true),
            VPN
        );
        assert_eq!(
            route(policy(Mode::Internet, WhenDown::Wait), None, PUBLIC, false),
            Route::Refuse
        );
        assert_eq!(
            route(
                policy(Mode::Internet, WhenDown::Direct),
                None,
                PUBLIC,
                false
            ),
            Route::Direct
        );
    }

    #[test]
    fn test_route_private_unmatched_goes_direct() {
        let policy = policy(Mode::Full, WhenDown::Wait);

        let private = Ipv4Addr::new(192, 168, 1, 63);

        assert_eq!(route(policy, None, private, true), Route::Direct);
        assert_eq!(route(policy, ALWAYS, private, true), VPN);
    }

    #[test]
    fn test_plan_port_capture_takes_everything_in_every_mode_and_on_every_os() {
        let lists = lists(&["udp/50000-65535"], &["198.51.100.0/24"]);

        for mode in Mode::ALL {
            for marks_apps in [false, true] {
                let plan = app_plan(&lists, mode, !marks_apps);

                assert!(plan.port_capture && plan.captures_all(), "{mode:?}");
                assert!(!plan.app_capture);
                assert_eq!(plan.tun_routes, SPLIT_DEFAULT);
                assert_eq!(
                    plan.excluded_routes,
                    ["203.0.113.10/32", "198.51.100.0/24"],
                    "an address decides before a port, so the range may stay out"
                );
            }
        }
        assert_eq!(app_plan(&lists, Mode::Off, false).unmatched, Route::Direct);
    }

    #[test]
    fn test_plan_a_never_port_rule_captures_nothing_by_itself() {
        let plan = plan(&lists(&[], &["tcp/443"]), Mode::Off, TunnelState::Up);

        assert!(!plan.port_capture);
        assert!(plan.tun_routes.is_empty());
    }

    #[test]
    fn test_plan_sends_an_entry_through_the_profile_it_names() {
        let mut lists = lists(&["a.example", "b.example"], &[]);
        let named = RoutingRule::parse("a.example", DomainMatch::WithSubdomains).unwrap();
        lists.set_via(&named, Some(OTHER));
        let plan = |others_up| {
            RouterPlan::new(RouterInput {
                lists: &lists,
                mode: Mode::Off,
                tunnel: TunnelState::Up,
                when_down: WhenDown::Wait,
                exit: Some(EXIT),
                others_up,
                hub_addresses: &[SERVER],
                pins: &[],
                apps_capture_all: false,
            })
        };

        let up = plan(&[OTHER]);
        let down = plan(&[]);

        assert!(up.is_up(OTHER) && up.is_up(EXIT) && !down.is_up(OTHER));
        assert_eq!(up.entries[0].route, Route::Vpn(OTHER));
        assert_eq!(up.entries[1].route, VPN);
        assert_eq!(down.entries[0].route, Route::Direct);
        assert_eq!(up.tun_routes, down.tun_routes);
        assert_eq!(up.fake_ip_domains, ["a.example", "b.example"]);
        let json = serde_json::to_value(&up.entries).unwrap();
        assert_eq!(json[0]["via"], OTHER.to_text());
        assert!(json[1].get("via").is_none());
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
        assert_eq!(
            full.tun_routes,
            ["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"]
        );
        assert_eq!(full.excluded_routes, ["203.0.113.10/32"]);
        assert_eq!(full.unmatched, VPN);
        assert_eq!(full.policy().when_down, WhenDown::Wait);
    }

    fn lists(always: &[&str], never: &[&str]) -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, entries) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for entry in entries {
                let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
                lists.add(kind, rule).unwrap();
            }
        }
        lists
    }

    #[test]
    fn test_plan_keeps_the_exit_out_of_an_always_network_that_covers_it() {
        let plan = plan(&lists(&["203.0.113.0/24"], &[]), Mode::Off, TunnelState::Up);

        assert_eq!(plan.tun_routes, ["203.0.113.0/24"]);
        assert_eq!(plan.excluded_routes, ["203.0.113.10/32"]);
    }

    #[test]
    fn test_plan_never_captures_the_exit_itself() {
        let plan = plan(&lists(&["203.0.113.10"], &[]), Mode::Lan, TunnelState::Up);

        assert!(plan.tun_routes.is_empty());
        assert!(plan.excluded_routes.is_empty());
    }

    #[test]
    fn test_plan_gives_both_lists_names_fake_ips_only_where_a_tun_is_needed() {
        let both = lists(&["a.example"], &["b.example"]);
        let never = lists(&[], &["b.example"]);

        for mode in Mode::ALL {
            let plan = plan(&both, mode, TunnelState::Up);
            assert_eq!(plan.fake_ip_domains, ["a.example", "b.example"]);
            assert!(plan.tun_routes.iter().any(|r| r == ROUTER_FAKE_IP_RANGE));
        }
        assert!(
            plan(&never, Mode::Off, TunnelState::Up)
                .tun_routes
                .is_empty()
        );
        assert_eq!(
            plan(&never, Mode::Full, TunnelState::Up).fake_ip_domains,
            ["b.example"]
        );
    }

    #[test]
    fn test_plan_never_excludes_the_fake_range() {
        let plan = plan(
            &lists(&[], &["198.18.5.0/24", "198.18.0.0/15"]),
            Mode::Full,
            TunnelState::Up,
        );

        assert_eq!(plan.excluded_routes, ["203.0.113.10/32", "198.18.0.0/15"]);
    }

    #[test]
    fn test_matcher_from_a_plan_agrees_with_the_lists() {
        let lists = lists(
            &["example.com", "10.9.0.0/16"],
            &["cdn.example.com", "10.0.0.0/8"],
        );
        let matcher = plan(&lists, Mode::Off, TunnelState::Up).matcher();

        assert_eq!(matcher.domain("www.example.com"), ALWAYS);
        assert_eq!(matcher.domain("x.cdn.example.com"), NEVER);
        assert_eq!(matcher.ip(Ipv4Addr::new(10, 9, 1, 1)), ALWAYS);
        assert_eq!(matcher.ip(Ipv4Addr::new(10, 1, 1, 1)), NEVER);
    }

    #[test]
    fn test_plan_without_pins_has_none_in_any_mode() {
        let lists = RuleLists::new();

        for mode in Mode::ALL {
            let plan = plan(&lists, mode, TunnelState::Up);
            assert!(plan.pins.is_empty());
            assert!(
                plan.entries
                    .iter()
                    .all(|entry| entry.list_entry().is_some())
            );
        }
        for mode in [Mode::Off, Mode::Lan] {
            assert!(plan(&lists, mode, TunnelState::Up).tun_routes.is_empty());
        }
    }

    #[test]
    fn test_plan_pin_puts_its_address_in_the_tun_in_every_mode() {
        let lists = RuleLists::new();
        let pins = [pin(1, Protocol::Tcp, 7070)];

        for mode in Mode::ALL {
            let plan = pinned_plan(&lists, mode, TunnelState::Up, &pins);
            assert_eq!(plan.pins, pins, "{mode:?}");
            assert!(plan.tun_routes.contains(&"10.66.0.1/32".to_owned()));
            assert_eq!(plan.fake_ip_range, None);
        }
        let off = pinned_plan(&lists, Mode::Off, TunnelState::Up, &pins);
        assert_eq!(off.tun_routes, ["10.66.0.1/32"]);
        assert_eq!(off.unmatched, Route::Direct);
        let internet = pinned_plan(&lists, Mode::Internet, TunnelState::Up, &pins);
        assert_eq!(
            internet.tun_routes,
            [
                "0.0.0.0/1",
                "128.0.0.0/1",
                "::/1",
                "8000::/1",
                "10.66.0.1/32"
            ]
        );
        assert_eq!(internet.excluded_routes, ["203.0.113.10/32"]);
    }

    #[test]
    fn test_plan_pin_gives_never_names_no_fake_ips_while_off() {
        let plan = pinned_plan(
            &lists(&[], &["b.example"]),
            Mode::Off,
            TunnelState::Up,
            &[pin(1, Protocol::Udp, 53)],
        );

        assert_eq!(plan.tun_routes, ["10.66.0.1/32"]);
        assert!(plan.fake_ip_domains.is_empty());
        assert_eq!(plan.fake_ip_range, None);
    }

    #[test]
    fn test_plan_pins_are_sorted_and_deduplicated_by_address() {
        let pins = [
            pin(2, Protocol::Tcp, 443),
            pin(1, Protocol::Udp, 53),
            pin(1, Protocol::Tcp, 8080),
            pin(2, Protocol::Tcp, 443),
            pin(1, Protocol::Tcp, 22),
        ];

        let plan = pinned_plan(&RuleLists::new(), Mode::Off, TunnelState::Up, &pins);

        assert_eq!(
            plan.pins,
            [
                pin(1, Protocol::Tcp, 22),
                pin(1, Protocol::Udp, 53),
                pin(1, Protocol::Tcp, 8080),
                pin(2, Protocol::Tcp, 443),
            ]
        );
        assert_eq!(plan.tun_routes, ["10.66.0.1/32", "10.66.0.2/32"]);
        assert_eq!(plan.entries.len(), 6);
    }

    #[test]
    fn test_plan_orders_pins_then_refusals_then_the_lists() {
        let lists = lists(&["example.com", "10.66.0.1"], &["10.66.0.0/16"]);
        let pins = [pin(1, Protocol::Tcp, 7070), pin(2, Protocol::Udp, 53)];

        let plan = pinned_plan(&lists, Mode::Internet, TunnelState::Up, &pins);

        let kinds: Vec<(&str, Route)> = plan
            .entries
            .iter()
            .map(|entry| {
                let kind = match entry.matches {
                    PlanMatch::Pin(_) => "pin",
                    PlanMatch::Address { .. } => "address",
                    PlanMatch::List { .. } => "list",
                };
                (kind, entry.route)
            })
            .collect();
        assert_eq!(
            kinds,
            [
                ("pin", Route::Pinned),
                ("pin", Route::Pinned),
                ("address", Route::Refuse),
                ("address", Route::Refuse),
                ("list", VPN),
                ("list", VPN),
                ("list", Route::Direct),
            ]
        );
        assert_eq!(plan.entries[0].matches, PlanMatch::Pin(pins[0]));
        assert_eq!(
            plan.entries[2].matches,
            PlanMatch::Address {
                address: Ipv4Addr::new(10, 66, 0, 1)
            }
        );
    }

    #[test]
    fn test_plan_pin_route_is_not_repeated_when_a_rule_has_it() {
        let plan = pinned_plan(
            &lists(&["10.66.0.1"], &[]),
            Mode::Off,
            TunnelState::Up,
            &[pin(1, Protocol::Tcp, 7070)],
        );

        assert_eq!(plan.tun_routes, ["10.66.0.1/32"]);
    }

    #[test]
    fn test_plan_pin_stays_pinned_while_the_tunnel_is_down() {
        let pins = [pin(1, Protocol::Tcp, 7070)];

        for when_down in [WhenDown::Wait, WhenDown::Direct] {
            for mode in Mode::ALL {
                let plan = RouterPlan::new(RouterInput {
                    lists: &RuleLists::new(),
                    mode,
                    tunnel: TunnelState::Down,
                    when_down,
                    exit: Some(EXIT),
                    others_up: &[],
                    hub_addresses: &[SERVER],
                    pins: &pins,
                    apps_capture_all: false,
                });
                assert_eq!(plan.entries[0].route, Route::Pinned);
                assert_eq!(plan.entries[1].route, Route::Refuse);
            }
        }
    }

    #[test]
    fn test_plan_never_pins_the_exit_itself() {
        let pins = [ServicePin {
            address: SERVER,
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(443).unwrap(),
        }];

        for mode in Mode::ALL {
            let plan = pinned_plan(&RuleLists::new(), mode, TunnelState::Up, &pins);
            assert!(plan.pins.is_empty());
            assert!(plan.entries.is_empty());
            assert!(!plan.tun_routes.contains(&"203.0.113.10/32".to_owned()));
        }
    }

    #[test]
    fn test_matcher_leaves_pinned_addresses_out_of_the_lists() {
        let plan = pinned_plan(
            &lists(&["example.com"], &[]),
            Mode::Off,
            TunnelState::Up,
            &[pin(1, Protocol::Tcp, 7070)],
        );
        let matcher = plan.matcher();

        assert_eq!(matcher.ip(Ipv4Addr::new(10, 66, 0, 1)), None);
        assert_eq!(matcher.domain("example.com"), ALWAYS);
    }

    #[test]
    fn test_route_pinned_is_lowercase_in_text_and_json() {
        assert_eq!(Route::Pinned.to_string(), "pinned");
        assert_eq!(serde_json::to_string(&Route::Pinned).unwrap(), "\"pinned\"");

        let plan = pinned_plan(
            &RuleLists::new(),
            Mode::Off,
            TunnelState::Up,
            &[pin(1, Protocol::Tcp, 7070)],
        );
        let json = serde_json::to_value(&plan.entries).unwrap();
        assert_eq!(json[0]["route"], "pinned");
        assert_eq!(json[0]["address"], "10.66.0.1");
        assert_eq!(json[0]["protocol"], "tcp");
        assert_eq!(json[0]["port"], 7070);
        assert_eq!(json[1]["route"], "refuse");
        assert_eq!(json[1]["address"], "10.66.0.1");
        assert!(json[1]["port"].is_null());
        assert_eq!(
            serde_json::to_value(&plan).unwrap()["pins"][0]["port"],
            7070
        );
    }

    #[test]
    fn test_plan_app_capture_takes_everything_in_every_mode_while_an_always_app_rule_exists() {
        let lists = app_lists(&["/usr/bin/a"], &[], &[]);

        for mode in Mode::ALL {
            let plan = app_plan(&lists, mode, true);

            assert!(plan.app_capture, "{mode:?}");
            assert!(plan.captures_all());
            assert_eq!(
                plan.tun_routes,
                ["0.0.0.0/1", "128.0.0.0/1", "::/1", "8000::/1"]
            );
            assert_eq!(plan.excluded_routes, ["203.0.113.10/32"]);
            assert_eq!(plan.policy().mode, mode);
        }
    }

    #[test]
    fn test_plan_app_capture_sends_whatever_no_rule_claims_direct_in_off_and_lan() {
        let lists = app_lists(&["/usr/bin/a"], &[], &[]);

        for mode in [Mode::Off, Mode::Lan] {
            let plan = app_plan(&lists, mode, true);

            assert_eq!(plan.unmatched, Route::Direct, "{mode:?}");
            assert_eq!(plan.unmatched_private, Route::Direct);
        }
        assert_eq!(app_plan(&lists, Mode::Full, true).unmatched, VPN);
    }

    #[test]
    fn test_plan_app_capture_needs_the_platform_flag_and_an_always_app_rule() {
        let never_only = app_lists(&[], &["/usr/bin/a"], &[]);
        let domains_only = lists(&["a.example"], &[]);
        let always = app_lists(&["/usr/bin/a"], &[], &[]);

        for mode in [Mode::Off, Mode::Lan] {
            assert!(!app_plan(&never_only, mode, true).app_capture);
            assert!(app_plan(&never_only, mode, true).tun_routes.is_empty());
            assert!(!app_plan(&domains_only, mode, true).app_capture);
            assert!(!app_plan(&always, mode, false).app_capture);
            assert!(app_plan(&always, mode, false).tun_routes.is_empty());
        }
        assert!(!app_plan(&always, Mode::Full, false).app_capture);
        assert!(!app_plan(&RuleLists::new(), Mode::Full, true).app_capture);
    }

    fn excepting(lists: &RuleLists, mode: Mode, apps_capture_all: bool) -> RouterPlan {
        RouterPlan::with_exceptions(
            RouterInput {
                lists,
                mode,
                tunnel: TunnelState::Up,
                when_down: WhenDown::Wait,
                exit: Some(EXIT),
                others_up: &[],
                hub_addresses: &[SERVER],
                pins: &[],
                apps_capture_all,
            },
            vec!["/usr/bin/firefox".parse().unwrap()],
        )
    }

    #[test]
    fn test_plan_an_exception_alone_captures_everything_where_the_platform_needs_it() {
        for mode in Mode::ALL {
            let plan = excepting(&RuleLists::new(), mode, true);

            assert!(plan.app_capture, "{mode:?}");
            assert!(plan.captures_all());
            assert_eq!(plan.excepted.len(), 1);
            assert_eq!(
                plan.unmatched,
                app_plan(&RuleLists::new(), mode, false).unmatched,
                "an exception decides no route"
            );
        }
    }

    #[test]
    fn test_plan_an_exception_captures_nothing_where_the_platform_marks_applications() {
        for mode in [Mode::Off, Mode::Lan] {
            let plan = excepting(&RuleLists::new(), mode, false);

            assert!(!plan.app_capture);
            assert!(plan.tun_routes.is_empty(), "{mode:?}");
        }
    }

    #[test]
    fn test_plan_an_exception_keeps_never_ranges_in_the_capture_on_every_platform() {
        let never = lists(&[], &["198.51.100.0/24"]);

        for capture in [true, false] {
            let plan = excepting(&never, Mode::Full, capture);

            assert_eq!(plan.excluded_routes, ["203.0.113.10/32"], "{capture}");
        }
        assert!(
            app_plan(&never, Mode::Full, false)
                .excluded_routes
                .contains(&"198.51.100.0/24".to_owned())
        );
    }

    #[test]
    fn test_plan_app_capture_stays_while_the_profile_a_rule_names_is_down() {
        let mut lists = app_lists(&["/usr/bin/w"], &[], &[]);
        let rule = RoutingRule::parse("app:/usr/bin/w", DomainMatch::Exact).unwrap();
        lists.set_via(&rule, Some(OTHER));

        let plan = app_plan(&lists, Mode::Off, true);

        assert!(plan.app_capture);
        assert_eq!(plan.entries[0].route, Route::Direct);
    }

    #[test]
    fn test_plan_app_capture_keeps_never_ranges_in_the_capture() {
        let mut lists = app_lists(&["/usr/bin/a"], &[], &[]);
        let range = RoutingRule::parse("198.51.100.0/24", DomainMatch::Exact).unwrap();
        lists.add(RuleListKind::Never, range).unwrap();

        for mode in Mode::ALL {
            let captured = app_plan(&lists, mode, true);
            let plain = app_plan(&lists, mode, false);

            assert_eq!(captured.excluded_routes, ["203.0.113.10/32"], "{mode:?}");
            if mode.captures_all() {
                assert_eq!(
                    plain.excluded_routes,
                    ["203.0.113.10/32", "198.51.100.0/24"]
                );
            }
        }
    }

    #[test]
    fn test_plan_app_capture_gives_listed_names_fake_ips_in_off() {
        let lists = app_lists(&["/usr/bin/a"], &[], &["a.example"]);

        let plan = app_plan(&lists, Mode::Off, true);

        assert_eq!(plan.fake_ip_domains, ["a.example"]);
        assert!(plan.tun_routes.iter().any(|r| r == ROUTER_FAKE_IP_RANGE));
    }

    #[test]
    fn test_plan_orders_pins_then_apps_then_domains_and_addresses() {
        let lists = app_lists(
            &["/usr/bin/a"],
            &["/usr/bin/b"],
            &["deep.example.com", "10.9.0.0/16"],
        );
        let pins = [pin(1, Protocol::Tcp, 7070)];

        let plan = pinned_plan(&lists, Mode::Internet, TunnelState::Up, &pins);

        let order: Vec<String> = plan
            .entries
            .iter()
            .map(|entry| match &entry.matches {
                PlanMatch::Pin(_) => "pin".to_owned(),
                PlanMatch::Address { .. } => "address".to_owned(),
                PlanMatch::List { rule, .. } => rule.to_string(),
            })
            .collect();
        assert_eq!(
            order,
            [
                "pin",
                "address",
                "app:/usr/bin/a",
                "app:/usr/bin/b",
                "deep.example.com",
                "10.9.0.0/16"
            ]
        );
        assert_eq!(plan.entries[2].route, VPN);
        assert_eq!(plan.entries[3].route, Route::Direct);
    }

    #[test]
    fn test_plan_app_entries_fail_open_while_the_tunnel_is_down() {
        let lists = app_lists(&["/usr/bin/a"], &["/usr/bin/b"], &[]);

        let plan = plan(&lists, Mode::Full, TunnelState::Down);

        assert_eq!(plan.entries[0].route, Route::Direct);
        assert_eq!(plan.entries[1].route, Route::Direct);
    }

    #[test]
    fn test_plan_app_matcher_agrees_with_the_lists() {
        let lists = app_lists(&["/usr/bin/a"], &["/usr/bin/b"], &["example.com"]);
        let plan = plan(&lists, Mode::Off, TunnelState::Up);
        let matcher = plan.app_matcher(AppPlatform::Linux);

        assert_eq!(
            matcher.list(&"/usr/bin/a".parse().unwrap()),
            Some(RuleListKind::Always)
        );
        assert_eq!(
            matcher.list(&"/usr/bin/b".parse().unwrap()),
            Some(RuleListKind::Never)
        );
        assert_eq!(plan.matcher().domain("example.com"), ALWAYS);
    }

    #[test]
    fn test_plan_with_app_rules_serializes_them_and_the_capture_only_when_set() {
        let lists = app_lists(&["/usr/bin/a"], &[], &[]);

        let json = serde_json::to_value(app_plan(&lists, Mode::Off, true)).unwrap();
        assert_eq!(json["app_capture"], true);
        assert_eq!(json["entries"][0]["rule"]["app"]["id"], "/usr/bin/a");
        assert_eq!(json["entries"][0]["list"], "always");

        let json = serde_json::to_value(app_plan(&lists, Mode::Off, false)).unwrap();
        assert!(json.get("app_capture").is_none());
    }

    #[test]
    fn test_plan_without_pins_serializes_as_before() {
        let plan = plan(&lists(&["a.example"], &[]), Mode::Off, TunnelState::Up);
        let json = serde_json::to_value(&plan).unwrap();

        assert!(json.get("pins").is_none());
        assert!(json.get("app_capture").is_none());
        assert_eq!(json["entries"][0]["rule"]["domain_suffix"], "a.example");
        assert_eq!(json["entries"][0]["list"], "always");
    }

    const SECOND_HUB: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 20);

    fn hubs_plan(lists: &RuleLists, mode: Mode, pins: &[ServicePin]) -> RouterPlan {
        RouterPlan::new(RouterInput {
            lists,
            mode,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: Some(EXIT),
            others_up: &[],
            hub_addresses: &[SECOND_HUB, SERVER, SECOND_HUB],
            pins,
            apps_capture_all: false,
        })
    }

    #[test]
    fn test_every_connected_hub_stays_out_of_a_full_capture_once() {
        let plan = hubs_plan(&RuleLists::new(), Mode::Full, &[]);

        assert_eq!(
            plan.excluded_routes,
            ["198.51.100.20/32", "203.0.113.10/32"]
        );
        assert_eq!(plan.unmatched, VPN);
    }

    #[test]
    fn test_only_the_hubs_an_always_network_covers_are_kept_out_of_it() {
        let lists = lists(&["198.51.100.0/24", "198.51.100.20"], &[]);

        let plan = hubs_plan(&lists, Mode::Off, &[]);

        assert_eq!(plan.tun_routes, ["198.51.100.0/24"]);
        assert_eq!(plan.excluded_routes, ["198.51.100.20/32"]);
    }

    #[test]
    fn test_a_pin_on_any_hubs_address_is_dropped() {
        let on_hub = ServicePin {
            address: SECOND_HUB,
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
        };
        let kept = pin(1, Protocol::Tcp, 22);

        let plan = hubs_plan(&RuleLists::new(), Mode::Off, &[on_hub, kept]);

        assert_eq!(plan.pins, [kept]);
    }

    #[test]
    fn test_without_an_exit_profile_nothing_goes_through_the_vpn() {
        let lists = lists(&["example.com"], &[]);
        let plan = RouterPlan::new(RouterInput {
            lists: &lists,
            mode: Mode::Full,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: None,
            others_up: &[],
            hub_addresses: &[],
            pins: &[],
            apps_capture_all: false,
        });

        assert_eq!(plan.entries[0].route, Route::Direct);
        assert_eq!(plan.unmatched, Route::Refuse);
        assert_eq!(plan.excluded_routes, Vec::<String>::new());
    }

    #[test]
    fn test_a_vpn_route_serializes_with_its_profile() {
        let json = serde_json::to_value(VPN).unwrap();

        assert_eq!(json["vpn"], EXIT.to_text());
        assert_eq!(VPN.to_string(), "vpn");
    }
}

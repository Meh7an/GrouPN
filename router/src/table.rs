//! What decides each flow, and the live flows a new plan may move.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
};

use overlay_core::{
    AppMatcher, Matcher, PlanEntry, PlanMatch, Policy, Route, RouterPlan, ServicePin, TunnelState,
};
use shared::{AppId, AppPlatform, Protocol, RuleListKind};
use tokio::sync::oneshot;

use crate::lock;

/// Stands for any public address, where a query's route is asked by name alone.
const PUBLIC: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// One plan's rules, ready for lookups.
#[derive(Debug)]
pub struct Table {
    policy: Policy,
    up: bool,
    /// Whether the TUN takes all traffic, which the mode alone does not say.
    captures_all: bool,
    matcher: Matcher,
    /// The application rules; they decide after the pins and before `matcher`.
    apps: AppMatcher,
    entries: Vec<PlanEntry>,
    /// The plan's pinned services; they decide before every rule.
    pins: Vec<ServicePin>,
    /// The pinned addresses, where any flow but a pin's own is refused.
    pinned_addresses: Vec<Ipv4Addr>,
}

/// What a flow is, as rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub protocol: Protocol,
    pub destination: SocketAddrV4,
    /// The flow's name, from FakeIP or sniffing.
    pub domain: Option<String>,
    /// Whether the destination is a FakeIP, standing for the name alone.
    pub fake: bool,
    /// The application the flow came from; `None` while it is not known.
    pub owner: Option<AppId>,
}

impl Table {
    /// The plan's rules, with applications compared as this OS compares them.
    pub fn new(plan: &RouterPlan) -> Self {
        Self::for_platform(plan, AppPlatform::current())
    }

    /// The plan's rules, with applications compared as `platform` compares them.
    pub fn for_platform(plan: &RouterPlan, platform: AppPlatform) -> Self {
        let mut pins = Vec::new();
        let mut pinned_addresses = Vec::new();
        for entry in &plan.entries {
            match &entry.matches {
                PlanMatch::Pin(pin) => pins.push(*pin),
                PlanMatch::Address { address } => pinned_addresses.push(*address),
                PlanMatch::List { .. } => {}
            }
        }
        Self {
            policy: plan.policy(),
            up: plan.tunnel == TunnelState::Up,
            captures_all: plan.captures_all(),
            matcher: plan.matcher(),
            apps: plan.app_matcher(platform),
            entries: plan.entries.clone(),
            pins,
            pinned_addresses,
        }
    }

    /// Whether `target` is exactly a pinned service, which the router serves before anything
    /// else, port 53 included.
    pub fn is_pinned(&self, protocol: Protocol, target: SocketAddr) -> bool {
        let SocketAddr::V4(target) = target else {
            return false;
        };
        self.pins.iter().any(|pin| {
            pin.address == *target.ip()
                && pin.protocol == protocol
                && pin.port.get() == target.port()
        })
    }

    /// Whether `address` is a pinned one: its flows are pinned or refused, never ruled by name.
    pub fn is_pinned_address(&self, address: Ipv4Addr) -> bool {
        self.pinned_addresses.contains(&address)
    }

    /// Whether the TUN takes all internet traffic: in the profiles that route it, and while an
    /// *always* application rule needs the router to see every flow.
    pub fn captures_all(&self) -> bool {
        self.captures_all
    }

    /// The name to decide a flow by, of an owner and the other names it is known by: the one that
    /// has an application rule, else `owner`.
    pub fn claim<'a>(&self, owner: &'a AppId, aliases: &'a [AppId]) -> &'a AppId {
        self.apps
            .claim(std::iter::once(owner).chain(aliases))
            .unwrap_or(owner)
    }

    /// Whether any application has a rule, so that a flow's owner is worth finding.
    pub fn has_app_rules(&self) -> bool {
        !self.apps.is_empty()
    }

    pub fn is_up(&self) -> bool {
        self.up
    }

    /// The list a name is on.
    pub fn list(&self, name: &str) -> Option<RuleListKind> {
        self.matcher.domain(name)
    }

    /// The flow's list: its application's, else its name's, else its address's. A flow whose
    /// owner is not known has no application rule.
    fn verdict(&self, subject: &Subject) -> Option<RuleListKind> {
        let by_app = subject.owner.as_ref().and_then(|app| self.apps.list(app));
        let by_name = || subject.domain.as_deref().and_then(|name| self.list(name));
        by_app.or_else(by_name).or_else(|| {
            (!subject.fake)
                .then(|| self.matcher.ip(*subject.destination.ip()))
                .flatten()
        })
    }

    pub fn route(&self, subject: &Subject) -> Route {
        self.route_when(subject, self.up)
    }

    /// The flow's route with the tunnel up or down, whatever the plan says.
    pub fn route_when(&self, subject: &Subject, up: bool) -> Route {
        let address = *subject.destination.ip();
        if !subject.fake && self.is_pinned_address(address) {
            return if self.is_pinned(subject.protocol, subject.destination.into()) {
                Route::Pinned
            } else {
                Route::Refuse
            };
        }
        self.policy.route(self.verdict(subject), address, up)
    }

    /// Where a query for a name on `list` goes.
    pub fn query_route(&self, list: Option<RuleListKind>, up: bool) -> Route {
        self.policy.route(list, PUBLIC, up)
    }

    /// Whether `other` decides by the same mode and rules, so only the tunnel's state differs.
    fn same_rules(&self, other: &Self) -> bool {
        self.policy.mode == other.policy.mode
            && self.policy.when_down == other.policy.when_down
            && self.policy.exit == other.policy.exit
            && self.captures_all == other.captures_all
            && self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(a, b)| a.matches == b.matches)
    }
}

#[derive(Debug)]
struct Live {
    subject: Subject,
    route: Route,
    /// Ends the flow when dropped.
    _end: oneshot::Sender<()>,
}

#[derive(Debug, Default)]
struct Inner {
    /// `None` until the first plan.
    table: Option<Arc<Table>>,
    /// Whether flows are taken: only while a TUN is open.
    open: bool,
    next: u64,
    live: HashMap<u64, Live>,
}

/// The current table and the flows decided by it, changed together so none slips between.
#[derive(Debug, Default)]
pub struct Flows {
    inner: Mutex<Inner>,
}

/// A live flow, taken off the list when dropped.
#[derive(Debug)]
pub struct Flow {
    flows: Arc<Flows>,
    id: u64,
    pub table: Arc<Table>,
    pub subject: Subject,
    pub route: Route,
}

/// Ends when a new plan moves the flow or the TUN closes.
pub type Ended = oneshot::Receiver<()>;

impl Flows {
    pub fn table(&self) -> Option<Arc<Table>> {
        lock(&self.inner).table.clone()
    }

    /// Decides a flow; `None` while no TUN is open.
    pub fn start(self: &Arc<Self>, subject: Subject) -> Option<(Flow, Ended)> {
        let mut inner = lock(&self.inner);
        let table = inner.table.clone().filter(|_| inner.open)?;
        let route = table.route(&subject);
        let (end, ended) = oneshot::channel();
        let id = inner.next;
        inner.next += 1;
        inner.live.insert(
            id,
            Live {
                subject: subject.clone(),
                route,
                _end: end,
            },
        );
        let flow = Flow {
            flows: Arc::clone(self),
            id,
            table,
            subject,
            route,
        };
        Some((flow, ended))
    }

    /// Switches to `table` for new flows. Live flows end only when a change of mode or rules
    /// moves them; a tunnel that goes up or down moves none.
    pub fn switch(&self, table: Table) {
        let mut inner = lock(&self.inner);
        let moved = inner
            .table
            .as_ref()
            .is_some_and(|old| !old.same_rules(&table));
        if moved {
            inner
                .live
                .retain(|_, live| table.route(&live.subject) == live.route);
        }
        inner.table = Some(Arc::new(table));
    }

    pub fn open(&self) {
        lock(&self.inner).open = true;
    }

    /// Ends every flow and takes no more.
    pub fn close(&self) {
        let mut inner = lock(&self.inner);
        inner.open = false;
        inner.live.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        lock(&self.inner).live.len()
    }
}

impl Flow {
    /// Routes the flow as if the tunnel were down, after its dial failed.
    pub fn fall_back(&mut self) {
        self.route = self.table.route_when(&self.subject, false);
        if let Some(live) = lock(&self.flows.inner).live.get_mut(&self.id) {
            live.route = self.route;
        }
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        lock(&self.flows.inner).live.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use overlay_core::{Mode, RouterInput, WhenDown};
    use shared::{DomainMatch, RoutingRule, RuleLists};

    use super::*;
    use crate::fake::PROFILE;

    const VPN: Route = Route::Vpn(PROFILE);

    fn table(always: &[&str], never: &[&str], mode: Mode, tunnel: TunnelState) -> Table {
        pinned_table(always, never, mode, tunnel, &[])
    }

    fn pinned_table(
        always: &[&str],
        never: &[&str],
        mode: Mode,
        tunnel: TunnelState,
        pins: &[ServicePin],
    ) -> Table {
        platform_table(
            always,
            never,
            mode,
            tunnel,
            pins,
            (AppPlatform::current(), false),
        )
    }

    /// A table whose rules may be application rules (`app:...`), compared as `platform`
    /// compares them; `capture` is the plan's `apps_capture_all`.
    fn platform_table(
        always: &[&str],
        never: &[&str],
        mode: Mode,
        tunnel: TunnelState,
        pins: &[ServicePin],
        (platform, capture): (AppPlatform, bool),
    ) -> Table {
        let mut lists = RuleLists::new();
        for (kind, entries) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for entry in entries {
                let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
                lists.add(kind, rule).unwrap();
            }
        }
        Table::for_platform(
            &RouterPlan::new(RouterInput {
                lists: &lists,
                mode,
                tunnel,
                when_down: WhenDown::Wait,
                exit: Some(PROFILE),
                hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
                pins,
                apps_capture_all: capture,
            }),
            platform,
        )
    }

    fn pin(protocol: Protocol, port: u16) -> ServicePin {
        ServicePin {
            address: Ipv4Addr::new(10, 66, 0, 1),
            protocol,
            port: NonZeroU16::new(port).unwrap(),
        }
    }

    fn subject(address: [u8; 4], domain: Option<&str>, fake: bool) -> Subject {
        Subject {
            protocol: Protocol::Tcp,
            destination: SocketAddrV4::new(address.into(), 443),
            domain: domain.map(str::to_owned),
            fake,
            owner: None,
        }
    }

    fn owned_by(subject: Subject, owner: Option<&str>) -> Subject {
        Subject {
            owner: owner.map(|id| id.parse().unwrap()),
            ..subject
        }
    }

    fn opened(table: Table) -> Arc<Flows> {
        let flows = Arc::new(Flows::default());
        flows.switch(table);
        flows.open();
        flows
    }

    fn is_ended(ended: &mut Ended) -> bool {
        ended.try_recv() == Err(oneshot::error::TryRecvError::Closed)
    }

    #[test]
    fn test_route_name_decides_before_address_and_fake_addresses_never_do() {
        let table = table(
            &["a.example", "198.18.0.0/16", "198.51.100.0/24"],
            &["b.example"],
            Mode::Off,
            TunnelState::Up,
        );

        let route = |subject: &Subject| table.route(subject);
        assert_eq!(
            route(&subject([198, 51, 100, 1], Some("b.example"), false)),
            Route::Direct
        );
        assert_eq!(
            route(&subject([198, 51, 100, 1], Some("c.example"), false)),
            VPN
        );
        assert_eq!(
            route(&subject([198, 18, 0, 1], Some("a.example"), true)),
            VPN
        );
        assert_eq!(
            route(&subject([198, 18, 0, 2], Some("c.example"), true)),
            Route::Direct
        );
    }

    const LINUX_CAPTURING: (AppPlatform, bool) = (AppPlatform::Linux, true);

    /// An application rule on each list, and a name on each list too.
    fn app_table(mode: Mode, tunnel: TunnelState) -> Table {
        platform_table(
            &["app:/apps/always", "always.example"],
            &["app:/apps/never", "never.example"],
            mode,
            tunnel,
            &[],
            LINUX_CAPTURING,
        )
    }

    fn app_flow(owner: Option<&str>, domain: Option<&str>) -> Subject {
        owned_by(subject([203, 0, 113, 7], domain, false), owner)
    }

    #[test]
    fn test_claim_names_the_owner_by_the_alias_that_has_a_rule() {
        let table = app_table(Mode::Off, TunnelState::Up);
        let owner: AppId = "/other/Some.app".parse().unwrap();
        let known = ["x.y.z".parse().unwrap(), "/apps/always".parse().unwrap()];

        assert_eq!(table.claim(&owner, &known).as_str(), "/apps/always");
        assert_eq!(table.claim(&owner, &known[..1]), &owner);
        assert_eq!(table.claim(&owner, &[]), &owner);
        let never: AppId = "/apps/never".parse().unwrap();
        assert_eq!(table.claim(&never, &known).as_str(), "/apps/never");
    }

    #[test]
    fn test_route_always_app_goes_through_the_vpn_in_every_mode() {
        for mode in Mode::ALL {
            let table = app_table(mode, TunnelState::Up);

            let route = table.route(&app_flow(Some("/apps/always"), None));

            assert_eq!(route, VPN, "{mode:?}");
        }
    }

    #[test]
    fn test_route_never_app_stays_direct_in_every_mode() {
        for mode in Mode::ALL {
            let table = app_table(mode, TunnelState::Up);

            let route = table.route(&app_flow(Some("/apps/never"), None));

            assert_eq!(route, Route::Direct, "{mode:?}");
        }
    }

    #[test]
    fn test_route_unknown_owner_and_other_apps_follow_the_rest_in_every_mode() {
        for mode in Mode::ALL {
            let table = app_table(mode, TunnelState::Up);
            let rest = if mode.captures_all() {
                VPN
            } else {
                Route::Direct
            };

            for owner in [None, Some("/apps/other")] {
                let plain = table.route(&app_flow(owner, None));
                let always = table.route(&app_flow(owner, Some("always.example")));
                let never = table.route(&app_flow(owner, Some("never.example")));

                assert_eq!(plain, rest, "{mode:?} {owner:?}");
                assert_eq!(always, VPN, "{mode:?} {owner:?}");
                assert_eq!(never, Route::Direct, "{mode:?} {owner:?}");
            }
        }
    }

    #[test]
    fn test_route_app_rule_beats_a_domain_rule_that_disagrees() {
        for mode in Mode::ALL {
            let table = app_table(mode, TunnelState::Up);

            let never_app = app_flow(Some("/apps/never"), Some("always.example"));
            let always_app = app_flow(Some("/apps/always"), Some("never.example"));

            assert_eq!(table.route(&never_app), Route::Direct, "{mode:?}");
            assert_eq!(table.route(&always_app), VPN, "{mode:?}");
        }
    }

    #[test]
    fn test_route_app_rule_beats_an_address_rule_that_disagrees() {
        for mode in Mode::ALL {
            let table = platform_table(
                &["app:/apps/always", "198.51.100.0/24"],
                &["app:/apps/never", "203.0.113.0/24"],
                mode,
                TunnelState::Up,
                &[],
                LINUX_CAPTURING,
            );
            let to = |address, owner| owned_by(subject(address, None, false), Some(owner));

            assert_eq!(
                table.route(&to([198, 51, 100, 7], "/apps/never")),
                Route::Direct,
                "{mode:?}"
            );
            assert_eq!(
                table.route(&to([203, 0, 113, 7], "/apps/always")),
                VPN,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn test_route_app_rule_decides_for_a_fake_address_by_its_name_too() {
        let table = app_table(Mode::Off, TunnelState::Up);

        let never_app = owned_by(
            subject([198, 18, 0, 1], Some("always.example"), true),
            Some("/apps/never"),
        );
        let always_app = owned_by(
            subject([198, 18, 0, 2], Some("never.example"), true),
            Some("/apps/always"),
        );

        assert_eq!(table.route(&never_app), Route::Direct);
        assert_eq!(table.route(&always_app), VPN);
    }

    #[test]
    fn test_route_pin_overrides_an_app_rule_in_every_mode() {
        let pins = [pin(Protocol::Tcp, 443)];
        for mode in Mode::ALL {
            let table = platform_table(
                &["app:/apps/always"],
                &["app:/apps/never"],
                mode,
                TunnelState::Up,
                &pins,
                LINUX_CAPTURING,
            );
            for owner in ["/apps/always", "/apps/never"] {
                let tcp = owned_by(subject([10, 66, 0, 1], None, false), Some(owner));
                let port = Subject {
                    destination: SocketAddrV4::new(Ipv4Addr::new(10, 66, 0, 1), 80),
                    ..tcp.clone()
                };

                assert_eq!(table.route(&tcp), Route::Pinned, "{mode:?} {owner}");
                assert_eq!(table.route(&port), Route::Refuse, "{mode:?} {owner}");
            }
        }
    }

    #[test]
    fn test_route_app_rules_fail_open_while_the_tunnel_is_down() {
        for mode in Mode::ALL {
            let table = app_table(mode, TunnelState::Down);

            let always = table.route(&app_flow(Some("/apps/always"), None));
            let never = table.route(&app_flow(Some("/apps/never"), None));
            let unknown = table.route(&app_flow(None, None));

            assert_eq!(always, Route::Direct, "{mode:?}");
            assert_eq!(never, Route::Direct, "{mode:?}");
            let waits = if mode.captures_all() {
                Route::Refuse
            } else {
                Route::Direct
            };
            assert_eq!(unknown, waits, "{mode:?}");
        }
    }

    #[test]
    fn test_route_app_rules_decide_by_the_platforms_comparison() {
        let windows = platform_table(
            &[r"app:C:\Apps\Foo.exe"],
            &[],
            Mode::Off,
            TunnelState::Up,
            &[],
            (AppPlatform::Windows, true),
        );
        let linux = platform_table(
            &[r"app:C:\Apps\Foo.exe"],
            &[],
            Mode::Off,
            TunnelState::Up,
            &[],
            LINUX_CAPTURING,
        );
        let flow = app_flow(Some("c:/apps/FOO.EXE"), None);

        assert_eq!(windows.route(&flow), VPN);
        assert_eq!(linux.route(&flow), Route::Direct);
    }

    #[test]
    fn test_captures_all_follows_the_mode_or_an_always_app_rule_the_platform_needs() {
        for mode in Mode::ALL {
            let with = |always: &[&str], capture| {
                platform_table(
                    always,
                    &[],
                    mode,
                    TunnelState::Up,
                    &[],
                    (AppPlatform::Windows, capture),
                )
                .captures_all()
            };

            assert!(with(&["app:/a"], true), "{mode:?}");
            assert_eq!(with(&["app:/a"], false), mode.captures_all(), "{mode:?}");
            assert_eq!(with(&["a.example"], true), mode.captures_all(), "{mode:?}");
        }
        assert!(app_table(Mode::Off, TunnelState::Up).has_app_rules());
        assert!(!table(&["a.example"], &[], Mode::Off, TunnelState::Up).has_app_rules());
    }

    #[test]
    fn test_switch_on_a_new_app_rule_ends_the_flows_it_moves() {
        let flows = opened(table(&[], &[], Mode::Off, TunnelState::Up));
        let owned = app_flow(Some("/apps/never"), None);
        let (_flow, mut ended) = flows.start(owned.clone()).unwrap();

        flows.switch(platform_table(
            &[],
            &["app:/apps/never"],
            Mode::Full,
            TunnelState::Up,
            &[],
            LINUX_CAPTURING,
        ));

        assert!(
            !is_ended(&mut ended),
            "its route is direct before and after"
        );
        let (_other, mut moved) = flows.start(app_flow(Some("/apps/x"), None)).unwrap();
        flows.switch(platform_table(
            &[],
            &["app:/apps/never", "app:/apps/x"],
            Mode::Full,
            TunnelState::Up,
            &[],
            LINUX_CAPTURING,
        ));
        assert!(
            is_ended(&mut moved),
            "the flow was through the VPN and went direct"
        );
        assert_eq!(flows.table().unwrap().route(&owned), Route::Direct);
    }

    #[test]
    fn test_switch_on_tunnel_state_alone_ends_nothing() {
        let flows = opened(table(&["a.example"], &[], Mode::Full, TunnelState::Up));
        let (flow, mut ended) = flows
            .start(subject([198, 18, 0, 1], Some("a.example"), true))
            .unwrap();
        assert_eq!(flow.route, VPN);

        flows.switch(table(&["a.example"], &[], Mode::Full, TunnelState::Down));

        assert!(!is_ended(&mut ended));
        let (after, _) = flows
            .start(subject([198, 18, 0, 1], Some("a.example"), true))
            .unwrap();
        assert_eq!(after.route, Route::Direct);
    }

    #[test]
    fn test_switch_on_rules_ends_only_flows_it_moves() {
        let flows = opened(table(&["a.example"], &[], Mode::Full, TunnelState::Up));
        let mut moved = flows
            .start(subject([203, 0, 113, 7], Some("b.example"), false))
            .unwrap();
        let mut kept = flows
            .start(subject([198, 18, 0, 1], Some("a.example"), true))
            .unwrap();

        flows.switch(table(
            &["a.example"],
            &["b.example"],
            Mode::Full,
            TunnelState::Up,
        ));

        assert!(is_ended(&mut moved.1));
        assert!(!is_ended(&mut kept.1));
        drop((moved, kept));
        assert_eq!(flows.len(), 0);
    }

    #[test]
    fn test_fall_back_follows_the_rules_of_a_down_tunnel() {
        let flows = opened(table(&["a.example"], &[], Mode::Full, TunnelState::Up));
        let (mut always, _ended) = flows
            .start(subject([198, 18, 0, 1], Some("a.example"), true))
            .unwrap();
        let (mut other, _ended) = flows.start(subject([203, 0, 113, 7], None, false)).unwrap();

        always.fall_back();
        other.fall_back();

        assert_eq!((always.route, other.route), (Route::Direct, Route::Refuse));
    }

    #[test]
    fn test_route_pin_decides_before_the_rules_and_refuses_its_other_flows() {
        let pins = [pin(Protocol::Tcp, 443)];
        for mode in Mode::ALL {
            for tunnel in [TunnelState::Up, TunnelState::Down] {
                let table = pinned_table(&["10.66.0.0/16"], &["10.66.0.1"], mode, tunnel, &pins);

                let tcp = subject([10, 66, 0, 1], None, false);
                let udp = Subject {
                    protocol: Protocol::Udp,
                    ..tcp.clone()
                };
                let port = Subject {
                    destination: SocketAddrV4::new(Ipv4Addr::new(10, 66, 0, 1), 80),
                    ..tcp.clone()
                };
                assert_eq!(table.route(&tcp), Route::Pinned, "{mode:?} {tunnel:?}");
                assert_eq!(table.route(&udp), Route::Refuse);
                assert_eq!(table.route(&port), Route::Refuse);
                let named = Subject {
                    domain: Some("a.example".to_owned()),
                    ..port
                };
                assert_eq!(table.route(&named), Route::Refuse);
                let other = subject([10, 66, 0, 2], None, false);
                assert_ne!(table.route(&other), Route::Pinned);
                assert_ne!(table.route(&other), Route::Refuse);
            }
        }
    }

    #[test]
    fn test_pin_stays_pinned_after_a_failed_dial_falls_back() {
        let flows = opened(pinned_table(
            &[],
            &[],
            Mode::Internet,
            TunnelState::Up,
            &[pin(Protocol::Tcp, 443)],
        ));
        let (mut flow, _ended) = flows.start(subject([10, 66, 0, 1], None, false)).unwrap();

        flow.fall_back();

        assert_eq!(flow.route, Route::Pinned);
    }

    #[test]
    fn test_is_pinned_matches_address_protocol_and_port_only() {
        let table = pinned_table(
            &[],
            &[],
            Mode::Off,
            TunnelState::Up,
            &[pin(Protocol::Udp, 53)],
        );
        let address = Ipv4Addr::new(10, 66, 0, 1);

        assert!(table.is_pinned(Protocol::Udp, (address, 53).into()));
        assert!(!table.is_pinned(Protocol::Tcp, (address, 53).into()));
        assert!(!table.is_pinned(Protocol::Udp, (address, 54).into()));
        assert!(!table.is_pinned(Protocol::Udp, (Ipv4Addr::new(10, 66, 0, 2), 53).into()));
        assert!(!table.is_pinned(Protocol::Udp, "[::1]:53".parse().unwrap()));
        assert!(table.is_pinned_address(address));
        assert!(!table.is_pinned_address(Ipv4Addr::new(10, 66, 0, 2)));
    }

    #[test]
    fn test_switch_ends_the_flows_of_a_pin_that_goes() {
        let pinned = [pin(Protocol::Tcp, 443)];
        let flows = opened(pinned_table(&[], &[], Mode::Off, TunnelState::Up, &pinned));
        let (_flow, mut ended) = flows.start(subject([10, 66, 0, 1], None, false)).unwrap();

        flows.switch(pinned_table(&[], &[], Mode::Off, TunnelState::Up, &pinned));
        assert!(!is_ended(&mut ended));
        flows.switch(table(&[], &[], Mode::Off, TunnelState::Up));

        assert!(is_ended(&mut ended));
    }

    #[test]
    fn test_close_ends_every_flow_and_takes_no_more() {
        let flows = opened(table(&[], &[], Mode::Full, TunnelState::Up));
        let (_flow, mut ended) = flows.start(subject([203, 0, 113, 7], None, false)).unwrap();

        flows.close();

        assert!(is_ended(&mut ended));
        assert!(
            flows
                .start(subject([203, 0, 113, 7], None, false))
                .is_none()
        );
    }
}

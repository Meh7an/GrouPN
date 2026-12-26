//! What decides each flow, and the live flows a new plan may move.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
};

use overlay_core::{
    AppMatcher, Matcher, PlanEntry, PlanMatch, Policy, Route, RouterPlan, ServicePin, TunnelState,
    Verdict, is_private,
};
use shared::{AppId, AppPlatform, ProfileId, Protocol, RuleListKind};
use tokio::sync::{oneshot, watch};

use crate::{app_paths::Excepted, lock};

/// Stands for any public address, where a query's route is asked by name alone.
const PUBLIC: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// One plan's rules, ready for lookups.
#[derive(Debug)]
pub struct Table {
    policy: Policy,
    /// The profiles whose exits carry traffic, the selected one among them.
    up: Vec<ProfileId>,
    /// Whether the TUN takes all traffic, which the mode alone does not say.
    captures_all: bool,
    matcher: Matcher,
    /// The application rules; they decide after the pins and before `matcher`.
    apps: AppMatcher,
    /// The applications with an adapter exception, which decides no route.
    excepted: Excepted,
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
    /// That application as its adapter exception names it, when the exception is for this flow:
    /// one to the internet, since a private address may be on one network only.
    pub exception: Option<AppId>,
}

/// What a flow's owner is known as to the rules, and to the adapter exceptions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Owner {
    pub app: Option<AppId>,
    pub exception: Option<AppId>,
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
        let selected = plan.exit.filter(|_| plan.tunnel == TunnelState::Up);
        Self {
            policy: plan.policy(),
            up: selected
                .into_iter()
                .chain(plan.others_up.iter().copied())
                .collect(),
            captures_all: plan.captures_all(),
            matcher: plan.matcher(),
            apps: plan.app_matcher(platform),
            excepted: Excepted::new(platform, &plan.excepted),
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
    /// *always* application or port rule needs the router to see every flow.
    pub fn captures_all(&self) -> bool {
        self.captures_all
    }

    /// The names to decide a flow by, of an owner and the other names it is known by: the one that
    /// has an application rule, else `owner`; and the one that has an adapter exception, if any.
    pub fn claim(&self, owner: &AppId, aliases: &[AppId]) -> Owner {
        let names = || std::iter::once(owner).chain(aliases);
        Owner {
            app: Some(self.apps.claim(names()).unwrap_or(owner).clone()),
            exception: self.excepted.find(names()).cloned(),
        }
    }

    /// Whether any application has a rule or an adapter exception, so that a flow's owner is
    /// worth finding.
    pub fn names_apps(&self) -> bool {
        !self.apps.is_empty() || !self.excepted.is_empty()
    }

    /// The profiles whose exits carry traffic.
    pub fn up(&self) -> &[ProfileId] {
        &self.up
    }

    /// The list a name is on.
    pub fn list(&self, name: &str) -> Option<RuleListKind> {
        self.matcher.domain(name)
    }

    /// What each rule the flow matches says, in the order that decides: its application's, then
    /// its name's, then its address's, then its port's. A flow whose owner is not known has no
    /// application rule, and one to a private address no port rule.
    fn verdicts(&self, subject: &Subject) -> Vec<Verdict> {
        let address = *subject.destination.ip();
        let mut verdicts: Vec<Verdict> = subject
            .owner
            .as_ref()
            .and_then(|app| self.apps.verdict(app))
            .into_iter()
            .collect();
        if let Some(name) = &subject.domain {
            verdicts.extend(self.matcher.domain_verdicts(name));
        }
        if !subject.fake {
            verdicts.extend(self.matcher.ip_verdicts(address));
        }
        if subject.fake || !is_private(address) {
            let port = subject.destination.port();
            verdicts.extend(self.matcher.port_verdicts(subject.protocol, port));
        }
        verdicts
    }

    pub fn route(&self, subject: &Subject) -> Route {
        self.route_without(subject, &[])
    }

    /// The flow's route with the exits of `failed` down, whatever the plan says.
    pub fn route_without(&self, subject: &Subject, failed: &[ProfileId]) -> Route {
        let address = *subject.destination.ip();
        if !subject.fake && self.is_pinned_address(address) {
            return if self.is_pinned(subject.protocol, subject.destination.into()) {
                Route::Pinned
            } else {
                Route::Refuse
            };
        }
        self.policy
            .route(self.verdicts(subject), address, |profile| {
                self.carries(profile, failed)
            })
    }

    /// Where a query for `name` goes with the exits of `failed` down.
    pub fn query_route(&self, name: &str, failed: &[ProfileId]) -> Route {
        self.policy
            .route(self.matcher.domain_verdicts(name), PUBLIC, |profile| {
                self.carries(profile, failed)
            })
    }

    fn carries(&self, profile: ProfileId, failed: &[ProfileId]) -> bool {
        self.up.contains(&profile) && !failed.contains(&profile)
    }

    /// Whether `other` decides by the same mode and rules, so only the exits' state differs.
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
    /// The preferred adapter the flow left by; `None` for one on the device-wide path.
    adapter: Option<u32>,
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
    /// The adapters that can carry traffic, by interface index; changed only under `inner`.
    ready: watch::Sender<Vec<u32>>,
}

/// A live flow, taken off the list when dropped.
#[derive(Debug)]
pub struct Flow {
    flows: Arc<Flows>,
    id: u64,
    pub table: Arc<Table>,
    pub subject: Subject,
    pub route: Route,
    /// The profiles whose exits failed to dial the flow.
    failed: Vec<ProfileId>,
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
                adapter: None,
                _end: end,
            },
        );
        let flow = Flow {
            flows: Arc::clone(self),
            id,
            table,
            subject,
            route,
            failed: Vec::new(),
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

    /// Notes which adapters can carry traffic now, and ends the flows that left by one that no
    /// longer can. A flow on the device-wide path is not touched.
    pub fn set_ready(&self, ready: Vec<u32>) {
        let mut inner = lock(&self.inner);
        inner
            .live
            .retain(|_, live| live.adapter.is_none_or(|adapter| ready.contains(&adapter)));
        self.ready.send_replace(ready);
    }

    /// Ends once `adapter` cannot carry traffic, so that a dial through it is given up at once.
    pub async fn lost(&self, adapter: u32) {
        let mut ready = self.ready.subscribe();
        // The sender lives as long as the flows, so the wait ends only this way.
        let _ = ready.wait_for(|ready| !ready.contains(&adapter)).await;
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
    /// Routes the flow as if the exit it was to take were down, after its dial failed. Each call
    /// leaves one more profile out, so a flow tries each profile at most once.
    pub fn fall_back(&mut self) {
        if let Route::Vpn(profile) = self.route {
            self.failed.push(profile);
        }
        self.route = self.table.route_without(&self.subject, &self.failed);
        if let Some(live) = lock(&self.flows.inner).live.get_mut(&self.id) {
            live.route = self.route;
        }
    }

    /// Notes that the flow left by `adapter`, one its application prefers, so that it ends when
    /// the adapter is lost. Returns whether the adapter can still carry it.
    pub fn leaves_by(&self, adapter: u32) -> bool {
        let mut inner = lock(&self.flows.inner);
        if !self.flows.ready.borrow().contains(&adapter) {
            return false;
        }
        match inner.live.get_mut(&self.id) {
            Some(live) => {
                live.adapter = Some(adapter);
                true
            }
            None => false,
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
                others_up: &[],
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
            exception: None,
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

        let claimed = |owner: &AppId, known: &[AppId]| {
            let claim = table.claim(owner, known);
            assert_eq!(claim.exception, None);
            claim.app.unwrap().to_string()
        };
        assert_eq!(claimed(&owner, &known), "/apps/always");
        assert_eq!(claimed(&owner, &known[..1]), owner.as_str());
        assert_eq!(claimed(&owner, &[]), owner.as_str());
        let never: AppId = "/apps/never".parse().unwrap();
        assert_eq!(claimed(&never, &known), "/apps/never");
    }

    #[test]
    fn test_claim_finds_a_rule_and_an_exception_under_two_names_of_one_application() {
        let mut lists = RuleLists::new();
        let rule = RoutingRule::parse("app:org.some", DomainMatch::Exact).unwrap();
        lists.add(RuleListKind::Never, rule).unwrap();
        let plan = RouterPlan::with_exceptions(
            RouterInput {
                lists: &lists,
                mode: Mode::Off,
                tunnel: TunnelState::Up,
                when_down: WhenDown::Wait,
                exit: Some(PROFILE),
                others_up: &[],
                hub_addresses: &[],
                pins: &[],
                apps_capture_all: true,
            },
            vec!["/Applications/Some.app".parse().unwrap()],
        );
        let table = Table::for_platform(&plan, AppPlatform::MacOs);
        let path: AppId = "/Applications/Some.app".parse().unwrap();
        let bundle: AppId = "org.some".parse().unwrap();

        assert!(table.names_apps());
        assert_eq!(
            table.claim(&path, std::slice::from_ref(&bundle)),
            Owner {
                app: Some(bundle),
                exception: Some(path),
            }
        );
    }

    #[test]
    fn test_losing_an_adapter_ends_only_the_flows_that_left_by_it() {
        let flows = opened(table(&[], &[], Mode::Off, TunnelState::Up));
        flows.set_ready(vec![2, 3]);
        let start = || flows.start(subject([203, 0, 113, 7], None, false)).unwrap();
        let (by_wifi, mut wifi_ended) = start();
        let (by_usb, mut usb_ended) = start();
        let (_plain, mut plain_ended) = start();
        assert!(by_wifi.leaves_by(3));
        assert!(by_usb.leaves_by(2));

        flows.set_ready(vec![2]);

        assert!(is_ended(&mut wifi_ended));
        assert!(!is_ended(&mut usb_ended));
        assert!(!is_ended(&mut plain_ended));
        assert!(!by_usb.leaves_by(3), "the adapter went while it was dialed");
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
        assert!(app_table(Mode::Off, TunnelState::Up).names_apps());
        assert!(!table(&["a.example"], &[], Mode::Off, TunnelState::Up).names_apps());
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

    const SECOND: ProfileId = ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([8; 32]));
    const THIRD: ProfileId = ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([9; 32]));

    /// A table whose *always* rules may name a profile, with those of `others_up` up beside the
    /// selected one.
    fn profile_table(
        always: &[(&str, Option<ProfileId>)],
        never: &[&str],
        mode: Mode,
        others_up: &[ProfileId],
    ) -> Table {
        let mut lists = RuleLists::new();
        for &(entry, via) in always {
            let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
            lists.add(RuleListKind::Always, rule.clone()).unwrap();
            assert!(lists.set_via(&rule, via));
        }
        for entry in never {
            let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
            lists.add(RuleListKind::Never, rule).unwrap();
        }
        Table::for_platform(
            &RouterPlan::new(RouterInput {
                lists: &lists,
                mode,
                tunnel: TunnelState::Up,
                when_down: WhenDown::Wait,
                exit: Some(PROFILE),
                others_up,
                hub_addresses: &[],
                pins: &[],
                apps_capture_all: true,
            }),
            AppPlatform::Linux,
        )
    }

    /// Rules of each kind that all match [`matched`], in the order that decides.
    const KINDS: [&str; 5] = [
        "app:/apps/a",
        "www.a.example",
        "a.example",
        "203.0.113.0/24",
        "tcp/443",
    ];

    fn matched() -> Subject {
        app_flow(Some("/apps/a"), Some("www.a.example"))
    }

    #[test]
    fn test_route_the_earlier_kind_decides_for_every_pair_of_kinds() {
        for mode in Mode::ALL {
            for (at, first) in KINDS.into_iter().enumerate() {
                for &later in &KINDS[at + 1..] {
                    let to_second = [(first, Some(SECOND)), (later, Some(THIRD))];
                    let both = profile_table(&to_second, &[], mode, &[SECOND, THIRD]);
                    let never_later =
                        profile_table(&[(first, Some(SECOND))], &[later], mode, &[SECOND]);
                    let never_first =
                        profile_table(&[(later, Some(THIRD))], &[first], mode, &[THIRD]);

                    let case = format!("{mode:?} {first} {later}");
                    let second = Route::Vpn(SECOND);
                    assert_eq!(both.route(&matched()), second, "{case}");
                    assert_eq!(never_later.route(&matched()), second, "{case}");
                    assert_eq!(never_first.route(&matched()), Route::Direct, "{case}");
                }
            }
        }
    }

    #[test]
    fn test_route_a_rule_whose_profile_is_down_leaves_the_flow_to_the_later_kind() {
        for mode in Mode::ALL {
            for (at, first) in KINDS.into_iter().enumerate() {
                let alone = profile_table(&[(first, Some(SECOND))], &[], mode, &[]);
                let rest = if mode.captures_all() {
                    VPN
                } else {
                    Route::Direct
                };
                assert_eq!(alone.route(&matched()), rest, "{mode:?} {first}");

                for &later in &KINDS[at + 1..] {
                    let named = (first, Some(SECOND));
                    let global = profile_table(&[named, (later, None)], &[], mode, &[]);
                    let third = profile_table(&[named, (later, Some(THIRD))], &[], mode, &[THIRD]);
                    let never = profile_table(&[named], &[later], mode, &[]);

                    let case = format!("{mode:?} {first} {later}");
                    assert_eq!(global.route(&matched()), VPN, "{case}");
                    assert_eq!(third.route(&matched()), Route::Vpn(THIRD), "{case}");
                    assert_eq!(never.route(&matched()), Route::Direct, "{case}");
                }
            }
        }
    }

    #[test]
    fn test_route_a_port_rule_is_for_public_and_fake_addresses_of_its_protocol() {
        let table = table(&["tcp/443"], &[], Mode::Off, TunnelState::Up);
        let udp = Subject {
            protocol: Protocol::Udp,
            ..subject([203, 0, 113, 7], None, false)
        };

        assert_eq!(table.route(&subject([203, 0, 113, 7], None, false)), VPN);
        let fake = subject([198, 18, 0, 1], Some("a.example"), true);
        assert_eq!(table.route(&fake), VPN);
        for private in [[192, 168, 1, 7], [10, 0, 0, 7], [127, 0, 0, 1]] {
            let flow = subject(private, None, false);
            assert_eq!(table.route(&flow), Route::Direct, "{private:?}");
        }
        assert_eq!(table.route(&udp), Route::Direct);
    }

    #[test]
    fn test_fall_back_tries_the_next_profile_and_each_only_once() {
        let rules = [
            ("app:/apps/a", Some(SECOND)),
            ("a.example", Some(THIRD)),
            ("203.0.113.0/24", Some(SECOND)),
            ("tcp/443", None),
        ];
        let flows = opened(profile_table(&rules, &[], Mode::Off, &[SECOND, THIRD]));
        let (mut flow, _ended) = flows.start(matched()).unwrap();

        let mut routes = vec![flow.route];
        while matches!(flow.route, Route::Vpn(_)) {
            flow.fall_back();
            routes.push(flow.route);
        }

        assert_eq!(
            routes,
            [Route::Vpn(SECOND), Route::Vpn(THIRD), VPN, Route::Direct]
        );
    }

    #[test]
    fn test_query_route_follows_the_names_rules_and_leaves_failed_profiles_out() {
        let rules = [("www.a.example", Some(SECOND)), ("a.example", None)];
        let table = profile_table(&rules, &[], Mode::Off, &[SECOND]);

        let route = |failed: &[ProfileId]| table.query_route("www.a.example", failed);

        assert_eq!(route(&[]), Route::Vpn(SECOND));
        assert_eq!(route(&[SECOND]), VPN);
        assert_eq!(route(&[SECOND, PROFILE]), Route::Direct);
        assert_eq!(table.query_route("b.example", &[]), Route::Direct);
    }

    #[test]
    fn test_switch_on_a_rules_new_profile_ends_its_flows_and_on_an_exits_state_none() {
        let through =
            |via, up: &[ProfileId]| profile_table(&[("a.example", Some(via))], &[], Mode::Off, up);
        let flows = opened(through(SECOND, &[SECOND, THIRD]));
        let named = subject([198, 18, 0, 1], Some("a.example"), true);
        let (_flow, mut ended) = flows.start(named).unwrap();

        flows.switch(through(SECOND, &[THIRD]));
        assert!(!is_ended(&mut ended));
        flows.switch(through(THIRD, &[SECOND, THIRD]));

        assert!(is_ended(&mut ended));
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

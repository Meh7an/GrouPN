//! What decides each flow, and the live flows a new plan may move.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
};

use overlay_core::{
    Matcher, PlanEntry, PlanMatch, Policy, Route, RouterPlan, ServicePin, TunnelState,
};
use shared::{Protocol, RuleListKind};
use tokio::sync::oneshot;

use crate::lock;

/// Stands for any public address, where a query's route is asked by name alone.
const PUBLIC: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// One plan's rules, ready for lookups.
#[derive(Debug)]
pub struct Table {
    policy: Policy,
    up: bool,
    matcher: Matcher,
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
}

impl Table {
    pub fn new(plan: &RouterPlan) -> Self {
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
            matcher: plan.matcher(),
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

    /// Whether the TUN takes all internet traffic.
    pub fn captures_all(&self) -> bool {
        self.policy.mode.captures_all()
    }

    pub fn is_up(&self) -> bool {
        self.up
    }

    /// The list a name is on.
    pub fn list(&self, name: &str) -> Option<RuleListKind> {
        self.matcher.domain(name)
    }

    /// The flow's list: its name's, else its address's.
    fn verdict(&self, subject: &Subject) -> Option<RuleListKind> {
        let by_name = subject.domain.as_deref().and_then(|name| self.list(name));
        by_name.or_else(|| {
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
        let mut lists = RuleLists::new();
        for (kind, entries) in [(RuleListKind::Always, always), (RuleListKind::Never, never)] {
            for entry in entries {
                let rule = RoutingRule::parse(entry, DomainMatch::WithSubdomains).unwrap();
                lists.add(kind, rule).unwrap();
            }
        }
        Table::new(&RouterPlan::new(RouterInput {
            lists: &lists,
            mode,
            tunnel,
            when_down: WhenDown::Wait,
            server_address: Ipv4Addr::new(203, 0, 113, 10),
            pins,
        }))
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
            Route::Vpn
        );
        assert_eq!(
            route(&subject([198, 18, 0, 1], Some("a.example"), true)),
            Route::Vpn
        );
        assert_eq!(
            route(&subject([198, 18, 0, 2], Some("c.example"), true)),
            Route::Direct
        );
    }

    #[test]
    fn test_switch_on_tunnel_state_alone_ends_nothing() {
        let flows = opened(table(&["a.example"], &[], Mode::Full, TunnelState::Up));
        let (flow, mut ended) = flows
            .start(subject([198, 18, 0, 1], Some("a.example"), true))
            .unwrap();
        assert_eq!(flow.route, Route::Vpn);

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

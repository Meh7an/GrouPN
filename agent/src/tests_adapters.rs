//! What the agent does with the adapter failover's decisions, on fakes: the sockets it binds, the
//! probes it runs and the timers it keeps. The clock is paused, so the tests step through
//! minutes at once.

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU16,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use router::{AppFailure, PathLink, PhysicalPath, Toward};
use shared::{
    AdapterEnforcement, AdapterException, AdapterExceptions, AdapterKind, AdapterRule,
    AdapterRuleEntry, AdapterRules, AdapterSkip, AgentStatus, ConnectionState, Exit, ExitFailure,
    Profile, RuleLists, Selection,
};
use tokio::time::{Instant, sleep, timeout};

use crate::{
    Agent, AgentHandle, Parts, Resumed, Settings,
    adapters::{
        Adapter, current_enforcement,
        testing::{FakeSource, adapter, indexed, wired},
    },
    fake::{
        FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, path_over, sample_profile,
    },
    parts::Signal,
    pins::Known,
    resume::Left,
};

const WAIT: Duration = Duration::from_secs(30);
const ETH0: u32 = 2;
const WLAN0: u32 = 3;
const TAILSCALE0: u32 = 9;

fn eth0() -> Adapter {
    indexed(wired("eth0", 100), ETH0)
}

fn wlan0() -> Adapter {
    indexed(wired("wlan0", 600), WLAN0)
}

fn tailscale0() -> Adapter {
    Adapter {
        ipv4: vec![Ipv4Addr::new(100, 100, 7, 1)],
        metric: Some(1),
        ..indexed(adapter("tailscale0", AdapterKind::Tunnel), TAILSCALE0)
    }
}

fn rules(entries: &[(&str, AdapterRule)]) -> AdapterRules {
    let mut rules = AdapterRules::new();
    for (name, rule) in entries {
        rules.set(AdapterRuleEntry::new(name.parse().unwrap(), *rule, None));
    }
    rules
}

fn prefer(number: u16) -> AdapterRule {
    AdapterRule::Prefer {
        priority: NonZeroU16::new(number).unwrap(),
    }
}

/// The adapter the status says the tunnel leaves from.
fn carrier(status: &AgentStatus) -> Option<String> {
    status
        .adapters
        .iter()
        .find(|adapter| adapter.carries_tunnel)
        .map(|adapter| adapter.name.clone())
}

fn carried_by(name: &'static str) -> impl Fn(&AgentStatus) -> bool {
    move |status| carrier(status).as_deref() == Some(name)
}

struct Lab {
    handle: AgentHandle,
    transport: Arc<FakeTransport>,
    router: Arc<FakeRouter>,
    tunnel: Arc<FakeTunnel>,
    source: FakeSource,
}

impl Lab {
    /// An agent that reads `adapters` and has a profile imported; it is not connected yet.
    fn start(adapters: Vec<Adapter>) -> Self {
        Self::with(Self::settings(), adapters)
    }

    fn settings() -> Settings {
        Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            adapter_enforcement: AdapterEnforcement::Exact,
            ..Settings::default()
        }
    }

    fn with(settings: Settings, adapters: Vec<Adapter>) -> Self {
        let transport = Arc::new(FakeTransport::default());
        let router = Arc::new(FakeRouter::default());
        router.set_physical(path_over("eth0", [192, 168, 1, 1]));
        let tunnel = Arc::new(FakeTunnel::default());
        let parts = Parts {
            transport: Arc::clone(&transport),
            router: Arc::clone(&router),
            tunnel: Arc::clone(&tunnel),
            probe: Arc::new(FakeProbe::default()),
            clock: FakeClock::default(),
        };
        let source = FakeSource::new(adapters);
        let (agent, handle) = Agent::new(parts, settings);
        tokio::spawn(agent.with_adapter_source(source.clone()).run());
        Self {
            handle,
            transport,
            router,
            tunnel,
            source,
        }
    }

    /// Reads the adapters, imports a full-tunnel profile and connects.
    async fn connected(adapters: Vec<Adapter>) -> Self {
        let lab = Self::started(adapters).await;
        lab.handle.connect(None).await.unwrap();
        lab.until(is_connected).await;
        lab
    }

    /// As [`start`](Self::start), with the adapters read and the profile imported.
    async fn started(adapters: Vec<Adapter>) -> Self {
        let lab = Self::start(adapters);
        let selection = Selection {
            profile: Profile::Full,
            exit: Exit::Reality,
        };
        lab.handle
            .import(sample_profile(), selection)
            .await
            .unwrap();
        lab.signal(Signal::AdaptersChanged).await;
        lab.until(|status| carrier(status).is_some()).await;
        lab
    }

    fn status(&self) -> AgentStatus {
        self.handle.status().borrow().clone()
    }

    async fn until(&self, check: impl FnMut(&AgentStatus) -> bool) -> AgentStatus {
        let mut status = self.handle.status();
        timeout(WAIT, status.wait_for(check))
            .await
            .expect("the status changed in time")
            .expect("the agent is running")
            .clone()
    }

    async fn signal(&self, signal: Signal) {
        self.handle.signals().send(signal).await.unwrap();
    }

    async fn set_rules(&self, entries: &[(&str, AdapterRule)]) {
        self.handle.set_adapter_rules(rules(entries)).await.unwrap();
    }

    /// Changes the machine's adapters and tells the agent, as the kernel's notices do.
    async fn machine_has(&self, adapters: Vec<Adapter>) {
        self.source.set(adapters);
        self.signal(Signal::AdaptersChanged).await;
    }
}

fn is_connected(status: &AgentStatus) -> bool {
    matches!(status.connection, ConnectionState::Connected { .. })
}

#[test]
fn test_the_enforcement_the_status_reports_is_the_os_constant_unless_set() {
    assert_eq!(
        Settings::default().adapter_enforcement,
        current_enforcement()
    );
    assert_eq!(
        current_enforcement(),
        if cfg!(any(target_os = "linux", windows)) {
            AdapterEnforcement::Exact
        } else if cfg!(target_os = "macos") {
            AdapterEnforcement::BestEffort
        } else {
            AdapterEnforcement::NotYet
        }
    );
}

#[tokio::test(start_paused = true)]
async fn test_the_status_reports_how_far_adapter_rules_are_enforced() {
    let lab = Lab::start(vec![eth0()]);

    assert_eq!(lab.status().adapter_enforcement, AdapterEnforcement::Exact);

    let parts = Parts {
        transport: Arc::new(FakeTransport::default()),
        router: Arc::new(FakeRouter::default()),
        tunnel: Arc::new(FakeTunnel::default()),
        probe: Arc::new(FakeProbe::default()),
        clock: FakeClock::default(),
    };
    let (agent, handle) = Agent::new(parts, Settings::default());
    let agent = agent.with_adapter_enforcement(AdapterEnforcement::BestEffort);
    assert_eq!(
        handle.status().borrow().adapter_enforcement,
        AdapterEnforcement::BestEffort
    );
    drop(agent);
}

#[tokio::test(start_paused = true)]
async fn test_the_lan_addresses_follow_the_machine_and_the_never_rules() {
    let lab = Lab::started(vec![eth0(), tailscale0()]).await;
    let mut lans = lab.handle.lans();
    assert_eq!(*lans.borrow_and_update(), eth0().lans);

    let moved = Adapter {
        lans: vec!["10.1.2.3/24".parse().unwrap()],
        ..eth0()
    };
    lab.machine_has(vec![moved.clone()]).await;
    timeout(WAIT, lans.wait_for(|now| *now == moved.lans))
        .await
        .expect("the new address was not told")
        .unwrap();

    lab.set_rules(&[("eth0", AdapterRule::Never)]).await;
    assert!(lans.borrow().is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_with_no_adapter_source_nothing_is_ever_bound() {
    let transport = Arc::new(FakeTransport::default());
    let router = Arc::new(FakeRouter::default());
    router.set_physical(path_over("eth0", [192, 168, 1, 1]));
    let parts = Parts {
        transport: Arc::clone(&transport),
        router: Arc::clone(&router),
        tunnel: Arc::new(FakeTunnel::default()),
        probe: Arc::new(FakeProbe::default()),
        clock: FakeClock::default(),
    };
    let settings = Settings {
        frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        ..Settings::default()
    };
    let (agent, handle) = Agent::new(parts, settings);
    tokio::spawn(agent.run());
    let selection = Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };
    handle.import(sample_profile(), selection).await.unwrap();
    handle.connect(None).await.unwrap();

    sleep(Duration::from_secs(60)).await;

    assert!(transport.binds().is_empty());
    assert!(router.adapters().is_empty());
    assert!(transport.probes().is_empty());
    assert_eq!(transport.connected_on(), [None]);
    assert!(transport.streams_on().iter().all(Option::is_none));
}

#[tokio::test(start_paused = true)]
async fn test_a_carrier_the_os_routes_by_leaves_every_socket_unbound_as_before() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    assert_eq!(carrier(&lab.status()).as_deref(), Some("eth0"));

    sleep(Duration::from_secs(60)).await;

    assert!(
        lab.transport.binds().is_empty(),
        "{:?}",
        lab.transport.binds()
    );
    assert!(lab.router.adapters().is_empty());
    assert_eq!(lab.transport.connected_on(), [None], "no redial either");
    assert!(lab.transport.streams_on().iter().all(Option::is_none));
    assert_eq!(lab.tunnel.nudges(), 0);
    let probes = lab.transport.probes();
    assert!(probes.len() >= 10, "the carrier is probed every 5 s");
    assert!(probes.iter().all(|&(_, index)| index == ETH0));
}

#[tokio::test(start_paused = true)]
async fn test_a_single_automatic_adapter_is_the_os_default_and_stays_unbound() {
    let lab = Lab::connected(vec![eth0()]).await;

    sleep(Duration::from_secs(30)).await;

    assert!(lab.transport.binds().is_empty());
    assert!(lab.router.adapters().is_empty());
    assert_eq!(lab.transport.connected_on(), [None]);
}

#[tokio::test(start_paused = true)]
async fn test_a_single_adapter_is_never_probed_and_a_failed_dial_asks_one_check() {
    let lab = Lab::connected(vec![eth0()]).await;
    sleep(Duration::from_secs(60)).await;
    assert!(lab.transport.probes().is_empty());

    lab.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
    sleep(Duration::from_secs(10)).await;

    assert!(lab.transport.probes().is_empty());
    assert_eq!(lab.transport.checks(), [Exit::Reality]);
    assert!(lab.transport.binds().is_empty());
    assert!(is_connected(&lab.status()));
}

#[tokio::test(start_paused = true)]
async fn test_a_rule_that_chooses_another_adapter_binds_all_three_socket_kinds_together() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(11)).await;
    let disconnects = lab.transport.disconnects();

    lab.set_rules(&[("wlan0", prefer(1))]).await;
    lab.until(carried_by("wlan0")).await;
    sleep(Duration::from_secs(1)).await;

    assert_eq!(lab.transport.bound(), Some(WLAN0), "the outer socket");
    assert_eq!(lab.router.adapter(), Some(WLAN0), "the direct sockets");
    assert_eq!(
        lab.transport.connected_on().last(),
        Some(&Some(WLAN0)),
        "the dial to the hub"
    );
    assert_eq!(
        lab.transport.streams_on().last(),
        Some(&Some(WLAN0)),
        "wgframe's new stream"
    );
    assert!(lab.transport.probes().contains(&(Exit::Reality, WLAN0)));
    assert!(lab.transport.disconnects() > disconnects, "the old streams");
    assert_eq!(
        lab.tunnel.nudges(),
        1,
        "the hub is sent one datagram through WireGuard after the new stream"
    );
}

const FIREFOX: &str = "/usr/bin/firefox";

/// Firefox preferring `adapters`.
fn exceptions(adapters: &[&str]) -> AdapterExceptions {
    let mut exceptions = AdapterExceptions::new();
    let adapters = adapters.iter().map(|name| name.parse().unwrap());
    exceptions.set(AdapterException::new(FIREFOX.parse().unwrap(), adapters).unwrap());
    exceptions
}

/// The adapters the router was last told Firefox tries.
fn firefox_tries(lab: &Lab) -> Vec<u32> {
    let paths = lab.router.app_paths().pop().expect("paths were given");
    let app = FIREFOX.parse().unwrap();
    paths
        .apps
        .into_iter()
        .find(|(named, _)| *named == app)
        .map(|(_, adapters)| adapters)
        .unwrap_or_default()
}

#[tokio::test(start_paused = true)]
async fn test_an_exception_reaches_the_router_off_and_connected_and_moves_no_other_socket() {
    let lab = Lab::started(vec![eth0(), wlan0()]).await;

    lab.handle
        .set_adapter_exceptions(exceptions(&["wlan0"]))
        .await
        .unwrap();

    assert_eq!(firefox_tries(&lab), [WLAN0]);
    assert_eq!(
        lab.router.last_plan().excepted,
        [FIREFOX.parse().unwrap()],
        "the plan lets the router see the application while off"
    );
    let status = lab.status();
    assert_eq!(
        status.adapter_exceptions[0].in_use,
        Some("wlan0".parse().unwrap())
    );
    lab.handle.connect(None).await.unwrap();
    lab.until(is_connected).await;
    assert_eq!(firefox_tries(&lab), [WLAN0]);
    assert!(lab.transport.binds().is_empty(), "the tunnel stays on eth0");
    assert!(lab.router.adapters().is_empty());
}

#[tokio::test(start_paused = true)]
async fn test_a_preferred_adapter_that_goes_is_dropped_at_once_and_comes_back_after_the_hold() {
    let lab = Lab::started(vec![eth0(), wlan0()]).await;
    let preferring = exceptions(&["wlan0"]);
    lab.handle.set_adapter_exceptions(preferring).await.unwrap();
    let mut lost = wlan0();
    lost.up = false;

    lab.source.set(vec![eth0(), lost]);
    lab.signal(Signal::AdaptersChanged).await;
    let status = lab
        .until(|status| status.adapter_exceptions[0].in_use.is_none())
        .await;
    assert!(firefox_tries(&lab).is_empty());
    assert_eq!(lab.router.app_paths().pop().unwrap().ready, [ETH0]);
    assert_eq!(
        status.adapter_exceptions[0].adapters[0].skipped,
        Some(AdapterSkip::LinkDown)
    );

    lab.source.set(vec![eth0(), wlan0()]);
    let back = Instant::now();
    lab.signal(Signal::AdaptersChanged).await;
    lab.until(|status| status.adapter_exceptions[0].in_use.is_some())
        .await;
    assert!(back.elapsed() >= Duration::from_secs(10), "held while off");
    assert_eq!(firefox_tries(&lab), [WLAN0]);
}

#[tokio::test(start_paused = true)]
async fn test_an_adapter_the_router_passes_over_shows_in_the_status() {
    let lab = Lab::started(vec![eth0(), wlan0()]).await;
    let preferring = exceptions(&["wlan0"]);
    lab.handle.set_adapter_exceptions(preferring).await.unwrap();

    lab.router.fail_app_paths(vec![AppFailure {
        app: FIREFOX.parse().unwrap(),
        adapter: WLAN0,
        toward: Toward::Direct,
    }]);
    lab.signal(Signal::AppPathsChanged).await;

    let status = lab
        .until(|status| status.adapter_exceptions[0].in_use.is_none())
        .await;
    assert_eq!(
        status.adapter_exceptions[0].adapters[0].skipped,
        Some(AdapterSkip::Failing)
    );
}

#[tokio::test(start_paused = true)]
async fn test_exceptions_the_router_refuses_leave_the_previous_ones() {
    let lab = Lab::started(vec![eth0(), wlan0()]).await;
    let previous = exceptions(&["wlan0"]);
    lab.handle.set_adapter_exceptions(previous).await.unwrap();

    lab.router.refuse_plans(Some("nft is not installed"));
    let refused = lab.handle.set_adapter_exceptions(exceptions(&["eth0"]));

    assert!(refused.await.is_err());
    assert_eq!(firefox_tries(&lab), [WLAN0]);
}

#[tokio::test(start_paused = true)]
async fn test_an_agent_that_binds_no_adapter_only_stores_the_exceptions() {
    let settings = Settings {
        adapter_enforcement: AdapterEnforcement::NotYet,
        ..Lab::settings()
    };
    let lab = Lab::with(settings, vec![eth0(), wlan0()]);
    let selection = Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };
    lab.handle
        .import(sample_profile(), selection)
        .await
        .unwrap();

    lab.handle
        .set_adapter_exceptions(exceptions(&["wlan0"]))
        .await
        .unwrap();

    assert!(lab.router.last_plan().excepted.is_empty());
    assert_eq!(lab.status().adapter_exceptions.len(), 1);
    assert_eq!(lab.status().active_exceptions(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_a_never_rule_on_the_carrier_moves_every_socket_at_once_with_no_probe() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    let connects = lab.transport.connects().len();
    let probes = lab.transport.probes().len();

    lab.set_rules(&[("eth0", AdapterRule::Never)]).await;

    assert_eq!(lab.transport.bound(), Some(WLAN0));
    assert_eq!(lab.router.adapter(), Some(WLAN0));
    assert_eq!(lab.transport.connects().len(), connects + 1);
    assert_eq!(lab.transport.probes().len(), probes);
    assert_eq!(carrier(&lab.status()).as_deref(), Some("wlan0"));
}

#[tokio::test(start_paused = true)]
async fn test_taking_a_rule_away_while_connected_moves_the_sockets_back() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    lab.set_rules(&[("eth0", AdapterRule::Never)]).await;
    assert_eq!(lab.transport.bound(), Some(WLAN0));
    sleep(Duration::from_secs(11)).await;

    lab.set_rules(&[]).await;
    lab.until(carried_by("eth0")).await;

    assert_eq!(lab.transport.bound(), None, "eth0 is the OS default again");
    assert_eq!(lab.router.adapter(), None);
}

#[tokio::test(start_paused = true)]
async fn test_a_failed_probe_moves_every_socket_off_the_dead_path_within_one_probe_interval() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(7)).await;

    lab.transport.kill_path(ETH0, true);
    let killed = Instant::now();
    lab.until(carried_by("wlan0")).await;

    assert!(
        killed.elapsed() <= Duration::from_secs(5),
        "{:?}",
        killed.elapsed()
    );
    sleep(Duration::from_secs(1)).await;
    assert_eq!(lab.transport.bound(), Some(WLAN0));
    assert_eq!(lab.router.adapter(), Some(WLAN0));
    assert_eq!(lab.transport.streams_on().last(), Some(&Some(WLAN0)));
    let status = lab.status();
    let eth0 = status
        .adapters
        .iter()
        .find(|adapter| adapter.name == "eth0")
        .unwrap();
    assert_eq!(eth0.skipped, Some(AdapterSkip::Failing));
    assert_eq!(lab.tunnel.nudges(), 1);
}

#[tokio::test(start_paused = true)]
async fn test_a_failed_exit_dial_probes_the_carrier_at_once_instead_of_at_its_next_turn() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(7)).await;
    let probes = lab.transport.probes().len();

    lab.transport.kill_path(ETH0, true);
    let failed = Instant::now();
    lab.signal(Signal::ExitFailed(ExitFailure::Timeout)).await;
    lab.until(carried_by("wlan0")).await;

    assert!(
        failed.elapsed() < Duration::from_secs(1),
        "the next probe was due 3 s later: {:?}",
        failed.elapsed()
    );
    assert_eq!(lab.transport.probes()[probes].1, ETH0);
    assert_eq!(lab.transport.bound(), Some(WLAN0));
}

#[tokio::test(start_paused = true)]
async fn test_a_link_going_down_moves_the_sockets_without_waiting_for_a_probe() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(7)).await;
    let probes = lab.transport.probes().len();
    let moved = Instant::now();

    lab.machine_has(vec![wlan0()]).await;
    lab.until(carried_by("wlan0")).await;

    assert!(
        moved.elapsed() < Duration::from_secs(1),
        "{:?}",
        moved.elapsed()
    );
    assert_eq!(lab.transport.probes().len(), probes);
    assert_eq!(
        lab.transport.bound(),
        None,
        "wlan0 is now the adapter the OS routes by"
    );
    assert_eq!(lab.transport.connected_on().len(), 2, "one redial");
}

#[tokio::test(start_paused = true)]
async fn test_a_better_adapter_that_returns_waits_ten_seconds_and_a_probe_before_the_tunnel_moves()
{
    let lab = Lab::connected(vec![wlan0()]).await;
    lab.machine_has(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(1)).await;
    assert_eq!(
        lab.transport.bound(),
        Some(WLAN0),
        "the OS now routes by eth0, and the tunnel stays on wlan0 until eth0 is trusted"
    );
    assert_eq!(carrier(&lab.status()).as_deref(), Some("wlan0"));

    sleep(Duration::from_secs(8)).await;

    assert_eq!(carrier(&lab.status()).as_deref(), Some("wlan0"));
    assert!(
        !lab.transport
            .probes()
            .iter()
            .any(|&(_, index)| index == ETH0),
        "no probe of eth0 before its ten seconds"
    );

    sleep(Duration::from_secs(2)).await;
    lab.until(carried_by("eth0")).await;

    assert!(lab.transport.probes().contains(&(Exit::Reality, ETH0)));
    assert_eq!(lab.transport.bound(), None, "eth0 is what the OS routes by");
    assert_eq!(lab.router.adapter(), None);
}

#[tokio::test(start_paused = true)]
async fn test_a_returning_adapter_whose_probe_fails_does_not_take_the_tunnel() {
    let lab = Lab::connected(vec![wlan0()]).await;
    lab.transport.kill_path(ETH0, true);
    lab.machine_has(vec![eth0(), wlan0()]).await;

    sleep(Duration::from_secs(12)).await;

    assert_eq!(carrier(&lab.status()).as_deref(), Some("wlan0"));
    assert_eq!(lab.transport.bound(), Some(WLAN0));
    assert!(lab.transport.probes().contains(&(Exit::Reality, ETH0)));
}

#[tokio::test(start_paused = true)]
async fn test_a_tunnel_that_holds_the_default_route_is_never_bound_and_the_sockets_leave_by_the_wire()
 {
    let lab = Lab::connected(vec![tailscale0(), eth0()]).await;

    sleep(Duration::from_secs(20)).await;

    let status = lab.status();
    assert_eq!(carrier(&status).as_deref(), Some("eth0"));
    let tailscale = status
        .adapters
        .iter()
        .find(|adapter| adapter.name == "tailscale0")
        .unwrap();
    assert_eq!(tailscale.skipped, Some(AdapterSkip::Tailscale));
    assert_eq!(lab.transport.bound(), Some(ETH0));
    assert_eq!(lab.router.adapter(), Some(ETH0));
    assert!(!lab.transport.binds().contains(&Some(TAILSCALE0)));
    assert!(
        lab.transport
            .probes()
            .iter()
            .all(|&(_, index)| index != TAILSCALE0)
    );
}

#[tokio::test(start_paused = true)]
async fn test_a_priority_rule_cannot_make_the_agent_bind_to_its_own_tunnel() {
    let router_tun = Adapter {
        ipv4: vec![Ipv4Addr::new(198, 19, 0, 1)],
        metric: Some(1),
        ..indexed(adapter("groupn-router", AdapterKind::Tunnel), 10)
    };
    let wireguard = Adapter {
        ipv4: vec![Ipv4Addr::new(10, 66, 0, 21)],
        metric: Some(1),
        ..indexed(adapter("groupn", AdapterKind::Tunnel), 11)
    };
    let lab = Lab::connected(vec![eth0(), router_tun, wireguard]).await;

    lab.set_rules(&[("groupn-router", prefer(1)), ("groupn", prefer(1))])
        .await;
    sleep(Duration::from_secs(30)).await;

    assert_eq!(carrier(&lab.status()).as_deref(), Some("eth0"));
    for binds in [lab.transport.binds(), lab.router.adapters()] {
        assert!(
            binds.iter().flatten().all(|&index| index == ETH0),
            "{binds:?}"
        );
    }
    assert!(
        lab.transport
            .probes()
            .iter()
            .all(|&(_, index)| index == ETH0)
    );
    let skips: Vec<Option<AdapterSkip>> = lab
        .status()
        .adapters
        .iter()
        .filter(|adapter| adapter.name.starts_with("groupn"))
        .map(|adapter| adapter.skipped)
        .collect();
    assert_eq!(skips, [Some(AdapterSkip::GroupnTunnel); 2]);
}

#[tokio::test(start_paused = true)]
async fn test_a_rule_set_while_off_binds_the_sockets_the_next_connect_uses() {
    let lab = Lab::started(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(11)).await;

    lab.set_rules(&[("wlan0", prefer(1))]).await;

    assert_eq!(lab.transport.bound(), Some(WLAN0));
    assert_eq!(lab.router.adapter(), Some(WLAN0));
    assert!(lab.transport.connects().is_empty(), "nothing was dialed");
    lab.handle.connect(None).await.unwrap();
    assert_eq!(lab.transport.connected_on(), [Some(WLAN0)]);
}

#[tokio::test(start_paused = true)]
async fn test_disconnecting_stops_the_probes_and_the_timers() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(12)).await;
    let probes = lab.transport.probes().len();
    assert!(probes >= 2, "the carrier is probed while connected");

    lab.handle.disconnect().await.unwrap();
    let connects = lab.transport.connects().len();
    sleep(Duration::from_secs(120)).await;

    assert_eq!(lab.transport.probes().len(), probes);
    assert_eq!(lab.transport.connects().len(), connects);
    assert_eq!(carrier(&lab.status()).as_deref(), Some("eth0"));
}

#[tokio::test(start_paused = true)]
async fn test_a_probe_still_out_when_the_agent_disconnects_gives_no_verdict_on_its_adapter() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    lab.transport.slow_probes(Duration::from_secs(3));
    sleep(Duration::from_secs(6)).await;
    let asked = lab.transport.probes().len();
    assert_eq!(asked, 1, "a probe is out and has not answered yet");

    lab.handle.disconnect().await.unwrap();
    sleep(Duration::from_secs(120)).await;
    assert_eq!(lab.transport.probes().len(), asked, "nothing is probed off");
    lab.handle.connect(None).await.unwrap();
    sleep(Duration::from_secs(2)).await;

    let status = lab.status();
    assert_eq!(carrier(&status).as_deref(), Some("eth0"));
    let eth0 = status
        .adapters
        .iter()
        .find(|adapter| adapter.name == "eth0")
        .unwrap();
    assert_eq!(
        eth0.skipped, None,
        "the probe that was stopped must not count as a failed one when the exit is held again"
    );
}

#[tokio::test(start_paused = true)]
async fn test_a_slow_probe_does_not_hold_up_a_command() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    lab.transport.slow_probes(Duration::from_secs(3));
    sleep(Duration::from_secs(6)).await;

    let started = Instant::now();
    lab.set_rules(&[("wlan0", AdapterRule::Never)]).await;

    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn test_a_network_change_replaces_the_stream_and_the_hub_is_nudged_once() {
    let lab = Lab::connected(vec![eth0()]).await;
    assert_eq!(lab.tunnel.nudges(), 0, "a first stream needs no nudge");

    lab.router.set_physical(path_over("en1", [10, 0, 0, 1]));
    lab.signal(Signal::NetworkChanged).await;
    sleep(Duration::from_secs(5)).await;

    assert_eq!(lab.tunnel.nudges(), 1);
}

fn path_on(link: &str, index: u32) -> PhysicalPath {
    PhysicalPath {
        v4: Some(PathLink {
            name: link.to_owned(),
            index,
            gateway: Some(Ipv4Addr::new(10, 0, 0, 1).into()),
        }),
        v6: None,
    }
}

/// eth0's link goes, the tunnel moves to wlan0, then the OS's own path follows a moment later.
async fn moved_to_wlan0_then_the_path_moves(link: &str, index: u32) -> (Lab, usize) {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    sleep(Duration::from_secs(7)).await;
    lab.machine_has(vec![wlan0()]).await;
    lab.until(carried_by("wlan0")).await;
    sleep(Duration::from_secs(1)).await;
    let streams = lab.transport.connected_on().len();

    lab.router.set_physical(path_on(link, index));
    lab.signal(Signal::NetworkChanged).await;
    sleep(Duration::from_secs(5)).await;
    (lab, streams)
}

#[tokio::test(start_paused = true)]
async fn test_a_path_change_to_where_the_failover_moved_the_stream_keeps_the_stream() {
    let (lab, streams) = moved_to_wlan0_then_the_path_moves("wlan0", WLAN0).await;

    assert_eq!(
        lab.transport.connected_on().len(),
        streams,
        "no second redial"
    );
    assert_eq!(lab.tunnel.nudges(), 1, "the move's nudge only");
    assert!(is_connected(&lab.status()));
}

#[tokio::test(start_paused = true)]
async fn test_a_path_change_to_another_adapter_still_redials() {
    let (lab, streams) = moved_to_wlan0_then_the_path_moves("en7", 7).await;

    assert_eq!(lab.transport.connected_on().len(), streams + 1);
}

#[tokio::test(start_paused = true)]
async fn test_a_tunnel_taken_over_from_the_run_before_is_nudged_once_its_stream_is_open() {
    let lab = Lab::start(vec![eth0()]);
    lab.tunnel.left_up.store(true, Ordering::Relaxed);
    let selection = Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    };

    lab.handle
        .resume(Resumed {
            profile: Some(sample_profile()),
            hub: None,
            others: Vec::new(),
            selection,
            rules: RuleLists::new(),
            adapter_rules: AdapterRules::new(),
            adapter_exceptions: AdapterExceptions::new(),
            connect: true,
            left: Left {
                tunnel: true,
                ..Left::default()
            },
            known: Known::default(),
            peers: BTreeMap::new(),
        })
        .await
        .unwrap();
    lab.handle.connect(None).await.unwrap();
    lab.until(is_connected).await;
    sleep(Duration::from_secs(1)).await;

    assert_eq!((lab.tunnel.adopts(), lab.tunnel.ups()), (1, 0));
    assert_eq!(lab.tunnel.nudges(), 1);
}

#[tokio::test(start_paused = true)]
async fn test_each_move_replaces_the_stream_and_the_hub_is_nudged_once_per_stream() {
    let lab = Lab::connected(vec![eth0(), wlan0()]).await;
    for _ in 0..3 {
        lab.set_rules(&[("eth0", AdapterRule::Never)]).await;
        lab.until(carried_by("wlan0")).await;
        sleep(Duration::from_secs(1)).await;
        lab.set_rules(&[("wlan0", AdapterRule::Never)]).await;
        lab.until(carried_by("eth0")).await;
        sleep(Duration::from_secs(1)).await;
    }

    assert_eq!(lab.tunnel.nudges(), 6);
}

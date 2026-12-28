//! Several hubs at once (v0.3 M2.1), through the service on fake parts: profiles imported beside
//! each other and connected together, each through its own exit and link; an overlay that
//! overlaps refused; one hub that drops while the other stays; a switch of the selected profile
//! that keeps both links; and a restart that hands both links over. Rules and service levels that
//! name a profile (v0.3 M2.2) follow: the exit a rule holds without a link, a rule skipped while
//! its exit is down, and one that waits for a removed profile.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use contract::{AgentError, v1};
use overlay_core::Mode;
use shared::{
    AccessLevel, AgentStatus, ClientProfile, ConnectionState, DomainMatch, Exit, ExitFailure,
    HubProfile, Profile, ProfileId, RoutingRule, RuleListKind, Selection, WgPublicKey,
    tunnel::Slot,
};
use tempfile::TempDir;
use tokio::{
    sync::watch,
    task::JoinHandle,
    time::{sleep, timeout},
};
use tonic::Request;
use v1::agent_server::Agent as _;

use crate::{
    Agent, AgentHandle, Parts, Settings,
    apps::AppRuleSupport,
    fake::{
        FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, path_over, sample_profile,
    },
    parts::{RoutePolicy, Signal},
    resume::{Left, Start},
    rpc::{AgentService, Fault},
    store::{Imported, Store},
};

const WAIT: Duration = Duration::from_secs(30);

const NOT_ENFORCED: AppRuleSupport = AppRuleSupport {
    platform: shared::AppPlatform::Linux,
    enforcement: shared::AppEnforcement::NotYet,
    needs_capture: false,
};

const FULL: Selection = Selection {
    profile: Profile::Full,
    exit: Exit::Reality,
};

const LAN: Selection = Selection {
    profile: Profile::Lan,
    exit: Exit::Reality,
};

/// The second hub: its own key and address, on 10.67.0.0/24.
fn oracle() -> ClientProfile {
    let mut profile = sample_profile();
    profile.overlay = "10.67.0.0/24".parse().unwrap();
    profile.lan_routes = vec![profile.overlay.network()];
    profile.server.address = Ipv4Addr::new(198, 51, 100, 20);
    profile.server.wg_public_key = WgPublicKey::from_bytes([7; 32]);
    profile.cdn = None;
    profile
}

/// A third hub on dehost's 10.66.0.0/24, as every 0.2.x hub is.
fn old_hub() -> ClientProfile {
    let mut profile = sample_profile();
    profile.server.address = Ipv4Addr::new(198, 51, 100, 30);
    profile.server.wg_public_key = WgPublicKey::from_bytes([9; 32]);
    profile.cdn = None;
    profile
}

fn id(profile: &ClientProfile) -> ProfileId {
    ProfileId::of(profile)
}

/// An agent behind its service on fake parts, with its state folder.
struct Lab {
    service: AgentService,
    handle: AgentHandle,
    transport: Arc<FakeTransport>,
    router: Arc<FakeRouter>,
    tunnel: Arc<FakeTunnel>,
    state: TempDir,
    running: JoinHandle<()>,
    _stop: watch::Sender<bool>,
}

impl Lab {
    async fn new() -> Self {
        Self::start(
            tempfile::tempdir().unwrap(),
            Left::default(),
            Arc::new(FakeTunnel::default()),
        )
        .await
    }

    /// Starts an agent on `state`, from what `left` says the run before handed over.
    async fn start(state: TempDir, left: Left, tunnel: Arc<FakeTunnel>) -> Self {
        Self::start_as(false, state, left, tunnel).await
    }

    async fn start_as(resting: bool, state: TempDir, left: Left, tunnel: Arc<FakeTunnel>) -> Self {
        let transport = Arc::new(FakeTransport::default());
        let router = Arc::new(FakeRouter::default());
        let parts = Parts {
            transport: Arc::clone(&transport),
            router: Arc::clone(&router),
            tunnel: Arc::clone(&tunnel),
            probe: Arc::new(FakeProbe::default()),
            clock: FakeClock::default(),
        };
        let settings = Settings {
            frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            apps: NOT_ENFORCED,
            resting,
            ..Settings::default()
        };
        let (agent, handle) = Agent::new(parts, settings);
        let running = tokio::spawn(agent.run());
        let (stop, stopping) = watch::channel(false);
        let start = Start {
            left,
            ..Start::default()
        };
        let service =
            AgentService::restore(handle.clone(), Store::in_dir(state.path()), stopping, start)
                .await
                .unwrap();
        Self {
            service,
            handle,
            transport,
            router,
            tunnel,
            state,
            running,
            _stop: stop,
        }
    }

    fn status(&self) -> AgentStatus {
        self.service.status().borrow().clone()
    }

    async fn until(&self, check: impl Fn(&AgentStatus) -> bool) -> AgentStatus {
        let mut status = self.service.status();
        let found = async {
            loop {
                let current = status.borrow_and_update().clone();
                if check(&current) {
                    return current;
                }
                if status.changed().await.is_err() {
                    panic!("the agent stopped");
                }
            }
        };
        timeout(WAIT, found)
            .await
            .unwrap_or_else(|_| panic!("the status did not come: {:#?}", self.status()))
    }

    fn saved(&self) -> crate::store::Saved {
        Store::in_dir(self.state.path()).load().unwrap()
    }

    /// dehost selected and connected in full, `oracle` beside it in lan, both connected.
    async fn two_hubs() -> Self {
        let lab = Self::new().await;
        lab.service
            .import_profile(sample_profile(), FULL, Some("dehost".parse().unwrap()))
            .await
            .unwrap();
        lab.service.connect_with(None).await.unwrap();
        let added = lab
            .service
            .import_profile(oracle(), LAN, Some("oracle".parse().unwrap()))
            .await
            .unwrap();
        assert_eq!(added, Imported::Added(id(&oracle())));
        lab.service.connect_profile("oracle").await.unwrap();
        lab.until(both_connected).await;
        lab
    }

    /// Two hubs of which only dehost is connected, with an *always* rule for `example.org`
    /// through `oracle`.
    async fn oracle_for_a_rule() -> Self {
        let lab = Self::two_hubs().await;
        lab.service.disconnect_profile("oracle").await.unwrap();
        lab.until(|status| status.profiles[1].connection == ConnectionState::Off)
            .await;
        lab.always_via("example.org", "oracle").await;
        lab
    }

    /// Adds an *always* rule for `value` through the profile `profile` names.
    async fn always_via(&self, value: &str, profile: &str) {
        let request = v1::AddRuleRequest {
            list: v1::RuleList::Always.into(),
            value: value.to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: Some(profile.to_owned()),
        };
        let answer = self.service.add_rule(Request::new(request)).await.unwrap();
        assert!(
            matches!(
                answer.get_ref().result,
                Some(v1::add_rule_response::Result::Rule(v1::RoutingRule {
                    profile: Some(_),
                    ..
                }))
            ),
            "{answer:?}"
        );
    }

    /// Changes the *always* rule for `old` into one for `new`, with `profile` as the request
    /// carries it.
    async fn change_always(&self, old: &str, new: &str, profile: Option<&str>) {
        let request = v1::UpdateRuleRequest {
            rule: Some(rule(old).into()),
            list: v1::RuleList::Always.into(),
            value: new.to_owned(),
            domain_match: v1::DomainMatch::WithSubdomains.into(),
            profile: profile.map(str::to_owned),
        };
        let answer = self
            .service
            .update_rule(Request::new(request))
            .await
            .unwrap();
        assert!(
            matches!(
                answer.get_ref().result,
                Some(v1::update_rule_response::Result::Rule(_))
            ),
            "{answer:?}"
        );
    }

    /// Sets this device's level for laptop-02's tcp/22 under `profile`.
    async fn level(
        &self,
        level: Option<AccessLevel>,
        profile: Option<&str>,
    ) -> v1::set_service_level_response::Result {
        let request = v1::SetServiceLevelRequest {
            peer: "laptop-02".to_owned(),
            transport: v1::Transport::Tcp.into(),
            port: 22,
            level: level.map(|level| v1::AccessLevel::from(level).into()),
            profile: profile.map(str::to_owned),
        };
        let answer = self
            .service
            .set_service_level(Request::new(request))
            .await
            .unwrap();
        answer.into_inner().result.unwrap()
    }

    /// Waits until the router's last plan has `up` as the other profiles whose exits carry
    /// traffic.
    async fn until_up(&self, up: &[ProfileId]) {
        let found = async {
            while self.router.last_plan().others_up != up {
                sleep(Duration::from_millis(100)).await;
            }
        };
        timeout(WAIT, found)
            .await
            .unwrap_or_else(|_| panic!("the plan did not come: {:?}", self.router.last_plan()));
    }

    /// Whether the router has an exit for the profile `id`.
    fn has_exit(&self, id: ProfileId) -> bool {
        self.router
            .exits()
            .iter()
            .any(|(profile, _)| *profile == id)
    }

    /// Stops the agent as a dropped service does, and waits until it has.
    async fn stop(self) -> (TempDir, Arc<FakeTunnel>) {
        let Self {
            service,
            handle,
            state,
            tunnel,
            running,
            ..
        } = self;
        drop(service);
        drop(handle);
        timeout(WAIT, running).await.unwrap().unwrap();
        (state, tunnel)
    }
}

fn connected(state: &ConnectionState) -> bool {
    matches!(state, ConnectionState::Connected { .. })
}

fn both_connected(status: &AgentStatus) -> bool {
    status.profiles.len() == 2
        && status
            .profiles
            .iter()
            .all(|profile| connected(&profile.connection))
}

fn second(slot: u8) -> Slot {
    Slot::new(slot).unwrap()
}

fn rule(value: &str) -> RoutingRule {
    RoutingRule::parse(value, DomainMatch::WithSubdomains).unwrap()
}

#[tokio::test]
async fn test_two_hubs_connect_together_each_through_its_own_exit_and_link() {
    let lab = Lab::two_hubs().await;

    let status = lab.status();
    let names: Vec<&str> = status.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["dehost", "oracle"]);
    assert!(status.profiles[0].selected && !status.profiles[1].selected);
    assert_eq!(status.profiles[1].slot, second(1));
    assert_eq!(status.profiles[1].address, Ipv4Addr::new(10, 67, 0, 22));
    assert!(
        connected(&status.connection),
        "the selected one is as before"
    );

    let fresh = lab.transport.fresh_ones();
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].connects(), [Exit::Reality]);
    let link = lab.tunnel.slot(second(1)).link().unwrap();
    assert_eq!(link.address, Ipv4Addr::new(10, 67, 0, 22));
    assert_eq!(link.peers[0].endpoint.port(), 51822);
    assert_eq!(lab.tunnel.slot(second(1)).routes(), Some(RoutePolicy::Full));
    assert_eq!(
        lab.tunnel.link().unwrap().address,
        Ipv4Addr::new(10, 66, 0, 22)
    );

    let exits: Vec<ProfileId> = lab.router.exits().iter().map(|(id, _)| *id).collect();
    assert_eq!(exits, [id(&sample_profile()), id(&oracle())]);
    let plan = lab.router.last_plan();
    assert_eq!(plan.exit, Some(id(&sample_profile())));
    for hub in ["198.51.100.10/32", "198.51.100.20/32"] {
        assert!(plan.excluded_routes.contains(&hub.to_owned()), "{plan:?}");
    }

    let saved = lab.saved();
    assert!(saved.connected);
    assert_eq!(saved.profiles.len(), 1);
    assert!(saved.profiles[0].connected);
}

#[tokio::test]
async fn test_a_profile_whose_overlay_overlaps_a_connected_one_is_refused() {
    let lab = Lab::two_hubs().await;
    lab.service
        .import_profile(old_hub(), LAN, Some("old".parse().unwrap()))
        .await
        .unwrap();

    let refused = lab.service.connect_profile("old").await;

    let Err(Fault::Refused(contract::Error::Agent(AgentError::ProfileConflict { detail }))) =
        refused
    else {
        panic!("{refused:?}");
    };
    assert_eq!(
        detail,
        "old's overlay 10.66.0.0/24 overlaps dehost's 10.66.0.0/24; disconnect dehost first"
    );
    assert!(!lab.saved().profiles[1].connected);
    assert_eq!(lab.transport.fresh_ones().len(), 1, "nothing was dialed");
}

#[tokio::test]
async fn test_an_unknown_profile_is_named_in_the_refusal() {
    let lab = Lab::two_hubs().await;

    let refused = lab.service.connect_profile("nowhere").await;

    assert!(
        matches!(
            &refused,
            Err(Fault::Refused(contract::Error::Agent(AgentError::ProfileNotFound { profile })))
                if profile == "nowhere"
        ),
        "{refused:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn test_one_hub_down_leaves_the_other_up_and_comes_back_by_itself() {
    let lab = Lab::two_hubs().await;
    let oracle_exit = Arc::clone(&lab.transport.fresh_ones()[0]);
    oracle_exit.fail_with(Some(ExitFailure::Timeout));

    lab.router.set_physical(path_over("en1", [192, 168, 2, 1]));
    lab.handle
        .signals()
        .send(Signal::NetworkChanged)
        .await
        .unwrap();
    let dropped = lab
        .until(|status| {
            matches!(
                status.profiles.get(1).map(|p| p.connection),
                Some(ConnectionState::Down { .. })
            )
        })
        .await;

    assert!(connected(&dropped.connection), "dehost stays up");
    assert!(connected(&dropped.profiles[0].connection));
    oracle_exit.fail_with(None);
    lab.until(both_connected).await;
    assert!(oracle_exit.connects().len() >= 3, "it was dialed again");
}

#[tokio::test]
async fn test_switching_the_selected_profile_keeps_both_links_up() {
    let lab = Lab::two_hubs().await;
    let oracle_link = lab.tunnel.slot(second(1));

    lab.service.select_profile("oracle").await.unwrap();
    let status = lab
        .until(|status| {
            status
                .profiles
                .first()
                .is_some_and(|p| p.name.as_str() == "oracle")
                && both_connected(status)
        })
        .await;

    assert_eq!(status.address, Some(Ipv4Addr::new(10, 67, 0, 22)));
    assert_eq!((lab.tunnel.ups(), lab.tunnel.downs()), (1, 0));
    assert_eq!((oracle_link.ups(), oracle_link.downs()), (1, 0));
    let plan = lab.router.last_plan();
    assert_eq!(plan.exit, Some(id(&oracle())));
    let exits = lab.router.exits();
    let selected = exits
        .iter()
        .find(|(profile, _)| *profile == id(&oracle()))
        .unwrap();
    assert!(
        Arc::ptr_eq(&selected.1, &lab.transport),
        "the agent's own transport"
    );
    let saved = lab.saved();
    assert_eq!(saved.profile, Some(oracle()));
    assert_eq!(saved.profiles[0].name.as_str(), "dehost");
    assert!(saved.profiles[0].connected);
}

#[tokio::test]
async fn test_a_switch_between_two_full_profiles_captures_the_internet_throughout() {
    let lab = Lab::two_hubs().await;
    lab.service.select_profile("oracle").await.unwrap();
    lab.service.connect_with(Some(FULL)).await.unwrap();
    lab.until(both_connected).await;
    let before = lab.router.plans().len();

    lab.service.select_profile("dehost").await.unwrap();
    lab.until(both_connected).await;

    let plans = lab.router.plans().split_off(before);
    assert!(!plans.is_empty());
    assert!(
        plans.iter().all(|plan| plan.mode == Mode::Full),
        "{:?}",
        plans.iter().map(|plan| plan.mode).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn test_a_switch_that_fails_to_connect_lets_the_internet_go() {
    let lab = Lab::two_hubs().await;
    lab.service.select_profile("oracle").await.unwrap();
    lab.service.connect_with(Some(FULL)).await.unwrap();
    lab.until(both_connected).await;
    lab.router.refuse_plans(Some("no"));

    let _ = lab.service.select_profile("dehost").await;
    lab.router.refuse_plans(None);
    lab.handle.hold_profiles(true).await.unwrap();

    assert_eq!(lab.status().connection, ConnectionState::Off);
    assert_eq!(lab.router.last_plan().mode, Mode::Off);
}

#[tokio::test]
async fn test_held_profiles_go_off_and_come_back_as_they_were_left() {
    let lab = Lab::two_hubs().await;
    let oracle_link = lab.tunnel.slot(second(1));

    lab.handle.hold_profiles(true).await.unwrap();

    let held = lab.status();
    assert!(connected(&held.connection), "the selected one is not held");
    assert_eq!(held.profiles[1].connection, ConnectionState::Off);
    assert_eq!(oracle_link.downs(), 1);
    lab.service.rename_profile("oracle", "cloud").await.unwrap();
    assert_eq!(lab.status().profiles[1].connection, ConnectionState::Off);
    let left_on = |lab: &Lab| lab.saved().hubs().iter().all(|hub| hub.connected);
    assert!(left_on(&lab), "what the user chose is kept");

    lab.handle.hold_profiles(false).await.unwrap();

    lab.until(both_connected).await;
    assert_eq!(oracle_link.ups(), 2);
    assert!(left_on(&lab));
}

#[tokio::test]
async fn test_a_switch_while_held_connects_neither_side() {
    let lab = Lab::two_hubs().await;
    lab.handle.hold_profiles(true).await.unwrap();
    lab.handle.disconnect().await.unwrap();

    lab.service.select_profile("oracle").await.unwrap();

    let status = lab.status();
    assert_eq!(status.address, Some(Ipv4Addr::new(10, 67, 0, 22)));
    assert_eq!(status.connection, ConnectionState::Off);
    assert_eq!(status.profiles[1].connection, ConnectionState::Off);
    lab.service.connect_with(None).await.unwrap();
    lab.handle.hold_profiles(false).await.unwrap();
    lab.until(both_connected).await;
}

#[tokio::test]
async fn test_a_resting_agent_takes_every_change_and_connects_nothing() {
    let lab = Lab::two_hubs().await;
    lab.always_via("example.org", "oracle").await;
    let (state, _) = lab.stop().await;
    let tunnel = Arc::new(FakeTunnel::default());

    let lab = Lab::start_as(true, state, Left::default(), tunnel).await;
    lab.always_via("example.com", "dehost").await;
    lab.service.rename_profile("oracle", "cloud").await.unwrap();
    lab.service.select_profile("cloud").await.unwrap();
    lab.service.disconnect_profile("dehost").await.unwrap();
    let refused = lab.service.connect_with(None).await;

    assert!(refused.is_err());
    let hubs = lab.saved().hubs();
    assert_eq!(hubs[0].name.as_str(), "cloud");
    assert_eq!((hubs[0].connected, hubs[1].connected), (true, false));
    assert_eq!(lab.saved().rules.list(RuleListKind::Always).len(), 2);
    let status = lab.status();
    assert_eq!(status.connection, ConnectionState::Off);
    assert_eq!(status.profiles[1].connection, ConnectionState::Off);
    assert!(lab.transport.connects().is_empty());
    assert!(lab.transport.fresh_ones().is_empty());
    assert!(lab.router.plans().is_empty());
    assert_eq!(lab.tunnel.ups(), 0);
}

#[tokio::test]
async fn test_a_rule_keeps_its_exit_while_the_profiles_are_held() {
    let lab = Lab::two_hubs().await;
    lab.always_via("example.org", "oracle").await;

    lab.handle.hold_profiles(true).await.unwrap();

    assert!(lab.has_exit(id(&oracle())));
    assert!(lab.tunnel.slot(second(1)).link().is_none());
    assert_eq!(lab.status().profiles[1].connection, ConnectionState::Off);
}

#[tokio::test]
async fn test_a_restart_hands_both_links_over_and_takes_them_back() {
    let lab = Lab::two_hubs().await;
    let left = lab.handle.hand_over().await.unwrap();
    assert!(left.tunnel);
    assert_eq!(left.links, [second(1)]);
    let (state, tunnel) = lab.stop().await;
    for slot in [Slot::FIRST, second(1)] {
        tunnel
            .slot(slot)
            .left_up
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    let lab = Lab::start(state, left, Arc::clone(&tunnel)).await;
    lab.until(both_connected).await;

    let oracle_link = tunnel.slot(second(1));
    assert_eq!((tunnel.adopts(), tunnel.ups()), (1, 1));
    assert_eq!((oracle_link.adopts(), oracle_link.ups()), (1, 1));
    assert_eq!((tunnel.downs(), oracle_link.downs()), (0, 0));
}

#[tokio::test]
async fn test_disconnecting_another_profile_takes_its_link_down_and_removing_forgets_it() {
    let lab = Lab::two_hubs().await;
    let oracle_link = lab.tunnel.slot(second(1));

    lab.service.disconnect_profile("oracle").await.unwrap();
    let off = lab
        .until(|status| status.profiles.get(1).map(|p| p.connection) == Some(ConnectionState::Off))
        .await;

    assert!(connected(&off.connection));
    assert_eq!(oracle_link.downs(), 1);
    assert!(!lab.saved().profiles[0].connected);
    assert!(
        lab.router.exits().is_empty(),
        "the router is back on the exit it was made with"
    );

    lab.service.remove_profile("oracle").await.unwrap();
    lab.until(|status| status.profiles.len() == 1).await;
    assert!(lab.saved().profiles.is_empty());
    let refused = lab.service.remove_profile("dehost").await;
    assert!(
        matches!(
            refused,
            Err(Fault::Refused(contract::Error::Agent(
                AgentError::ProfileConflict { .. }
            )))
        ),
        "the selected one stays"
    );
}

#[tokio::test]
async fn test_a_rule_for_a_disconnected_profile_holds_its_exit_without_its_link() {
    let lab = Lab::two_hubs().await;
    lab.service.disconnect_profile("oracle").await.unwrap();
    lab.until(|status| status.profiles[1].connection == ConnectionState::Off)
        .await;
    assert!(!lab.has_exit(id(&oracle())), "nothing holds it");

    lab.always_via("example.org", "oracle").await;

    lab.until_up(&[id(&oracle())]).await;
    let ruled = Arc::clone(lab.transport.fresh_ones().last().unwrap());
    assert_eq!(ruled.connects(), [Exit::Reality]);
    assert!(lab.has_exit(id(&oracle())));
    assert!(lab.tunnel.slot(second(1)).link().is_none());
    assert_eq!(
        lab.status().profiles[1].connection,
        ConnectionState::Off,
        "it shows as the user left it"
    );
    let plan = lab.router.last_plan();
    assert!(
        plan.excluded_routes
            .contains(&"198.51.100.20/32".to_owned()),
        "its hub is dialed outside the capture: {plan:?}"
    );

    let rule = rule("example.org");
    assert_eq!(lab.saved().rules.via(&rule), Some(id(&oracle())));
    lab.service
        .edit_rules(|rules| Ok(rules.remove(&rule)))
        .await
        .unwrap();
    lab.until_up(&[]).await;
    assert!(
        !lab.has_exit(id(&oracle())),
        "the rule was all that held it"
    );
}

#[tokio::test(start_paused = true)]
async fn test_a_rules_exit_that_stops_answering_is_skipped_until_it_answers_again() {
    let lab = Lab::oracle_for_a_rule().await;
    lab.until_up(&[id(&oracle())]).await;
    let ruled = Arc::clone(lab.transport.fresh_ones().last().unwrap());

    ruled.fail_with(Some(ExitFailure::Timeout));
    ruled.fail_a_dial();
    lab.until_up(&[]).await;
    assert!(
        connected(&lab.status().connection),
        "the selected profile is not touched"
    );

    ruled.fail_with(None);
    lab.until_up(&[id(&oracle())]).await;
}

#[tokio::test]
async fn test_connecting_and_disconnecting_a_ruled_profile_keeps_its_exit() {
    let lab = Lab::oracle_for_a_rule().await;
    let dialed = lab.transport.fresh_ones().len();

    lab.service.connect_profile("oracle").await.unwrap();
    lab.until(both_connected).await;
    assert!(lab.tunnel.slot(second(1)).link().is_some());

    lab.service.disconnect_profile("oracle").await.unwrap();
    lab.until(|status| status.profiles[1].connection == ConnectionState::Off)
        .await;
    assert!(lab.tunnel.slot(second(1)).link().is_none());
    assert_eq!(lab.router.last_plan().others_up, [id(&oracle())]);
    assert_eq!(
        lab.transport.fresh_ones().len(),
        dialed,
        "one exit through both changes"
    );
}

#[tokio::test]
async fn test_a_rule_waits_for_a_removed_profile_and_acts_again_once_it_is_imported() {
    let lab = Lab::oracle_for_a_rule().await;
    let named = |lab: &Lab| {
        let plan = lab.router.last_plan();
        plan.entries
            .iter()
            .filter_map(|entry| entry.list_entry())
            .filter(|entry| entry.via == Some(id(&oracle())))
            .count()
    };
    assert_eq!(named(&lab), 1);

    lab.service.remove_profile("oracle").await.unwrap();

    lab.until_up(&[]).await;
    assert_eq!(named(&lab), 0, "it does not act");
    assert_eq!(
        lab.saved().rules.via(&rule("example.org")),
        Some(id(&oracle())),
        "and stays in the list"
    );

    lab.service
        .import_profile(oracle(), LAN, Some("back".parse().unwrap()))
        .await
        .unwrap();

    lab.until_up(&[id(&oracle())]).await;
    assert_eq!(named(&lab), 1, "the id is the hub's, whatever its name");
}

#[tokio::test]
async fn test_while_off_only_the_exit_a_rule_names_is_held() {
    let lab = Lab::oracle_for_a_rule().await;

    lab.service.disconnect_now().await.unwrap();

    let off = lab.status();
    assert_eq!(off.connection, ConnectionState::Off);
    assert_eq!(lab.router.last_plan().others_up, [id(&oracle())]);
    let before = lab.transport.disconnects();
    assert!(before > 0, "dehost's exit is let go");

    lab.change_always("example.org", "example.org", Some(""))
        .await;

    lab.until_up(&[]).await;
    let saved = lab.saved().rules;
    assert_eq!(saved.via(&rule("example.org")), None);
    assert!(
        lab.transport.connects().len() > 1,
        "the rule is the selected profile's now, so dehost's exit is dialed"
    );
}

#[tokio::test]
async fn test_changing_a_rule_keeps_its_profile_unless_the_request_names_one() {
    let lab = Lab::oracle_for_a_rule().await;

    lab.change_always("example.org", "udp/50000-65535", None)
        .await;
    assert_eq!(
        lab.saved().rules.via(&rule("udp/50000-65535")),
        Some(id(&oracle()))
    );

    lab.change_always("udp/50000-65535", "udp/50000-65535", Some("dehost"))
        .await;
    assert_eq!(
        lab.saved().rules.via(&rule("udp/50000-65535")),
        Some(id(&sample_profile()))
    );
}

#[tokio::test(start_paused = true)]
async fn test_the_status_says_whether_an_exit_kept_for_a_rule_answers() {
    let lab = Lab::two_hubs().await;
    lab.service.disconnect_profile("oracle").await.unwrap();
    let let_go = lab
        .until(|status| status.profiles[1].connection == ConnectionState::Off)
        .await;
    assert_eq!(let_go.profiles[0].exit_up, Some(true));
    assert_eq!(let_go.profiles[1].exit_up, None, "nothing keeps its exit");
    assert_eq!(let_go.max_profiles, 8);

    lab.always_via("example.org", "oracle").await;
    let kept = lab
        .until(|status| status.profiles[1].exit_up == Some(true))
        .await;
    assert_eq!(kept.profiles[1].connection, ConnectionState::Off);

    let exits = lab.transport.fresh_ones();
    exits.last().unwrap().fail_with(Some(ExitFailure::Timeout));
    lab.router.set_physical(path_over("en1", [192, 168, 2, 1]));
    lab.handle
        .signals()
        .send(Signal::NetworkChanged)
        .await
        .unwrap();
    let down = lab
        .until(|status| status.profiles[1].exit_up == Some(false))
        .await;
    assert_eq!(down.profiles[1].connection, ConnectionState::Off);
}

#[tokio::test]
async fn test_a_bundle_says_its_hub_and_whether_it_replaces_one() {
    let lab = Lab::two_hubs().await;

    let known = lab.saved().bundle_hub(&oracle());
    let new = lab.saved().bundle_hub(&old_hub());

    assert_eq!(
        (known.id, known.name.as_str(), known.replaces),
        (id(&oracle()), "oracle", true)
    );
    assert_eq!(
        (new.id, new.name.as_str(), new.replaces),
        (id(&old_hub()), "hub-66", false)
    );
}

#[tokio::test]
async fn test_a_service_level_for_another_profile_is_kept_beside_the_one_for_all() {
    use v1::set_service_level_response::Result as Answer;
    let lab = Lab::two_hubs().await;

    let here = lab.level(Some(AccessLevel::Full), Some("dehost")).await;
    assert!(
        matches!(here, Answer::Error(_)),
        "dehost's directory is known, and laptop-02 announced nothing"
    );
    for level in [AccessLevel::Internet, AccessLevel::Full] {
        let there = lab.level(Some(level), Some("oracle")).await;
        assert!(matches!(there, Answer::Done(_)), "{there:?}");
    }

    let levels = lab.saved().service_levels;
    assert_eq!(levels.len(), 1, "the second replaced the first");
    assert_eq!(
        (levels[0].profile, levels[0].level),
        (Some(id(&oracle())), AccessLevel::Full)
    );

    lab.level(None, Some("oracle")).await;
    assert!(lab.saved().service_levels.is_empty());
}

#[tokio::test]
async fn test_a_0_2_state_restores_as_one_connected_selected_profile() {
    let state = tempfile::tempdir().unwrap();
    std::fs::write(
        state.path().join("agent.json"),
        include_str!("../tests/fixtures/agent-state-0.2.5.json"),
    )
    .unwrap();

    let lab = Lab::start(state, Left::default(), Arc::new(FakeTunnel::default())).await;
    let status = lab
        .until(|status| connected(&status.connection) && status.profiles.len() == 1)
        .await;

    assert_eq!(status.profiles[0].name.as_str(), "hub-66");
    assert_eq!(status.profiles[0].slot, Slot::FIRST);
    assert!(status.profiles[0].selected);
    assert!(lab.transport.fresh_ones().is_empty());
    assert_eq!(lab.saved().hub, None, "the file stays as 0.2.x wrote it");
}

#[test]
fn test_a_hub_profile_round_trips_the_saved_form() {
    let hub = HubProfile {
        name: "oracle".parse().unwrap(),
        slot: second(1),
        connected: true,
        selection: LAN,
        profile: oracle(),
    };
    let text = serde_json::to_string(&hub).unwrap();
    assert_eq!(serde_json::from_str::<HubProfile>(&text).unwrap(), hub);
}

//! Several hubs at once (v0.3 M2.1), through the service on fake parts: profiles imported beside
//! each other and connected together, each through its own exit and link; an overlay that
//! overlaps refused; one hub that drops while the other stays; a switch of the selected profile
//! that keeps both links; and a restart that hands both links over.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use contract::AgentError;
use shared::{
    AgentStatus, ClientProfile, ConnectionState, Exit, ExitFailure, HubProfile, Profile, ProfileId,
    Selection, WgPublicKey, tunnel::Slot,
};
use tempfile::TempDir;
use tokio::{sync::watch, task::JoinHandle, time::timeout};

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

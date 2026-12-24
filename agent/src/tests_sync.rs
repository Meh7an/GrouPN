//! The agent against a real companion (M3.4): the server's own routes and database on loopback,
//! over a hub in memory, imported from gen.py's `base` golden case (fake keys). The companion
//! sees each connection as coming from the overlay address the fake WireGuard is up on, so an
//! address change is followed as on a real tunnel.

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    num::NonZeroU16,
    path::Path,
    sync::Arc,
    time::Duration,
};

use axum::serve::{Listener, ListenerExt};
use contract::{AgentError, ServiceView, v1};
use server::{
    api::AppState,
    db::{DbConnection, DbPool},
    host::fake::FakeHost,
};
use shared::{
    AccessLevel, CdnPort, CdnSettings, DeviceKind, Exit, LocalService, Peer, PeerStatus, Presence,
    Profile, Protocol, ServiceSpec, Timestamp,
    api::{ApiError, PeerList, ServiceList},
    bundle::BundleFile,
    direct::DirectAnnouncement,
    tunnel::Slot,
};
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    time::timeout,
};
use tonic::Request;
use v1::agent_server::Agent as _;

use crate::{
    Agent, Parts, Settings,
    companion::Companion,
    fake::{FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel},
    resume::Start,
    rpc::AgentService,
    store::{Saved, Store},
};

/// phone-03's WireGuard public key in the golden case.
const PHONE_KEY: &str = "qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqo=";
/// phone-03's overlay address there.
const PHONE_ADDRESS: &str = "10.66.0.13";

/// How long a test waits for something the agent does in the background.
const PATIENCE: Duration = Duration::from_secs(5);

fn golden(path: &str) -> String {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/golden/gen-py/base");
    fs::read_to_string(case.join(path)).unwrap()
}

/// The hub with gen.py's `out/server/` files at their installed paths.
fn installed_hub() -> FakeHost {
    golden("MODES")
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(_, path)| path)
        .filter(|path| path.starts_with("server/"))
        .fold(FakeHost::default(), |hub, path| {
            let interface = server::link::WgInterface::default();
            let installed = server::render::installed_path(path, &interface).unwrap();
            hub.with_file(&installed, &golden(path))
        })
}

/// Accepts the agent's connections as if they came from its overlay address: the one the fake
/// WireGuard is up on, or `otherwise` while it is down.
struct Overlay {
    listener: TcpListener,
    tunnel: Arc<FakeTunnel>,
    otherwise: Ipv4Addr,
}

impl Listener for Overlay {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            if let Ok((stream, from)) = self.listener.accept().await {
                let address = self
                    .tunnel
                    .link()
                    .map_or(self.otherwise, |link| link.address);
                return (stream, SocketAddr::from((address, from.port())));
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// Serves the companion's routes over `state` on loopback, each caller placed as [`Overlay`] does.
async fn serve(
    state: AppState<FakeHost>,
    tunnel: Arc<FakeTunnel>,
    otherwise: Ipv4Addr,
) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let overlay = Overlay {
        listener,
        tunnel,
        otherwise,
    };
    let app = server::api::router(state).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(overlay.tap_io(|_| {}), app).await });
    address
}

struct Lab {
    service: AgentService,
    /// The companion's state, for another device to call it.
    state: AppState<FakeHost>,
    tunnel: Arc<FakeTunnel>,
    router: Arc<FakeRouter>,
    pool: DbPool,
    store: Store,
    _server_dir: TempDir,
    _agent_dir: TempDir,
    _stop: watch::Sender<bool>,
}

/// A companion on the golden case, phone-03 online, and an agent holding desk-01's bundle.
async fn lab(connect: Option<Profile>) -> Lab {
    let server_dir = tempfile::tempdir().unwrap();
    let db_path = server_dir.path().join("server.db");
    let mut conn = server::db::open(&db_path).unwrap();
    let hub = installed_hub().with_file("/proc/sys/net/ipv4/ip_forward", "1\n");
    let now = Timestamp::now();
    server::import::import(
        &mut conn,
        &hub,
        &golden("input.json"),
        &golden("state.json"),
        now,
    )
    .unwrap();
    let profile = server::bundle::client_profile(&mut conn, &"desk-01".parse().unwrap()).unwrap();
    let handshakes = format!("{PHONE_KEY}\t{}\n", now.unix_seconds());
    let pool = server::db::open_pool(&db_path, 4).unwrap();
    let state = AppState::new(
        pool.clone(),
        hub.with_handshakes(&handshakes),
        Duration::from_millis(100),
    );

    let tunnel = Arc::new(FakeTunnel::default());
    let router = Arc::new(FakeRouter::default());
    let parts = Parts {
        transport: Arc::new(FakeTransport::default()),
        router: Arc::clone(&router),
        tunnel: Arc::clone(&tunnel),
        probe: Arc::new(FakeProbe::default()),
        clock: FakeClock::default(),
    };
    let settings = Settings {
        frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        ..Settings::default()
    };
    let (agent, handle) = Agent::new(parts, settings);
    tokio::spawn(agent.run());

    let address = serve(state.clone(), Arc::clone(&tunnel), Ipv4Addr::LOCALHOST).await;

    let agent_dir = tempfile::tempdir().unwrap();
    let store = Store::in_dir(agent_dir.path());
    let (stop, stopping) = watch::channel(false);
    let service = AgentService::restore(handle, store.clone(), stopping, Start::default())
        .await
        .unwrap()
        .with_companion(Companion::new(address));
    let bundle = BundleFile::new(profile).to_json().unwrap().into_bytes();
    let request = v1::ImportBundleRequest {
        bundle,
        start_profile: v1::Profile::from(connect.unwrap_or(Profile::Lan)).into(),
        connect: connect.is_some(),
        name: None,
    };
    let response = service
        .import_bundle(Request::new(request))
        .await
        .unwrap()
        .into_inner();
    assert!(
        matches!(
            response.result,
            Some(v1::import_bundle_response::Result::Summary(_))
        ),
        "{response:?}"
    );
    Lab {
        service,
        state,
        tunnel,
        router,
        pool,
        store,
        _server_dir: server_dir,
        _agent_dir: agent_dir,
        _stop: stop,
    }
}

fn refusal(error: v1::Error) -> contract::Error {
    contract::Error::try_from(error).unwrap()
}

impl Lab {
    async fn peers(&self) -> Result<PeerList, contract::Error> {
        let response = self
            .service
            .list_peers(Request::new(v1::ListPeersRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_peers_response::Result::Peers(peers) => Ok(peers.try_into().unwrap()),
            v1::list_peers_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn services(&self) -> Result<ServiceList, contract::Error> {
        let response = self
            .service
            .list_services(Request::new(v1::ListServicesRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_services_response::Result::Services(list) => Ok(list.try_into().unwrap()),
            v1::list_services_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn views(&self) -> Result<Vec<ServiceView>, contract::Error> {
        let response = self
            .service
            .list_services(Request::new(v1::ListServicesRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_services_response::Result::Services(list) => Ok(list.try_into().unwrap()),
            v1::list_services_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn raw_services(&self) -> v1::ServiceList {
        let response = self
            .service
            .list_services(Request::new(v1::ListServicesRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_services_response::Result::Services(list) => list,
            v1::list_services_response::Result::Error(error) => {
                panic!("refused: {:?}", refusal(error))
            }
        }
    }

    /// The services with the time of the sync they were saved at, when saved ones answer.
    async fn saved_services(&self) -> (Vec<ServiceView>, Option<Timestamp>) {
        let list = self.raw_services().await;
        let as_of = contract::service_list_as_of(&list).unwrap();
        (Vec::<ServiceView>::try_from(list).unwrap(), as_of)
    }

    /// The call as a client makes it: a refusal under the contract, or a gRPC status.
    async fn set_level(
        &self,
        request: v1::SetServiceLevelRequest,
    ) -> Result<Result<(), contract::Error>, tonic::Status> {
        let response = self
            .service
            .set_service_level(Request::new(request))
            .await?
            .into_inner();
        Ok(match response.result.unwrap() {
            v1::set_service_level_response::Result::Done(_) => Ok(()),
            v1::set_service_level_response::Result::Error(error) => Err(refusal(error)),
        })
    }

    /// Replaces what `peer` announces on the server.
    fn announce_as(&self, peer: &str, services: &[(u16, AccessLevel)]) {
        let specs = services
            .iter()
            .map(|&(port, level)| ServiceSpec {
                name: format!("Service {port}").parse().unwrap(),
                protocol: Protocol::Tcp,
                port: NonZeroU16::new(port).unwrap(),
                level,
            })
            .collect();
        self.on_server(|conn, _| {
            server::actions::replace_services(conn, &peer.parse().unwrap(), specs, Timestamp::now())
        })
        .unwrap();
    }

    async fn disconnect(&self) {
        self.service
            .disconnect(Request::new(v1::DisconnectRequest {}))
            .await
            .unwrap();
    }

    async fn free(&self) -> Result<Vec<u8>, contract::Error> {
        let response = self
            .service
            .list_free_addresses(Request::new(v1::ListFreeAddressesRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_free_addresses_response::Result::Free(free) => Ok(free
                .hosts
                .iter()
                .map(|host| u8::try_from(host.number).unwrap())
                .collect()),
            v1::list_free_addresses_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn request_address(&self, host: u32) -> Result<v1::AddressLease, contract::Error> {
        let response = self
            .service
            .request_address(Request::new(v1::RequestAddressRequest { host }))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::request_address_response::Result::Lease(lease) => Ok(lease),
            v1::request_address_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn set_local(&self, services: &[(&str, bool)]) -> Result<(), contract::Error> {
        let services = services
            .iter()
            .map(|(text, announced)| {
                let (key, name) = text.split_once('=').unwrap();
                let (_, port) = key.split_once('/').unwrap();
                v1::LocalService {
                    service: Some(v1::ServiceSpec {
                        name: name.to_owned(),
                        transport: v1::Transport::Tcp.into(),
                        port: port.parse().unwrap(),
                        ..Default::default()
                    }),
                    announced: *announced,
                }
            })
            .collect();
        let response = self
            .service
            .set_local_services(Request::new(v1::SetLocalServicesRequest { services }))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::set_local_services_response::Result::Services(_) => Ok(()),
            v1::set_local_services_response::Result::Error(error) => Err(refusal(error)),
        }
    }

    async fn set_exit(&self, exit: Exit) {
        let request = v1::SetExitRequest {
            exit: v1::Exit::from(exit).into(),
        };
        let response = self
            .service
            .set_exit(Request::new(request))
            .await
            .unwrap()
            .into_inner();
        assert!(
            matches!(
                response.result,
                Some(v1::set_exit_response::Result::Done(_))
            ),
            "{response:?}"
        );
    }

    /// The names of the services the server lists for desk-01.
    async fn announced_by_desk(&self) -> Vec<String> {
        self.services()
            .await
            .unwrap()
            .services
            .into_iter()
            .filter(|entry| entry.peer.as_str() == "desk-01")
            .map(|entry| entry.service.name.as_str().to_owned())
            .collect()
    }

    fn saved(&self) -> Saved {
        self.store.load().unwrap()
    }

    fn status(&self) -> shared::AgentStatus {
        self.service.status().borrow().clone()
    }

    /// Changes the server's state behind the agent's back, on a hub of its own.
    fn on_server<T>(&self, change: impl FnOnce(&mut DbConnection, &FakeHost) -> T) -> T {
        let mut conn = self.pool.get().unwrap();
        change(&mut conn, &installed_hub())
    }
}

fn presence_of<'a>(peers: &'a [PeerStatus], name: &str) -> &'a PeerStatus {
    peers
        .iter()
        .find(|status| status.peer.name().as_str() == name)
        .unwrap()
}

#[tokio::test]
async fn test_peers_lists_every_peer_with_live_presence_phones_included() {
    let lab = lab(Some(Profile::Lan)).await;
    let peers = lab.peers().await.unwrap().peers;
    let names: Vec<&str> = peers
        .iter()
        .map(|status| status.peer.name().as_str())
        .collect();
    assert_eq!(names, ["desk-01", "laptop-02", "phone-03", "tablet-04"]);
    let phone = presence_of(&peers, "phone-03");
    assert_eq!(phone.peer.kind(), DeviceKind::App);
    assert!(matches!(phone.presence, Presence::Online { .. }));
    assert!(matches!(
        presence_of(&peers, "tablet-04").presence,
        Presence::Offline { last_seen: None }
    ));
}

#[tokio::test]
async fn test_internet_mode_reports_the_lan_features_unavailable() {
    let lab = lab(Some(Profile::Internet)).await;
    let unavailable = contract::Error::Agent(AgentError::LanUnavailable {
        profile: Profile::Internet,
    });
    assert_eq!(lab.peers().await.unwrap_err(), unavailable);
    assert_eq!(lab.free().await.unwrap_err(), unavailable);
    assert_eq!(lab.request_address(20).await.unwrap_err(), unavailable);
    assert_eq!(lab.status().routes.lan, None);
    let (services, as_of) = lab.saved_services().await;
    assert!(services.is_empty(), "this device never synced");
    assert_eq!(as_of, None);
}

#[tokio::test]
async fn test_services_come_from_the_saved_list_in_internet_and_off_and_the_set_level_works() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as(
        "laptop-02",
        &[(22, AccessLevel::Lan), (8080, AccessLevel::Lan)],
    );
    let live = lab.raw_services().await;
    assert_eq!(live.as_of, None, "read from the server now");
    assert!(!live.services.is_empty());
    let synced_at = lab.saved().directory.services_as_of.expect("stamped");

    // The server moves on while this device cannot ask it.
    lab.announce_as("laptop-02", &[(22, AccessLevel::Full)]);
    let set = level_request("laptop-02", 8080, Some(AccessLevel::Internet), None);
    lab.set_level(set).await.unwrap().unwrap();
    let select = v1::SetProfileRequest {
        profile: v1::Profile::Internet.into(),
    };
    lab.service.set_profile(Request::new(select)).await.unwrap();

    let (internet, as_of) = lab.saved_services().await;
    assert_eq!(as_of, Some(synced_at));
    let web = laptop_view(&internet, 8080);
    assert_eq!(
        web.local_level,
        Some(AccessLevel::Internet),
        "own level shows"
    );
    assert_eq!(
        laptop_view(&internet, 22).announced_level(),
        AccessLevel::Lan,
        "the saved list, not the server's"
    );
    let clear = level_request("laptop-02", 8080, None, None);
    lab.set_level(clear).await.unwrap().unwrap();

    lab.disconnect().await;

    let (off, as_of) = lab.saved_services().await;
    assert_eq!(as_of, Some(synced_at));
    assert_eq!(laptop_view(&off, 8080).local_level, None);
    let set = level_request("laptop-02", 8080, Some(AccessLevel::Full), None);
    lab.set_level(set).await.unwrap().unwrap();
    assert_eq!(lab.saved().service_levels.len(), 1);
    let (off, _) = lab.saved_services().await;
    assert_eq!(laptop_view(&off, 8080).effective_level(), AccessLevel::Full);
    assert_eq!(lab.saved().directory.services_as_of, Some(synced_at));
}

#[tokio::test]
async fn test_nothing_asks_the_server_while_off_with_nothing_kept() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as("laptop-02", &[(22, AccessLevel::Lan)]);
    lab.service.sync_round().await.unwrap();
    lab.disconnect().await;
    assert_eq!(lab.status().services_kept, 0);
    let before = lab.saved().directory;
    assert!(!before.services.is_empty());

    // Whatever answers on the server's address now is not to be believed or even asked.
    lab.announce_as("laptop-02", &[(3389, AccessLevel::Full)]);
    let refused = lab.service.sync_round().await.unwrap_err();
    assert!(matches!(
        refused,
        crate::companion::CompanionError::Unreachable(_)
    ));
    let _ = lab.peers().await.unwrap_err();
    let _ = lab.free().await.unwrap_err();
    let _ = lab.set_local(&[("tcp/445=Files", true)]).await;

    assert_eq!(lab.saved().directory, before);
    let (listed, as_of) = lab.saved_services().await;
    assert_eq!(as_of, before.services_as_of);
    assert!(
        listed
            .iter()
            .all(|view| view.entry.service.port.get() != 3389)
    );
    let missing = level_request("laptop-02", 3389, Some(AccessLevel::Full), None);
    assert!(matches!(
        lab.set_level(missing).await.unwrap().unwrap_err(),
        contract::Error::Agent(AgentError::ServiceNotFound { .. })
    ));
    lab.set_level(level_request(
        "laptop-02",
        22,
        Some(AccessLevel::Full),
        None,
    ))
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test]
async fn test_address_change_needs_the_agents_own_tunnel() {
    let lab = lab(None).await;
    assert_eq!(
        lab.request_address(20).await.unwrap_err(),
        contract::Error::Agent(AgentError::NotConnected)
    );
    assert_eq!(lab.saved().profile.unwrap().peer.host().get(), 11);
}

#[tokio::test]
async fn test_address_change_moves_the_tunnel_and_is_confirmed_from_the_new_address() {
    let lab = lab(Some(Profile::Lan)).await;
    assert!(lab.free().await.unwrap().contains(&20));
    let lease = lab.request_address(20).await.unwrap();
    assert_eq!(lease.peer, "desk-01");
    assert_eq!(lease.host.unwrap().number, 20);
    let up = lab.tunnel.link().unwrap();
    assert_eq!(up.address, Ipv4Addr::new(10, 66, 0, 20));
    assert_eq!(lab.saved().profile.unwrap().peer.host().get(), 20);
    assert_eq!(lab.status().address, Some(Ipv4Addr::new(10, 66, 0, 20)));
    let peers = lab.peers().await.unwrap().peers;
    assert_eq!(presence_of(&peers, "desk-01").peer.host().get(), 20);
    assert!(!lab.free().await.unwrap().contains(&20));
}

#[tokio::test]
async fn test_local_services_are_announced_hidden_and_announced_again() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.set_local(&[("tcp/445=Files", true), ("tcp/8080=Web", false)])
        .await
        .unwrap();
    assert_eq!(lab.announced_by_desk().await, ["Files"]);
    assert_eq!(lab.saved().services.len(), 2);

    lab.set_local(&[("tcp/445=Files", false), ("tcp/8080=Web", false)])
        .await
        .unwrap();
    assert!(lab.announced_by_desk().await.is_empty());

    lab.set_local(&[("tcp/445=Files", true)]).await.unwrap();
    lab.on_server(|conn, _| {
        server::actions::replace_services(
            conn,
            &"desk-01".parse().unwrap(),
            vec![],
            Timestamp::now(),
        )
    })
    .unwrap();
    assert!(lab.announced_by_desk().await.is_empty());
    lab.service.sync_round().await.unwrap();
    assert_eq!(lab.announced_by_desk().await, ["Files"]);

    let twice = lab
        .set_local(&[("tcp/445=Files", true), ("tcp/445=Again", false)])
        .await
        .unwrap_err();
    assert!(
        matches!(twice, contract::Error::Server(ApiError::Invalid { .. })),
        "{twice:?}"
    );
    let saved: Vec<LocalService> = lab.saved().services;
    assert_eq!(saved.len(), 1);
}

#[tokio::test]
async fn test_sync_follows_a_new_subnet_and_the_cdn_coming_and_going() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.router.resolve_to(Some(Ipv4Addr::new(104, 16, 7, 7)));
    let ups = lab.tunnel.ups();
    lab.on_server(|conn, hub| {
        let nas = Peer::new(
            "nas-05".parse().unwrap(),
            DeviceKind::Node,
            20.try_into().unwrap(),
            vec!["192.168.60.0/24".parse().unwrap()],
        )
        .unwrap();
        server::peers::add_peer(conn, hub, nas, Timestamp::now()).unwrap();
        let cdn = CdnSettings {
            domain: "cdn.example.com".parse().unwrap(),
            origin_port: CdnPort::new(8443).unwrap(),
            edge: None,
        };
        server::settings::set_cdn(conn, hub, Some(cdn)).unwrap();
    });
    lab.service.sync_round().await.unwrap();

    let up = lab.tunnel.link().unwrap();
    let routes: Vec<String> = up.peers[0]
        .allowed
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(routes.contains(&"192.168.60.0/24".to_owned()), "{routes:?}");
    assert!(lab.tunnel.ups() > ups);
    assert_eq!(lab.status().exits, [Exit::Reality, Exit::Cdn]);
    assert!(lab.saved().profile.unwrap().cdn.is_some());

    lab.set_exit(Exit::Cdn).await;
    assert_eq!(lab.saved().selection.unwrap().exit, Exit::Cdn);
    lab.on_server(|conn, hub| server::settings::set_cdn(conn, hub, None).unwrap());
    lab.service.sync_round().await.unwrap();
    assert_eq!(lab.status().exits, [Exit::Reality]);
    assert_eq!(lab.status().selection.unwrap().exit, Exit::Reality);
    assert_eq!(lab.saved().selection.unwrap().exit, Exit::Reality);
}

#[tokio::test]
async fn test_spawned_sync_announces_once_the_agent_reaches_the_overlay() {
    let lab = lab(None).await;
    let _sync = lab.service.spawn_sync();
    lab.set_local(&[("tcp/445=Files", true)]).await.unwrap();
    let connect = v1::ConnectRequest { selection: None };
    lab.service.connect(Request::new(connect)).await.unwrap();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    while lab.announced_by_desk().await.is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "never announced");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn level_request(
    peer: &str,
    port: u32,
    level: Option<AccessLevel>,
    profile: Option<&str>,
) -> v1::SetServiceLevelRequest {
    v1::SetServiceLevelRequest {
        peer: peer.to_owned(),
        transport: v1::Transport::Tcp.into(),
        port,
        level: level.map(|level| i32::from(v1::AccessLevel::from(level))),
        profile: profile.map(str::to_owned),
    }
}

/// laptop-02's pin for tcp/`port`.
fn laptop_pin(port: u16) -> overlay_core::ServicePin {
    overlay_core::ServicePin {
        address: Ipv4Addr::new(10, 66, 0, 12),
        protocol: Protocol::Tcp,
        port: NonZeroU16::new(port).unwrap(),
    }
}

/// The pins of a plan that carries one service while WireGuard has no routes: the agent's own
/// pin for its sync, and the service's.
fn with_own(service: overlay_core::ServicePin) -> Vec<overlay_core::ServicePin> {
    vec![
        crate::pins::companion(shared::Overlay::DEFAULT).unwrap(),
        service,
    ]
}

/// The view of laptop-02's tcp/`port`.
fn laptop_view(views: &[ServiceView], port: u16) -> &ServiceView {
    views
        .iter()
        .find(|view| {
            view.entry.peer.as_str() == "laptop-02" && view.entry.service.port.get() == port
        })
        .unwrap()
}

#[tokio::test]
async fn test_services_list_the_announced_local_and_effective_levels() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as(
        "laptop-02",
        &[(22, AccessLevel::Full), (8080, AccessLevel::Lan)],
    );

    let views = lab.views().await.unwrap();
    let ssh = laptop_view(&views, 22);
    assert_eq!(ssh.announced_level(), AccessLevel::Full);
    assert_eq!(
        (ssh.local_level, ssh.effective_level()),
        (None, AccessLevel::Full)
    );

    let set = level_request("laptop-02", 8080, Some(AccessLevel::Internet), None);
    lab.set_level(set).await.unwrap().unwrap();

    let views = lab.views().await.unwrap();
    let web = laptop_view(&views, 8080);
    assert_eq!(web.announced_level(), AccessLevel::Lan);
    assert_eq!(web.local_level, Some(AccessLevel::Internet));
    assert_eq!(web.effective_level(), AccessLevel::Internet);
    assert_eq!(lab.saved().service_levels.len(), 1);

    lab.set_level(level_request("laptop-02", 8080, None, None))
        .await
        .unwrap()
        .unwrap();

    let views = lab.views().await.unwrap();
    assert_eq!(laptop_view(&views, 8080).local_level, None);
    assert!(lab.saved().service_levels.is_empty());
}

#[tokio::test]
async fn test_set_service_level_refuses_what_it_cannot_apply() {
    let lab = lab(Some(Profile::Lan)).await;
    let ssh = |port, profile| level_request("laptop-02", port, Some(AccessLevel::Full), profile);

    let before_a_sync = lab.set_level(ssh(22, None)).await.unwrap().unwrap_err();
    assert_eq!(
        before_a_sync,
        contract::Error::Agent(AgentError::ServiceNotFound {
            peer: "laptop-02".parse().unwrap(),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(22).unwrap(),
        })
    );

    lab.announce_as("laptop-02", &[(22, AccessLevel::Lan)]);
    lab.service.sync_round().await.unwrap();
    for port in [0, 65_536] {
        let status = lab.set_level(ssh(port, None)).await.unwrap_err();
        assert_eq!(status.code(), tonic::Code::InvalidArgument, "port {port}");
    }
    let profiled = lab
        .set_level(ssh(22, Some("work")))
        .await
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        profiled,
        contract::Error::Agent(AgentError::ProfileNotFound { profile }) if profile == "work"
    ));
    let elsewhere = lab.set_level(ssh(23, None)).await.unwrap().unwrap_err();
    assert!(matches!(
        elsewhere,
        contract::Error::Agent(AgentError::ServiceNotFound { .. })
    ));
    assert!(lab.saved().service_levels.is_empty());

    lab.set_level(ssh(22, Some(""))).await.unwrap().unwrap();
    assert_eq!(lab.saved().service_levels.len(), 1);
}

#[tokio::test]
async fn test_a_full_service_is_kept_while_off_and_an_override_applies_at_once() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as("laptop-02", &[(22, AccessLevel::Full)]);
    lab.service.sync_round().await.unwrap();
    assert_eq!(lab.status().services_kept, 0, "lan routes it anyway");

    lab.disconnect().await;

    let off = lab.status();
    assert_eq!(off.connection, shared::ConnectionState::Off);
    assert_eq!(off.services_kept, 1);
    assert!(lab.tunnel.link().is_some(), "WireGuard stays up for it");
    assert_eq!(lab.router.last_plan().pins, with_own(laptop_pin(22)));
    assert_eq!(
        lab.tunnel.routes(),
        Some(crate::parts::RoutePolicy::PinnedOnly)
    );
    let report = lab
        .service
        .export_diagnostics(Request::new(v1::ExportDiagnosticsRequest {
            client: "test".to_owned(),
        }))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::export_diagnostics_response::Result::Report(report)) = report.result else {
        panic!("no report");
    };
    assert!(report.text.contains("Services kept"), "{}", report.text);
    assert!(report.text.contains("laptop-02  tcp/22  full"));
    assert!(report.text.contains("the agent's own  tcp/8066"));

    let to = |level| level_request("laptop-02", 22, level, None);
    lab.set_level(to(Some(AccessLevel::Internet)))
        .await
        .unwrap()
        .unwrap();

    assert_eq!(lab.status().services_kept, 0);
    assert!(lab.tunnel.link().is_none());
    assert!(lab.router.last_plan().pins.is_empty());

    lab.set_level(to(None)).await.unwrap().unwrap();

    assert_eq!(lab.status().services_kept, 1);
    assert!(lab.tunnel.link().is_some());
    assert_eq!(lab.router.last_plan().pins, with_own(laptop_pin(22)));
}

#[tokio::test]
async fn test_the_sync_withdraws_the_pin_of_a_service_that_went() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as("laptop-02", &[(22, AccessLevel::Full)]);
    lab.service.sync_round().await.unwrap();
    lab.disconnect().await;
    assert_eq!(lab.status().services_kept, 1);

    lab.announce_as("laptop-02", &[]);
    lab.service.sync_round().await.unwrap();

    assert_eq!(lab.status().services_kept, 0);
    assert!(lab.tunnel.link().is_none());
    assert!(lab.saved().directory.services.is_empty());
}

#[tokio::test]
async fn test_an_override_and_the_services_kept_survive_a_restart() {
    let lab = lab(Some(Profile::Lan)).await;
    lab.announce_as("laptop-02", &[(8080, AccessLevel::Lan)]);
    lab.service.sync_round().await.unwrap();
    let full = Some(AccessLevel::Full);
    lab.set_level(level_request("laptop-02", 8080, full, None))
        .await
        .unwrap()
        .unwrap();
    lab.disconnect().await;
    assert_eq!(lab.status().services_kept, 1);

    let tunnel = Arc::new(FakeTunnel::default());
    let router = Arc::new(FakeRouter::default());
    let parts = Parts {
        transport: Arc::new(FakeTransport::default()),
        router: Arc::clone(&router),
        tunnel: Arc::clone(&tunnel),
        probe: Arc::new(FakeProbe::default()),
        clock: FakeClock::default(),
    };
    let settings = Settings {
        frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        ..Settings::default()
    };
    let (agent, handle) = Agent::new(parts, settings);
    tokio::spawn(agent.run());
    let (_stop, stopping) = watch::channel(false);

    let restarted = AgentService::restore(handle, lab.store.clone(), stopping, Start::default())
        .await
        .unwrap();

    assert_eq!(restarted.status().borrow().services_kept, 1);
    assert!(tunnel.link().is_some());
    assert_eq!(router.last_plan().pins, with_own(laptop_pin(8080)));
    assert_eq!(tunnel.routes(), Some(crate::parts::RoutePolicy::PinnedOnly));
    assert_eq!(lab.saved().service_levels.len(), 1);
}

#[tokio::test]
async fn test_two_devices_on_one_lan_are_named_to_each_other_until_one_disconnects() {
    let lab = lab(Some(Profile::Lan)).await;
    let phone = PHONE_ADDRESS.parse().unwrap();
    let phone = Companion::new(serve(lab.state.clone(), Arc::default(), phone).await);
    let at_home = |address: &str| DirectAnnouncement {
        addresses: vec![address.parse().unwrap()],
        port: Slot::FIRST.direct_port(),
    };
    phone
        .announce_direct(&at_home("192.168.1.30/24"))
        .await
        .unwrap();

    lab.service.switch_lan_direct(true).await;
    let (_lans, own) = watch::channel(at_home("192.168.1.20/24").addresses);
    let (_direct, mut candidates) = lab.service.spawn_direct(own);
    timeout(PATIENCE, candidates.wait_for(|hubs| !hubs.is_empty()))
        .await
        .expect("the hub named nobody")
        .unwrap();

    let hub = lab.status().profiles[0].id;
    let named = candidates.borrow_and_update()[&hub].clone();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].name.as_str(), "phone-03");
    assert_eq!(named[0].wg_public_key.to_string(), PHONE_KEY);
    let seen = phone
        .announce_direct(&at_home("192.168.1.30/24"))
        .await
        .unwrap();
    assert_eq!(seen.peers[0].name.as_str(), "desk-01");

    lab.disconnect().await;

    timeout(PATIENCE, candidates.wait_for(|hubs| hubs.is_empty()))
        .await
        .expect("the peers of a hub that is off stayed")
        .unwrap();
}

#[tokio::test]
async fn test_a_levelled_local_service_is_stored_and_announced_with_its_level() {
    let lab = lab(Some(Profile::Lan)).await;
    let level = |level: AccessLevel| v1::LocalService {
        service: Some(v1::ServiceSpec {
            name: "Files".to_owned(),
            transport: v1::Transport::Tcp.into(),
            port: 445,
            level: i32::from(v1::AccessLevel::from(level)),
        }),
        announced: true,
    };
    let announce = |level| {
        lab.service
            .set_local_services(Request::new(v1::SetLocalServicesRequest {
                services: vec![level],
            }))
    };

    announce(level(AccessLevel::Full)).await.unwrap();

    let announced = || async {
        let services = lab.services().await.unwrap().services;
        services
            .into_iter()
            .find(|entry| entry.peer.as_str() == "desk-01")
            .map(|entry| entry.service.level)
    };
    assert_eq!(lab.saved().services[0].service.level, AccessLevel::Full);
    assert_eq!(announced().await, Some(AccessLevel::Full));

    announce(level(AccessLevel::Internet)).await.unwrap();

    assert_eq!(announced().await, Some(AccessLevel::Internet));
}

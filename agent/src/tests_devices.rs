//! The peers of every connected hub (v0.3 M3.5) against two real companions: each serves the
//! server's own routes over a database of its own on loopback, imported from gen.py's `base` golden
//! case, with an overlay and a key of its own. The agent runs on fake parts.

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
    time::Duration,
};

use axum::serve::{Listener, ListenerExt};
use contract::v1;
use server::{
    api::AppState,
    db::{
        DbConnection, DbPool,
        repo::{self, PeerKeys},
    },
    host::fake::FakeHost,
};
use shared::{
    ClientProfile, DeviceKind, HostNumber, Overlay, Peer, Profile, ProfileId, Timestamp, VlessUuid,
    WgPublicKey,
    device::{DeviceKey, ListedDevice},
    device_list::{DeviceList, HubListing},
    tunnel::Slot,
};
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};
use tonic::Request;
use v1::agent_server::Agent as _;

use crate::{
    Agent, Parts, Settings,
    companion::Companion,
    fake::{FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, selection},
    resume::Start,
    rpc::AgentService,
    store::{Saved, Store},
};

/// How long a test waits for something the agent does in the background.
const PATIENCE: Duration = Duration::from_secs(10);
/// This device's host number on both hubs.
const OWN_HOST: u8 = 50;

fn golden(path: &str) -> String {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/golden/gen-py/base");
    fs::read_to_string(case.join(path)).unwrap()
}

/// Accepts every connection as if it came from this device's address on the hub.
struct FromOwn {
    listener: TcpListener,
    own: Ipv4Addr,
}

impl Listener for FromOwn {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        loop {
            if let Ok((stream, from)) = self.listener.accept().await {
                return (stream, SocketAddr::from((self.own, from.port())));
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// A hub with this device, its companion on loopback.
struct Hub {
    overlay: Overlay,
    id: ProfileId,
    address: SocketAddr,
    pool: DbPool,
    profile: ClientProfile,
    _dir: TempDir,
}

impl Hub {
    async fn new(overlay: &str, key: u8, own_name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.db");
        let mut conn = server::db::open(&path).unwrap();
        let input = golden("input.json");
        let mode_files = golden("MODES");
        let host = mode_files
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(_, path)| path)
            .filter(|path| path.starts_with("server/"))
            .fold(FakeHost::default(), |host, path| {
                let interface = server::link::WgInterface::default();
                let installed = server::render::installed_path(path, &interface).unwrap();
                host.with_file(&installed, &golden(path))
            });
        let now = Timestamp::now();
        server::import::import(&mut conn, &host, &input, &golden("state.json"), now).unwrap();

        let overlay: Overlay = overlay.parse().unwrap();
        let mut settings = repo::load_settings(&mut conn).unwrap().unwrap();
        settings.overlay = overlay;
        repo::save_settings(&mut conn, &settings).unwrap();
        let mut keys = repo::load_server_keys(&mut conn).unwrap().unwrap();
        keys.wg_public_key = WgPublicKey::from_bytes([key; 32]);
        repo::save_server_keys(&mut conn, &keys).unwrap();
        let pool = server::db::open_pool(&path, 4).unwrap();
        add_peer(&mut pool.get().unwrap(), own_name, OWN_HOST, &[]);
        let profile =
            server::bundle::client_profile(&mut conn, &own_name.parse().unwrap()).unwrap();

        let state = AppState::new(pool.clone(), host, Duration::from_millis(100));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let from_own = FromOwn {
            listener,
            own: HostNumber::new(OWN_HOST).unwrap().address(overlay),
        };
        let app = server::api::router(state).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(from_own.tap_io(|_| {}), app).await });
        Self {
            overlay,
            id: ProfileId::from_hub_key(keys.wg_public_key),
            address,
            pool,
            profile,
            _dir: dir,
        }
    }

    /// Adds the device grown from `seed`, which has told this hub its proof.
    fn add_device(&self, name: &str, host: u8, seed: u8) {
        let mut conn = self.pool.get().unwrap();
        let key = add_peer(&mut conn, name, host, &[]);
        let proof = DeviceKey::from_bytes([seed; 32]).prove(self.id, key);
        assert!(repo::set_device_proof(&mut conn, &name.parse().unwrap(), Some(&proof)).unwrap());
    }

    /// The proof this hub lists for this device.
    fn own_proof(&self) -> Option<ListedDevice> {
        repo::device_proofs(&mut self.pool.get().unwrap())
            .unwrap()
            .into_iter()
            .find(|listed| listed.host.get() == OWN_HOST)
    }
}

/// Adds a node with keys of its own that publishes `subnets`; returns its WireGuard public key.
fn add_peer(conn: &mut DbConnection, name: &str, host: u8, subnets: &[&str]) -> WgPublicKey {
    let (private_key, public_key) = overlay_core::wg_keypair().unwrap();
    let peer = Peer::new(
        name.parse().unwrap(),
        DeviceKind::Node,
        HostNumber::new(host).unwrap(),
        subnets
            .iter()
            .map(|subnet| subnet.parse().unwrap())
            .collect(),
    )
    .unwrap();
    let keys = PeerKeys {
        vless_uuid: VlessUuid::from_bytes(*public_key.as_bytes().first_chunk().unwrap()),
        wg_private_key: Some(private_key),
        wg_public_key: public_key,
    };
    repo::insert_peer(conn, &peer, &keys, Timestamp::now()).unwrap();
    public_key
}

/// This device's agent, on `home` and `office`.
struct Lab {
    home: Hub,
    office: Hub,
    service: AgentService,
    transport: Arc<FakeTransport>,
    tunnel: Arc<FakeTunnel>,
    store: Store,
    _state: TempDir,
    _stop: watch::Sender<bool>,
}

impl Lab {
    /// Both hubs' bundles imported and connected, `home` selected.
    async fn new() -> Self {
        let home = Hub::new("10.66.0.0/24", 0x41, "this-device").await;
        let office = Hub::new("10.67.0.0/24", 0x42, "work-device").await;
        let transport = Arc::new(FakeTransport::default());
        let tunnel = Arc::new(FakeTunnel::default());
        let parts = Parts {
            transport: Arc::clone(&transport),
            router: Arc::new(FakeRouter::default()),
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
        let state = tempfile::tempdir().unwrap();
        let store = Store::in_dir(state.path());
        let (stop, stopping) = watch::channel(false);
        let companion = Companion::stubs(vec![
            (home.overlay, home.address),
            (office.overlay, office.address),
        ]);
        let service = AgentService::restore(handle, store.clone(), stopping, Start::default())
            .await
            .unwrap()
            .with_companion(companion);
        let lab = Self {
            home,
            office,
            service,
            transport,
            tunnel,
            store,
            _state: state,
            _stop: stop,
        };
        lab.import(&lab.home, "home").await;
        lab.service.connect_with(None).await.unwrap();
        lab.import(&lab.office, "office").await;
        lab.service.connect_profile("office").await.unwrap();
        lab.until_connected(2).await;
        lab
    }

    async fn import(&self, hub: &Hub, name: &str) {
        self.service
            .import_profile(
                hub.profile.clone(),
                selection(Profile::Lan),
                Some(name.parse().unwrap()),
            )
            .await
            .unwrap();
    }

    async fn until_connected(&self, count: usize) {
        let mut status = self.service.status();
        let connected = status.wait_for(|status| {
            let connected = status
                .profiles
                .iter()
                .filter(|hub| matches!(hub.connection, shared::ConnectionState::Connected { .. }));
            connected.count() == count
        });
        timeout(PATIENCE, connected).await.unwrap().unwrap();
    }

    /// The list as an app gets it.
    async fn devices(&self) -> DeviceList {
        let response = self
            .service
            .list_devices(Request::new(v1::ListDevicesRequest {}))
            .await
            .unwrap()
            .into_inner();
        match response.result.unwrap() {
            v1::list_devices_response::Result::Devices(list) => list.try_into().unwrap(),
            v1::list_devices_response::Result::Error(error) => panic!("{error:?}"),
        }
    }

    fn saved(&self) -> Saved {
        self.store.load().unwrap()
    }
}

/// Waits until `check` holds.
async fn until(what: &str, mut check: impl FnMut() -> bool) {
    let holds = async {
        while !check() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(PATIENCE, holds)
        .await
        .unwrap_or_else(|_| panic!("{what} did not happen"));
}

#[tokio::test]
async fn test_both_hubs_peers_are_one_list_and_a_proven_device_one_entry() {
    let lab = Lab::new().await;
    lab.home.add_device("s26", 60, 1);
    lab.office.add_device("royalphone", 61, 1);
    lab.office.add_device("build-02", 62, 2);

    let list = lab.devices().await;

    let hubs: Vec<_> = list
        .hubs
        .iter()
        .map(|hub| (hub.name.as_str(), hub.listing))
        .collect();
    assert_eq!(
        hubs,
        [
            ("home", HubListing::Current),
            ("office", HubListing::Current)
        ]
    );
    let places = |name: &str| -> Vec<(String, String)> {
        list.devices
            .iter()
            .filter(|device| device.name.as_str() == name)
            .flat_map(|device| &device.addresses)
            .map(|place| (place.peer.name().to_string(), place.address.to_string()))
            .collect()
    };
    let place = |name: &str, address: &str| (name.to_owned(), address.to_owned());
    assert_eq!(
        places("s26"),
        [
            place("s26", "10.66.0.60"),
            place("royalphone", "10.67.0.61")
        ]
    );
    assert!(places("royalphone").is_empty());
    assert_eq!(places("build-02"), [place("build-02", "10.67.0.62")]);
    let desks = list
        .devices
        .iter()
        .filter(|device| device.name.as_str() == "desk-01")
        .count();
    assert_eq!(desks, 2, "one name on two hubs, with no proof");
    assert!(places("this-device").is_empty() && places("work-device").is_empty());
}

#[tokio::test]
async fn test_a_device_with_two_hubs_proves_itself_to_both_and_withdraws_back_at_one() {
    let lab = Lab::new().await;
    let _identity = lab.service.spawn_identity();
    until("both hubs learning the device", || {
        lab.home.own_proof().is_some() && lab.office.own_proof().is_some()
    })
    .await;

    let on_home = lab.home.own_proof().unwrap().device(lab.home.id);
    let on_office = lab.office.own_proof().unwrap().device(lab.office.id);
    assert!(on_home.is_some());
    assert_eq!(on_home, on_office);
    let key = lab.saved().device_key.expect("the key is kept");
    assert_eq!(Some(key.id()), on_home);

    lab.service.remove_profile("office").await.unwrap();

    until("home forgetting the device", || {
        lab.home.own_proof().is_none()
    })
    .await;
    until("the key going", || lab.saved().device_key.is_none()).await;
}

#[tokio::test]
async fn test_a_subnet_published_on_a_hub_that_is_not_selected_is_routed_without_a_new_exit() {
    let lab = Lab::new().await;
    let subnet = "192.168.77.0/24".parse().unwrap();
    let mut conn = lab.office.pool.get().unwrap();
    add_peer(&mut conn, "nas-09", 70, &["192.168.77.0/24"]);
    let link = lab.tunnel.slot(Slot::new(1).unwrap());
    let exit = Arc::clone(&lab.transport.fresh_ones()[0]);
    let dials = exit.connects().len();
    let (downs, home_downs) = (link.downs(), lab.tunnel.downs());
    assert_eq!(link.link().unwrap().subnets, []);

    let _sync = lab.service.spawn_sync();

    until("office's subnet getting its route", || {
        link.link().is_some_and(|link| link.subnets == [subnet])
    })
    .await;
    let spec = link.link().unwrap();
    assert!(spec.peers[0].allowed.contains(&subnet));
    assert_eq!(link.downs(), downs + 1, "the link alone was replaced");
    assert_eq!(lab.transport.fresh_ones().len(), 1);
    assert_eq!(
        exit.connects().len(),
        dials,
        "the exit was not dialed again"
    );
    until("the route being saved", || {
        lab.saved().profiles[0].profile.lan_routes.contains(&subnet)
    })
    .await;
    assert_eq!(lab.tunnel.downs(), home_downs, "home's link is left alone");
}

#[tokio::test]
async fn test_a_device_with_one_hub_tells_it_nothing() {
    let lab = Lab::new().await;
    lab.service.remove_profile("office").await.unwrap();
    let _identity = lab.service.spawn_identity();
    lab.until_connected(1).await;

    sleep(Duration::from_millis(300)).await;

    assert_eq!(lab.home.own_proof(), None);
    assert_eq!(lab.saved().device_key, None);
}

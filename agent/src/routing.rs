//! The real router behind the agent's [`Router`] trait (M2.8): `router::Router`, its exit over the
//! in-process transport, and its events as signals.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
};

use overlay_core::RouterPlan;
use router::{AppFailure, AppGroup, AppPaths, PeerNaming, PhysicalPath};
use shared::{DomainName, ProfileId, peer_names::PeerNames};
use tokio::{
    io::{ReadHalf, WriteHalf},
    runtime::{Handle, RuntimeFlavor},
    sync::{mpsc, watch},
    task::block_in_place,
};
use transport::{
    Client, MAX_DATAGRAM, SecureStream, Stream, Target, TargetHost, UdpReceiver, UdpSender,
};

use crate::{
    exit::adapter_bind,
    parts::{BackendError, OverlayInterface, OverlayPlatform, PlaceError, Router, Signal},
};

/// The router's way through the exit that is connected.
#[derive(Debug, Clone)]
pub struct VpnExit(Client);

impl VpnExit {
    pub fn new(client: Client) -> Self {
        Self(client)
    }
}

/// The sending half of a UDP flow through the exit.
pub struct VpnSender(UdpSender<WriteHalf<Stream>>);

/// The receiving half of a UDP flow through the exit.
pub struct VpnReceiver(UdpReceiver<ReadHalf<Stream>>);

impl router::Exit for VpnExit {
    type Stream = Stream;
    type Tls = SecureStream;
    type Sender = VpnSender;
    type Receiver = VpnReceiver;

    const MAX_DATAGRAM: usize = MAX_DATAGRAM;

    fn through(&self, adapter: u32) -> Self {
        Self(self.0.through(adapter_bind(adapter)))
    }

    async fn connect_tcp(&self, target: &router::Target) -> io::Result<Stream> {
        Ok(self.0.connect_tcp(&transport_target(target)).await?)
    }

    async fn connect_tls(&self, target: SocketAddrV4, name: &str) -> io::Result<SecureStream> {
        let target = Target::from(SocketAddr::V4(target));
        Ok(self.0.connect_tls(&target, name).await?)
    }

    async fn connect_udp(&self, target: &router::Target) -> io::Result<(VpnSender, VpnReceiver)> {
        let (sender, receiver) = self.0.connect_udp(transport_target(target)).await?;
        Ok((VpnSender(sender), VpnReceiver(receiver)))
    }
}

impl router::DatagramSender for VpnSender {
    async fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        self.0.send(payload).await
    }
}

impl router::DatagramReceiver for VpnReceiver {
    async fn recv(&mut self, out: &mut [u8]) -> io::Result<Option<usize>> {
        self.0.recv(out).await
    }
}

fn transport_target(target: &router::Target) -> Target {
    match target {
        router::Target::Address(address) => Target::from(SocketAddr::V4(*address)),
        router::Target::Name(name, port) => Target {
            host: TargetHost::Domain(name.clone()),
            port: *port,
        },
    }
}

impl<P: OverlayPlatform, E: router::Exit> Router for router::Router<P, E> {
    type Exit = E;

    fn set_exits(&self, exits: Vec<(ProfileId, E)>) {
        router::Router::set_exits(self, exits);
    }

    async fn apply(&self, plan: &RouterPlan) -> Result<(), BackendError> {
        router::Router::apply(self, plan)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    async fn hand_over(&self) -> Result<(), BackendError> {
        router::Router::hand_over(self)
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    fn tun_up(&self) -> Option<bool> {
        router::Router::tun_up(self)
    }

    async fn resolve(&self, name: &DomainName) -> Result<Ipv4Addr, BackendError> {
        router::Router::resolve(self, name.as_str())
            .await
            .map_err(|error| BackendError::new(described(&error)))
    }

    fn physical(&self) -> PhysicalPath {
        router::Router::physical(self)
    }

    async fn set_adapter(&self, index: Option<u32>) {
        router::Router::platform(self).set_adapter(index);
    }

    fn set_peer_names(&self, names: PeerNames) {
        router::Router::set_peer_names(self, names);
    }

    fn peer_naming(&self) -> PeerNaming {
        router::Platform::peer_naming(router::Router::platform(self))
    }

    fn set_app_paths(&self, paths: AppPaths) {
        router::Router::set_app_paths(self, paths);
    }

    fn app_failures(&self) -> Vec<AppFailure> {
        router::Router::app_failures(self)
    }

    async fn place_process(&self, pid: u32, uid: u32, group: AppGroup) -> Result<(), PlaceError> {
        let platform = router::Router::platform(self);
        // The cgroup's file and the table are quick; a reload of the table starts a program,
        // where the runtime is told as for the interface below.
        let placed = match Handle::current().runtime_flavor() {
            RuntimeFlavor::MultiThread => {
                block_in_place(|| platform.place_process(pid, uid, group))
            }
            _ => platform.place_process(pid, uid, group),
        };
        placed.map_err(|error| match error.kind() {
            io::ErrorKind::PermissionDenied => PlaceError::UnknownCaller,
            _ => PlaceError::Failed(BackendError::new(described(&error))),
        })
    }

    async fn set_overlay_interface(&self, interface: Option<OverlayInterface>) {
        let platform = router::Router::platform(self);
        // Windows changes routes meanwhile, which may take its time: the runtime is told, where
        // it has threads to spare for it.
        match Handle::current().runtime_flavor() {
            RuntimeFlavor::MultiThread => {
                block_in_place(|| platform.set_overlay_interface(interface));
            }
            _ => platform.set_overlay_interface(interface),
        }
    }
}

/// An error with what caused it, for the agent's log.
pub(crate) fn described(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        text.push_str(": ");
        text.push_str(&error.to_string());
        source = error.source();
    }
    text
}

/// Passes the router's events to the agent until either side ends.
pub async fn relay_router_events(
    mut events: mpsc::Receiver<router::Event>,
    signals: mpsc::Sender<Signal>,
) {
    while let Some(event) = events.recv().await {
        let signal = match event {
            router::Event::TunLost => Signal::TunLost,
            router::Event::AppPathsChanged => Signal::AppPathsChanged,
            _ => continue,
        };
        if signals.send(signal).await.is_err() {
            return;
        }
    }
}

/// Tells the agent of each change of the physical path, until either side ends.
pub async fn relay_network_changes(
    mut changes: watch::Receiver<PhysicalPath>,
    signals: mpsc::Sender<Signal>,
) {
    while changes.changed().await.is_ok() {
        if signals.send(Signal::NetworkChanged).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use overlay_core::{Mode, RouterInput, TunnelState, WhenDown};
    use router::{
        Device, Exit, NetworkConfig, PacketIo, Platform, TunConfig, Wake,
        socket2::{Domain, Socket},
    };
    use shared::RuleLists;

    use super::*;

    /// A platform that refuses to open a TUN.
    struct NoTun;

    enum NoDevice {}

    impl PacketIo for NoDevice {
        fn try_recv(&mut self, _buf: &mut [u8]) -> io::Result<Option<usize>> {
            match *self {}
        }

        fn send(&mut self, _packet: &[u8]) -> io::Result<()> {
            match *self {}
        }

        fn wait(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
            match *self {}
        }
    }

    impl Device for NoDevice {
        fn waker(&self) -> Arc<dyn Wake> {
            match *self {}
        }
    }

    impl Platform for NoTun {
        type Device = NoDevice;

        async fn open(&self, _tun: &TunConfig) -> io::Result<NoDevice> {
            Err(io::Error::other("not elevated"))
        }

        async fn configure(&self, _wanted: &NetworkConfig) -> io::Result<()> {
            Ok(())
        }

        async fn clear(&self) -> io::Result<()> {
            Ok(())
        }

        async fn sweep(&self) -> io::Result<()> {
            Ok(())
        }

        fn bind(&self, _socket: &Socket, _domain: Domain) -> io::Result<()> {
            Ok(())
        }

        fn resolvers(&self) -> Vec<SocketAddr> {
            Vec::new()
        }

        fn physical(&self) -> watch::Receiver<PhysicalPath> {
            watch::channel(PhysicalPath::default()).1
        }
    }

    impl OverlayPlatform for NoTun {
        fn set_overlay_interface(&self, _interface: Option<OverlayInterface>) {}
    }

    fn plan(mode: Mode) -> RouterPlan {
        RouterPlan::new(RouterInput {
            lists: &RuleLists::new(),
            mode,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: None,
            others_up: &[],
            hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
            pins: &[],
            apps_capture_all: false,
        })
    }

    #[tokio::test]
    async fn test_router_trait_drives_the_crate_and_explains_refusals() {
        let (events, _receiver) = mpsc::channel(1);
        let exit = VpnExit::new(Client::new(None));
        let router = router::Router::new(NoTun, exit, events);

        Router::apply(&router, &plan(Mode::Off)).await.unwrap();
        assert_eq!(Router::tun_up(&router), None);
        let refused = Router::apply(&router, &plan(Mode::Full)).await;
        assert_eq!(
            refused.unwrap_err().to_string(),
            "opening the TUN failed: not elevated"
        );
        assert_eq!(Router::tun_up(&router), Some(false));
        let name = "edge.example".parse().unwrap();
        assert!(Router::resolve(&router, &name).await.is_err());
    }

    #[tokio::test]
    async fn test_a_platform_that_marks_no_application_places_no_process() {
        let (events, _receiver) = mpsc::channel(1);
        let router = router::Router::new(NoTun, VpnExit::new(Client::new(None)), events);

        let refused = Router::place_process(&router, 1, 1000, AppGroup::Never).await;

        let Err(PlaceError::Failed(error)) = refused else {
            panic!("{refused:?}");
        };
        assert!(error.to_string().contains("unsupported"), "{error}");
    }

    #[tokio::test]
    async fn test_exit_dials_fail_while_nothing_is_connected() {
        let exit = VpnExit::new(Client::new(None));
        let target = router::Target::Name("example.com".to_owned(), 443);

        let tcp = exit.connect_tcp(&target).await;
        let udp = exit.connect_udp(&target).await;
        let tls = exit
            .connect_tls(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 443), "example.com")
            .await;

        for error in [tcp.err(), udp.err(), tls.err()] {
            assert_eq!(error.unwrap().kind(), io::ErrorKind::NotConnected);
        }
    }

    #[test]
    fn test_transport_target_keeps_names_and_addresses() {
        let address = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
        let name = router::Target::Name("example.com".to_owned(), 80);

        assert_eq!(
            transport_target(&router::Target::Address(address)),
            Target::from(SocketAddr::V4(address))
        );
        assert_eq!(transport_target(&name).to_string(), "example.com:80");
    }

    #[tokio::test]
    async fn test_relay_turns_a_lost_tun_into_its_signal() {
        let (event_tx, events) = mpsc::channel(1);
        let (signal_tx, mut signals) = mpsc::channel(1);
        event_tx.send(router::Event::TunLost).await.unwrap();
        drop(event_tx);

        relay_router_events(events, signal_tx).await;

        assert_eq!(signals.recv().await, Some(Signal::TunLost));
        assert_eq!(signals.recv().await, None);
    }

    #[tokio::test]
    async fn test_relay_turns_a_path_change_into_its_signal() {
        let (path, changes) = watch::channel(PhysicalPath::default());
        let (signal_tx, mut signals) = mpsc::channel(1);
        let relay = tokio::spawn(relay_network_changes(changes, signal_tx));

        path.send_replace(PhysicalPath {
            v4: Some(router::PathLink {
                name: "en0".to_owned(),
                index: 4,
                gateway: Some(Ipv4Addr::new(192, 168, 1, 1).into()),
            }),
            v6: None,
        });

        assert_eq!(signals.recv().await, Some(Signal::NetworkChanged));
        drop(path);
        relay.await.unwrap();
    }
}

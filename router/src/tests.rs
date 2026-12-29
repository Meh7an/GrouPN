//! The whole router on an in-memory TUN: real packets through each mode, up and down, both lists.

use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    num::NonZeroU16,
    sync::{
        Arc, Once,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use overlay_core::{Mode, RouterInput, RouterPlan, ServicePin, TunnelState, WhenDown};
use shared::{
    DeviceKind, DomainMatch, HostNumber, Peer, ProfileId, Protocol, RoutingRule, RuleListKind,
    RuleLists, WgPublicKey,
    device_list::{DeviceAddress, ProvenPeer},
    peer_names::{NamedHub, NamedPeer, PeerNames},
};
use simple_dns::{RCODE, TYPE};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
    sync::mpsc,
    time::timeout,
};

use crate::{
    AppFailure, AppPaths, Error, Event, Limits, Marking, Router, TUN, Toward,
    core::UDP_QUIET,
    dns,
    fake::{Asked, DOH_ANSWER, FakeExit, FakePlatform, Host, Outcome, PROFILE, VPN},
    net::Target,
    packet,
    platform::{AppGroup, DnsCapture, NetworkConfig, PeerNaming},
};

const DIRECT: &[u8] = b"direct";
/// A public address no list names.
const PUBLIC: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
const SHORT: Duration = Duration::from_millis(300);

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

/// The lists most tests use: a name and a network on *always*, a name and loopback on *never*.
fn sample() -> RuleLists {
    lists(
        &["always.example", "198.51.100.0/24"],
        &["never.example", "127.0.0.1"],
    )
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
        exit: Some(PROFILE),
        others_up: &[],
        hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
        pins,
        apps_capture_all: false,
    })
}

struct Rig {
    router: Router<Arc<FakePlatform>, FakeExit>,
    platform: Arc<FakePlatform>,
    exit: FakeExit,
    events: mpsc::Receiver<Event>,
    /// The port a direct TCP and UDP server listen on, on loopback.
    port: u16,
}

impl Rig {
    async fn new() -> Self {
        Self::with_limits(Limits::DESKTOP).await
    }

    async fn with_limits(limits: Limits) -> Self {
        let platform = Arc::new(FakePlatform::default());
        platform.set_resolver(resolver().await);
        let exit = FakeExit::default();
        let (sender, events) = mpsc::channel(4);
        Self {
            router: Router::new(Arc::clone(&platform), exit.clone(), sender).with_limits(limits),
            platform,
            exit,
            events,
            port: direct_server().await,
        }
    }

    async fn applied(plan: &RouterPlan) -> Self {
        let rig = Self::new().await;
        rig.router.apply(plan).await.unwrap();
        rig
    }

    fn opens(&self) -> usize {
        let asked = self.platform.asked();
        asked.iter().filter(|asked| **asked == Asked::Open).count()
    }

    fn vpn_reply(payload: &[u8]) -> Vec<u8> {
        [VPN, payload].concat()
    }

    /// Sends a TCP request to `address` and expects it through the exit.
    fn through_exit(&self, host: &mut Host, address: Ipv4Addr, target: Target) {
        let reply = Self::vpn_reply(b"ping");
        let got = host.fetch(SocketAddrV4::new(address, self.port), b"ping", reply.len());
        assert_eq!(got, Outcome::Data(reply));
        assert_eq!(self.exit.targets().last(), Some(&target));
    }

    fn direct(&self, host: &mut Host, address: Ipv4Addr) {
        let dials = self.exit.targets().len();
        let target = SocketAddrV4::new(address, self.port);
        let got = host.fetch(target, b"ping", DIRECT.len());
        assert_eq!(got, Outcome::Data(DIRECT.to_vec()));
        assert_eq!(self.exit.targets().len(), dials, "nothing went to the exit");
    }

    fn name(&self, name: &str) -> Target {
        Target::Name(name.to_owned(), self.port)
    }

    fn address(&self, address: Ipv4Addr) -> Target {
        Target::Address(SocketAddrV4::new(address, self.port))
    }
}

/// A resolver that answers every name with loopback; its address.
async fn resolver() -> SocketAddr {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = [0; 1500];
        while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
            let reply = dns::tests::upstream_reply(&buffer[..len], Ipv4Addr::LOCALHOST);
            let _ = socket.send_to(&reply, from).await;
        }
    });
    address
}

/// TCP and UDP servers on one loopback port that answer everything with [`DIRECT`].
async fn direct_server() -> u16 {
    loop {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let Ok(socket) = UdpSocket::bind(address).await else {
            continue;
        };
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buffer = [0; 64];
                    if stream.read(&mut buffer).await? > 0 {
                        stream.write_all(DIRECT).await?;
                    }
                    Ok::<_, std::io::Error>(())
                });
            }
        });
        tokio::spawn(async move {
            let mut buffer = [0; 1500];
            while let Ok((_, from)) = socket.recv_from(&mut buffer).await {
                let _ = socket.send_to(DIRECT, from).await;
            }
        });
        return address.port();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_up_sends_each_list_its_way_in_every_mode() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&plan(&sample(), mode, TunnelState::Up)).await;
        let mut host = rig.platform.host();
        let always = host.address("www.always.example");
        let never = host.address("never.example");
        assert!(always.octets().starts_with(&[198, 18]), "{mode:?}");

        rig.through_exit(&mut host, always, rig.name("www.always.example"));
        rig.direct(&mut host, never);
        let network = Ipv4Addr::new(198, 51, 100, 7);
        rig.through_exit(&mut host, network, rig.address(network));
        rig.direct(&mut host, Ipv4Addr::LOCALHOST);
        if mode.captures_all() {
            rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
        }
        assert!(rig.platform.binds.load(Ordering::Relaxed) >= 2);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_down_fails_open_and_makes_the_rest_wait_in_every_mode() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&plan(&sample(), mode, TunnelState::Down)).await;
        let mut host = rig.platform.host();
        let always = host.address("always.example");
        let never = host.address("never.example");

        rig.direct(&mut host, always);
        rig.direct(&mut host, never);
        rig.direct(&mut host, Ipv4Addr::LOCALHOST);
        if mode.captures_all() {
            let target = SocketAddrV4::new(PUBLIC, rig.port);
            assert_eq!(host.fetch(target, b"ping", 1), Outcome::Reset, "{mode:?}");
        }
        assert!(rig.exit.targets().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_udp_follows_the_lists_up_and_down() {
    for tunnel in [TunnelState::Up, TunnelState::Down] {
        let rig = Rig::applied(&plan(&sample(), Mode::Full, tunnel)).await;
        let host = rig.platform.host();
        let always = SocketAddrV4::new(host.address("always.example"), rig.port);
        let never = SocketAddrV4::new(host.address("never.example"), rig.port);
        let public = SocketAddrV4::new(PUBLIC, rig.port);

        let through = Some(Rig::vpn_reply(b"ping"));
        let direct = Some(DIRECT.to_vec());
        let up = tunnel == TunnelState::Up;
        let expected = if up { &through } else { &direct };
        assert_eq!(&host.datagram(4001, always, b"ping"), expected);
        assert_eq!(host.datagram(4002, never, b"ping"), direct);
        let waiting = if up { through } else { None };
        assert_eq!(host.datagram(4003, public, b"ping"), waiting);
        if up {
            assert_eq!(rig.exit.targets()[0], rig.name("always.example"));
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_dns_answers_follow_the_mode_and_the_tunnel() {
    for mode in Mode::ALL {
        for tunnel in [TunnelState::Up, TunnelState::Down] {
            let rig = Rig::applied(&plan(&sample(), mode, tunnel)).await;
            let host = rig.platform.host();

            let reply = host.ask("example.com", TYPE::A);

            let addresses = dns::addresses(&reply);
            match (mode.captures_all(), tunnel) {
                (false, _) => assert_eq!(addresses, [Ipv4Addr::LOCALHOST]),
                (true, TunnelState::Up) => assert_eq!(addresses, [DOH_ANSWER]),
                (true, TunnelState::Down) => {
                    assert_eq!(dns::tests::rcode(&reply), RCODE::ServerFailure);
                }
            }
            // A listed name's other records go where its flows go.
            let mail = host.ask("never.example", TYPE::MX);
            assert_eq!(dns::addresses(&mail), [Ipv4Addr::LOCALHOST]);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_dns_takes_any_resolver_address_only_when_all_is_captured() {
    let other = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 53), 53);
    let query = dns::tests::query("example.com", TYPE::A);

    let full = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let reply = full.platform.host().datagram(4001, other, &query).unwrap();
    assert_eq!(dns::addresses(&reply), [DOH_ANSWER]);
    assert!(full.exit.targets().is_empty());

    let off = Rig::applied(&plan(&sample(), Mode::Off, TunnelState::Up)).await;
    let reply = off.platform.host().datagram(4001, other, &query).unwrap();
    assert_eq!(
        reply,
        Rig::vpn_reply(&query),
        "an always address's own flow"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_dns_over_tcp_answers_each_query_on_the_connection() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let handle = host.connect(SocketAddrV4::new(Ipv4Addr::new(9, 9, 9, 9), 53));
    for (name, answer) in [
        ("always.example", Ipv4Addr::new(198, 18, 0, 1)),
        ("example.com", DOH_ANSWER),
    ] {
        let query = dns::tests::query(name, TYPE::A);
        let message = dns::frame(&query).unwrap();

        let Outcome::Data(reply) = host.exchange(handle, &message, query.len() + 2) else {
            panic!("the connection was reset");
        };

        assert_eq!(dns::addresses(&reply[2..]), [answer]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_doh_keeps_its_connection_and_replaces_a_closed_one() {
    let full = plan(&sample(), Mode::Full, TunnelState::Up);
    let kept = Rig::applied(&full).await;
    let host = kept.platform.host();
    for _ in 0..3 {
        assert_eq!(host.address("example.com"), DOH_ANSWER);
    }
    assert_eq!(kept.exit.tls_dials(), 1);

    let closing = Rig::new().await;
    closing.exit.close_after_each_reply();
    closing.router.apply(&full).await.unwrap();
    let host = closing.platform.host();
    for _ in 0..3 {
        assert_eq!(host.address("example.com"), DOH_ANSWER);
    }
    assert_eq!(closing.exit.tls_dials(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_failed_dial_routes_the_flow_as_if_down() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    rig.exit.fail(true);
    let mut host = rig.platform.host();
    let always = host.address("always.example");

    let target = SocketAddrV4::new(always, rig.port);
    let got = host.fetch(target, b"ping", DIRECT.len());
    assert_eq!(got, Outcome::Data(DIRECT.to_vec()));
    let public = SocketAddrV4::new(PUBLIC, rig.port);
    assert_eq!(host.fetch(public, b"ping", 1), Outcome::Reset);
    assert_eq!(host.datagram(4001, target, b"ping"), Some(DIRECT.to_vec()));
    assert_eq!(host.datagram(4002, public, b"ping"), None);
    let reply = host.ask("example.com", TYPE::A);
    assert_eq!(dns::tests::rcode(&reply), RCODE::ServerFailure);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_sniffed_names_decide_flows_by_address() {
    let rules = lists(&["127.0.0.0/8"], &["never.example"]);
    let rig = Rig::applied(&plan(&rules, Mode::Lan, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let target = SocketAddrV4::new(Ipv4Addr::LOCALHOST, rig.port);

    let never = b"GET / HTTP/1.1\r\nHost: never.example\r\n\r\n";
    let got = host.fetch(target, never, DIRECT.len());
    assert_eq!(got, Outcome::Data(DIRECT.to_vec()));

    let other = b"GET / HTTP/1.1\r\nHost: other.example\r\n\r\n";
    let reply = Rig::vpn_reply(other);
    let got = host.fetch(target, other, reply.len());
    assert_eq!(got, Outcome::Data(reply));
    assert_eq!(rig.exit.targets(), [rig.address(Ipv4Addr::LOCALHOST)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_rules_change_resets_moved_flows_and_tunnel_change_resets_none() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let always = host.address("always.example");
    let reply = Rig::vpn_reply(b"ping");
    let moved = host.connect(SocketAddrV4::new(PUBLIC, rig.port));
    let kept = host.connect(SocketAddrV4::new(always, rig.port));
    for handle in [moved, kept] {
        let got = host.exchange(handle, b"ping", reply.len());
        assert_eq!(got, Outcome::Data(reply.clone()));
    }

    rig.router
        .apply(&plan(&sample(), Mode::Full, TunnelState::Down))
        .await
        .unwrap();
    assert!(!host.is_reset(moved));
    assert!(!host.is_reset(kept));

    rig.router
        .apply(&plan(&sample(), Mode::Full, TunnelState::Up))
        .await
        .unwrap();
    let mut rules = sample();
    let rule = RoutingRule::parse("203.0.113.7", DomainMatch::WithSubdomains).unwrap();
    rules.add(RuleListKind::Never, rule).unwrap();
    rig.router
        .apply(&plan(&rules, Mode::Full, TunnelState::Up))
        .await
        .unwrap();
    assert!(host.is_reset(moved));
    assert_eq!(
        host.exchange(kept, b"ping", 4),
        Outcome::Data(b"ping".to_vec())
    );
    assert_eq!(rig.opens(), 1, "the TUN stayed open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_plans_configure_the_platform_once_per_change() {
    let rig = Rig::applied(&plan(&sample(), Mode::Off, TunnelState::Up)).await;
    rig.router
        .apply(&plan(&sample(), Mode::Off, TunnelState::Down))
        .await
        .unwrap();
    rig.router
        .apply(&plan(&sample(), Mode::Full, TunnelState::Up))
        .await
        .unwrap();
    assert_eq!(rig.router.tun_up(), Some(true));
    rig.router
        .apply(&plan(&RuleLists::new(), Mode::Off, TunnelState::Up))
        .await
        .unwrap();
    assert_eq!(rig.router.tun_up(), None);

    let asked = rig.platform.asked();
    let [
        Asked::Sweep,
        Asked::Open,
        Asked::Configure(off),
        Asked::Configure(full),
        Asked::Clear,
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    let texts =
        |networks: &[crate::Network]| networks.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(texts(&off.tun_routes), ["198.51.100.0/24", "198.18.0.0/16"]);
    let names = vec!["always.example".to_owned(), "never.example".to_owned()];
    assert_eq!(off.dns, DnsCapture::Names(names));
    assert_eq!(full.dns, DnsCapture::All);
    assert!(texts(&full.tun_routes).contains(&"8000::/1".to_owned()));
    assert_eq!(
        texts(&full.excluded_routes),
        ["203.0.113.10/32", "127.0.0.1/32"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_hand_over_leaves_routes_and_reports_no_loss() {
    let full = plan(&sample(), Mode::Full, TunnelState::Up);
    let mut rig = Rig::applied(&full).await;

    rig.router.hand_over().await.unwrap();
    rig.router.hand_over().await.unwrap();

    assert_eq!(rig.router.tun_up(), None);
    let asked = rig.platform.asked();
    assert_eq!(asked.last(), Some(&Asked::HandOver));
    assert!(!asked.contains(&Asked::Clear), "{asked:?}");
    assert_eq!(
        asked
            .iter()
            .filter(|asked| **asked == Asked::HandOver)
            .count(),
        1
    );
    assert!(rig.events.try_recv().is_err(), "a hand-over is not a loss");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_kept_tun_is_opened_instead_of_swept() {
    let rig = Rig::new().await;
    rig.platform.kept.store(true, Ordering::Relaxed);

    rig.router
        .apply(&plan(&sample(), Mode::Full, TunnelState::Up))
        .await
        .unwrap();

    let asked = rig.platform.asked();
    assert!(
        matches!(
            asked.as_slice(),
            [Asked::Kept, Asked::Open, Asked::Configure(_)]
        ),
        "{asked:?}"
    );
    assert_eq!(rig.router.tun_up(), Some(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_kept_tun_a_plan_does_not_need_is_cleared() {
    let rig = Rig::new().await;
    rig.platform.kept.store(true, Ordering::Relaxed);
    let empty = plan(&RuleLists::new(), Mode::Off, TunnelState::Up);

    rig.router.apply(&empty).await.unwrap();
    rig.router.apply(&empty).await.unwrap();

    assert_eq!(rig.platform.asked(), [Asked::Kept, Asked::Clear]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_fake_addresses_survive_the_tun() {
    let off = plan(&sample(), Mode::Off, TunnelState::Up);
    let rig = Rig::applied(&off).await;
    let first = rig.platform.host().address("b.always.example");
    let empty = plan(&RuleLists::new(), Mode::Off, TunnelState::Up);
    rig.router.apply(&empty).await.unwrap();

    rig.router.apply(&off).await.unwrap();

    assert_eq!(rig.opens(), 2);
    let host = rig.platform.host();
    host.address("a.always.example");
    assert_eq!(host.address("b.always.example"), first);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_stale_fake_address_is_refused() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let stale = SocketAddrV4::new(Ipv4Addr::new(198, 18, 9, 9), rig.port);

    assert_eq!(host.fetch(stale, b"ping", 1), Outcome::Reset);
    assert_eq!(host.datagram(4001, stale, b"ping"), None);
    assert!(rig.exit.targets().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_lost_tun_is_reported_and_opened_again() {
    let full = plan(&sample(), Mode::Full, TunnelState::Up);
    let mut rig = Rig::applied(&full).await;

    rig.platform.break_tun();

    let event = timeout(Duration::from_secs(5), rig.events.recv()).await;
    assert_eq!(event, Ok(Some(Event::TunLost)));
    assert_eq!(rig.router.tun_up(), Some(false));
    rig.router.apply(&full).await.unwrap();
    assert_eq!(rig.router.tun_up(), Some(true));
    assert_eq!(rig.opens(), 2);
    let mut host = rig.platform.host();
    rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
    let empty = plan(&RuleLists::new(), Mode::Off, TunnelState::Up);
    rig.router.apply(&empty).await.unwrap();
    assert!(rig.events.try_recv().is_err(), "a stop is not a loss");
}

/// What the platform was asked between the TUN's loss and its reopening, and after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_lost_tun_resets_the_platform_and_never_clears_it() {
    let mut rig = marking_rig().await;
    let plan = plan(&app_rules(), Mode::Full, TunnelState::Up);
    rig.router.apply(&plan).await.unwrap();
    rig.platform.break_tun();
    let event = timeout(Duration::from_secs(5), rig.events.recv()).await;
    assert_eq!(event, Ok(Some(Event::TunLost)));

    rig.router.apply(&plan).await.unwrap();

    let asked = rig.platform.asked();
    assert!(!asked.contains(&Asked::Clear), "{asked:?}");
    let reset = asked.iter().position(|asked| *asked == Asked::Reset);
    let open = asked.iter().rposition(|asked| *asked == Asked::Open);
    assert!(
        reset < open,
        "the reset comes before the TUN opens again: {asked:?}"
    );
    assert!(
        matches!(asked.last(), Some(Asked::Configure(wanted))
        if wanted.app_marks.need_tun()),
        "the marks are configured again: {asked:?}"
    );
    assert_eq!(rig.platform.released.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_plan_that_needs_no_tun_and_a_release_still_clear_everything() {
    let rig = marking_rig().await;
    rig.router
        .apply(&plan(&app_rules(), Mode::Full, TunnelState::Up))
        .await
        .unwrap();

    rig.router
        .apply(&plan(&RuleLists::new(), Mode::Off, TunnelState::Up))
        .await
        .unwrap();

    let asked = rig.platform.asked();
    assert_eq!(asked.last(), Some(&Asked::Clear), "{asked:?}");
    assert!(!asked.contains(&Asked::Reset));
    assert_eq!(rig.platform.released.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_refused_platform_leaves_nothing_behind() {
    let full = plan(&sample(), Mode::Full, TunnelState::Up);
    let rig = Rig::new().await;
    rig.platform.refuse_open.store(true, Ordering::Relaxed);
    assert!(matches!(rig.router.apply(&full).await, Err(Error::Open(_))));
    assert_eq!(rig.router.tun_up(), Some(false));
    rig.platform.refuse_open.store(false, Ordering::Relaxed);
    rig.platform.refuse_configure.store(true, Ordering::Relaxed);

    assert!(matches!(
        rig.router.apply(&full).await,
        Err(Error::Configure(_))
    ));

    assert_eq!(rig.router.tun_up(), Some(false));
    assert_eq!(
        rig.platform.asked().last(),
        Some(&Asked::Reset),
        "the agent applies the plan again, so the TUN resets"
    );
    rig.platform
        .refuse_configure
        .store(false, Ordering::Relaxed);

    rig.router.apply(&full).await.unwrap();
    assert_eq!(rig.router.tun_up(), Some(true));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_ipv6_is_refused_at_once_but_dns_is_answered() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let host = rig.platform.host();
    let limit = Duration::from_secs(5);

    host.send_packet(packet::tests::syn_v6(443));
    assert!(host.packet(limit, |packet| is_tcp(packet, RST)).is_some());
    host.send_packet(packet::tests::datagram_v6(443, b"quic"));
    let icmp = host.packet(limit, |packet| (packet[6] == ICMPV6).then_some(packet[40]));
    assert_eq!(icmp, Some(1), "destination unreachable");

    let query = dns::tests::query("always.example", TYPE::A);
    host.send_packet(packet::tests::datagram_v6(53, &query));
    let reply = host.packet(limit, |packet| {
        packet::parse(packet).map(|datagram| datagram.payload.to_vec())
    });
    let expected = [Ipv4Addr::new(198, 18, 0, 1)];
    assert_eq!(dns::addresses(&reply.unwrap()), expected);
    host.send_packet(packet::tests::syn_v6(53));
    assert!(
        host.packet(limit, |packet| is_tcp(packet, SYN | ACK))
            .is_some()
    );
}

const ICMPV6: u8 = 58;
const TCP: u8 = 6;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;

/// Whether an IPv6 packet is a TCP segment with `flags`.
fn is_tcp(packet: &[u8], flags: u8) -> Option<()> {
    (packet[6] == TCP && packet[40 + 13] & flags == flags).then_some(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_noise_and_the_tuns_own_subnet_open_no_flow() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let client = SocketAddr::from((TUN.address, 5353));
    for target in [
        Ipv4Addr::new(224, 0, 0, 251),
        Ipv4Addr::BROADCAST,
        Ipv4Addr::new(198, 19, 0, 3),
        TUN.resolver,
    ] {
        let packet = packet::build(client, (target, 5353).into(), b"noise").unwrap();
        host.send_packet(packet);
    }

    assert!(host.packet(SHORT, |_| Some(())).is_none());
    let own = SocketAddrV4::new(TUN.resolver, 80);
    assert_eq!(host.fetch(own, b"ping", 1), Outcome::Reset);
    assert!(rig.exit.targets().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_oversized_datagrams_are_dropped_and_counted() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let host = rig.platform.host();
    let public = SocketAddrV4::new(PUBLIC, rig.port);
    let client = SocketAddr::from((TUN.address, 4001));
    let long = packet::build(client, public.into(), &[0; 1001]).unwrap();

    host.send_packet(long);

    assert_eq!(
        host.datagram(4001, public, b"ping"),
        Some(Rig::vpn_reply(b"ping"))
    );
    let dropped = rig.router.core().counters.oversized.load(Ordering::Relaxed);
    assert_eq!(dropped, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_udp_flows_past_the_limit_replace_the_oldest_quiet_one() {
    for most in [Limits::DESKTOP.max_udp_flows, 3] {
        let rig = Rig::with_limits(Limits {
            max_udp_flows: most,
            ..Limits::DESKTOP
        })
        .await;
        let plan = plan(&sample(), Mode::Full, TunnelState::Up);
        rig.router.apply(&plan).await.unwrap();
        let host = rig.platform.host();
        let public = SocketAddrV4::new(PUBLIC, rig.port);
        for port in 0..=most {
            if port == most {
                std::thread::sleep(UDP_QUIET);
            }
            let port = 10_000 + u16::try_from(port).unwrap();
            assert!(host.datagram(port, public, b"ping").is_some());
        }

        let evicted = rig.router.core().counters.evicted.load(Ordering::Relaxed);
        assert_eq!(evicted, 1, "{most} at most");
        assert_eq!(rig.exit.targets().len(), most + 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_busy_udp_flow_keeps_its_place_from_a_new_one() {
    let rig = Rig::with_limits(Limits {
        max_udp_flows: 2,
        ..Limits::DESKTOP
    })
    .await;
    let plan = plan(&sample(), Mode::Full, TunnelState::Up);
    rig.router.apply(&plan).await.unwrap();
    let host = rig.platform.host();
    let public = SocketAddrV4::new(PUBLIC, rig.port);

    for _ in 0..5 {
        for port in [4001, 4002] {
            assert!(host.datagram(port, public, b"ping").is_some());
        }
        let client = SocketAddr::from((TUN.address, 4003));
        host.send_packet(packet::build(client, public.into(), b"ping").unwrap());
    }

    let evicted = rig.router.core().counters.evicted.load(Ordering::Relaxed);
    assert_eq!(evicted, 0);
    assert_eq!(rig.exit.targets().len(), 2, "no flow was dialed anew");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_without_room_open_flows_go_on_and_new_ones_wait() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = rig.platform.host();
    let public = SocketAddrV4::new(PUBLIC, rig.port);
    let reply = Rig::vpn_reply(b"ping");
    let open = host.connect(public);
    assert_eq!(
        host.exchange(open, b"ping", reply.len()),
        Outcome::Data(reply)
    );
    assert!(host.datagram(4001, public, b"ping").is_some());

    rig.platform.full.store(true, Ordering::Relaxed);
    let refused = host.connect(public);
    let started = std::time::Instant::now();
    while started.elapsed() < SHORT {
        host.step();
    }
    assert!(!host.socket(refused).may_send());
    assert_eq!(
        host.exchange(open, b"more", 4),
        Outcome::Data(b"more".to_vec())
    );
    std::thread::sleep(UDP_QUIET);
    assert!(host.datagram(4002, public, b"ping").is_some());
    let evicted = rig.router.core().counters.evicted.load(Ordering::Relaxed);
    assert_eq!(
        evicted, 1,
        "a new UDP flow takes the oldest quiet one's place"
    );

    // The client sends its SYN again by itself.
    rig.platform.full.store(false, Ordering::Relaxed);
    host.until(|host| host.socket(refused).may_send().then_some(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_vpn_flow_takes_its_profiles_exit_and_one_without_an_exit_waits() {
    let rig = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let own = FakeExit::default();
    rig.router.set_exits(vec![(PROFILE, own.clone())]);
    let mut host = rig.platform.host();
    let target = SocketAddrV4::new(PUBLIC, rig.port);

    let got = host.fetch(target, b"ping", Rig::vpn_reply(b"ping").len());

    assert_eq!(got, Outcome::Data(Rig::vpn_reply(b"ping")));
    assert_eq!(own.targets(), [rig.address(PUBLIC)]);
    assert!(rig.exit.targets().is_empty());

    let other = ProfileId::from_hub_key(WgPublicKey::from_bytes([9; 32]));
    rig.router.set_exits(vec![(other, own.clone())]);
    assert_eq!(host.fetch(target, b"ping", 1), Outcome::Reset);
    assert_eq!(own.targets().len(), 1);
    assert!(rig.exit.targets().is_empty());
}

#[tokio::test]
async fn test_resolve_asks_the_physical_resolvers() {
    let rig = Rig::new().await;

    let address = rig.router.resolve("edge.example").await.unwrap();

    assert_eq!(address, Ipv4Addr::LOCALHOST);
    rig.platform
        .set_resolver(SocketAddr::from((Ipv4Addr::LOCALHOST, 1)));
    assert!(rig.router.resolve("edge.example").await.is_err());
}

/// Pins on loopback, which the fake platform's ordinary sockets can reach: the direct server's
/// TCP and UDP port.
fn pins(port: u16, protocols: &[Protocol]) -> Vec<ServicePin> {
    protocols
        .iter()
        .map(|&protocol| ServicePin {
            address: Ipv4Addr::LOCALHOST,
            protocol,
            port: NonZeroU16::new(port).unwrap(),
        })
        .collect()
}

async fn pinned(mode: Mode, tunnel: TunnelState, protocols: &[Protocol]) -> Rig {
    let rig = Rig::new().await;
    let pins = pins(rig.port, protocols);
    let plan = pinned_plan(&RuleLists::new(), mode, tunnel, &pins);
    rig.router.apply(&plan).await.unwrap();
    rig
}

fn binds(rig: &Rig) -> (u32, u32) {
    (
        rig.platform.binds.load(Ordering::Relaxed),
        rig.platform.overlay_binds.load(Ordering::Relaxed),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_pinned_flows_bind_to_wireguard_and_reach_the_service_in_every_state() {
    for mode in Mode::ALL {
        for tunnel in [TunnelState::Up, TunnelState::Down] {
            let rig = pinned(mode, tunnel, &[Protocol::Tcp, Protocol::Udp]).await;
            let mut host = rig.platform.host();
            let service = SocketAddrV4::new(Ipv4Addr::LOCALHOST, rig.port);

            let got = host.fetch(service, b"ping", DIRECT.len());
            assert_eq!(got, Outcome::Data(DIRECT.to_vec()), "{mode:?} {tunnel:?}");
            let reply = host.datagram(4001, service, b"ping");
            assert_eq!(reply, Some(DIRECT.to_vec()), "{mode:?} {tunnel:?}");

            assert_eq!(binds(&rig), (0, 2), "only the overlay bind is used");
            assert!(rig.exit.targets().is_empty(), "a pin never uses the exit");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_pinned_address_refuses_other_ports_and_protocols_and_opens_no_socket() {
    let rig = pinned(Mode::Internet, TunnelState::Up, &[Protocol::Tcp]).await;
    let mut host = rig.platform.host();
    let other_tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let other_udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let tcp_port = other_tcp.local_addr().unwrap().port();
    let udp_port = other_udp.local_addr().unwrap().port();

    let wrong_port = SocketAddrV4::new(Ipv4Addr::LOCALHOST, tcp_port);
    assert_eq!(host.fetch(wrong_port, b"ping", 1), Outcome::Reset);
    let wrong_protocol = SocketAddrV4::new(Ipv4Addr::LOCALHOST, rig.port);
    assert_eq!(host.datagram(4001, wrong_protocol, b"ping"), None);
    let wrong_udp_port = SocketAddrV4::new(Ipv4Addr::LOCALHOST, udp_port);
    assert_eq!(host.datagram(4002, wrong_udp_port, b"ping"), None);

    assert_eq!(binds(&rig), (0, 0), "no socket was made for them");
    assert!(timeout(SHORT, other_tcp.accept()).await.is_err());
    let mut buffer = [0; 16];
    assert!(
        timeout(SHORT, other_udp.recv_from(&mut buffer))
            .await
            .is_err()
    );
    assert!(rig.exit.targets().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_pinned_flow_is_reset_at_once_and_warned_once_when_the_bind_fails() {
    warnings();
    let before = PIN_WARNINGS.load(Ordering::Relaxed);
    let rig = pinned(Mode::Off, TunnelState::Up, &[Protocol::Tcp, Protocol::Udp]).await;
    let mut host = rig.platform.host();
    let service = SocketAddrV4::new(Ipv4Addr::LOCALHOST, rig.port);
    rig.platform.refuse_overlay.store(true, Ordering::Relaxed);

    let started = Instant::now();
    assert_eq!(host.fetch(service, b"ping", 1), Outcome::Reset);
    assert_eq!(host.datagram(4001, service, b"ping"), None);
    assert_eq!(host.fetch(service, b"ping", 1), Outcome::Reset);
    assert!(started.elapsed() < Duration::from_secs(3), "no hang");

    assert_eq!(binds(&rig), (0, 3), "never the physical interface");
    assert_eq!(PIN_WARNINGS.load(Ordering::Relaxed) - before, 1);
    rig.platform.refuse_overlay.store(false, Ordering::Relaxed);
    let got = host.fetch(service, b"ping", DIRECT.len());
    assert_eq!(got, Outcome::Data(DIRECT.to_vec()));
    rig.platform.refuse_overlay.store(true, Ordering::Relaxed);
    assert_eq!(host.fetch(service, b"ping", 1), Outcome::Reset);
    assert_eq!(
        PIN_WARNINGS.load(Ordering::Relaxed) - before,
        2,
        "a new run of failures is reported again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_pinned_dns_port_is_not_taken_by_the_routers_resolver() {
    let rig = Rig::new().await;
    let pin = ServicePin {
        address: Ipv4Addr::LOCALHOST,
        protocol: Protocol::Udp,
        port: NonZeroU16::new(53).unwrap(),
    };
    let plan = pinned_plan(&RuleLists::new(), Mode::Full, TunnelState::Up, &[pin]);
    rig.router.apply(&plan).await.unwrap();
    let host = rig.platform.host();
    let query = dns::tests::query("example.com", TYPE::A);
    let client = SocketAddr::from((TUN.address, 4001));
    let resolver = SocketAddr::from((Ipv4Addr::LOCALHOST, 53));

    // Nothing listens there, so no answer is awaited: only where the datagram went.
    host.send_packet(packet::build(client, resolver, &query).unwrap());
    assert!(host.packet(SHORT, |_| Some(())).is_none());

    assert_eq!(binds(&rig), (0, 1));
    assert_eq!(
        rig.exit.tls_dials(),
        0,
        "nothing was asked through the exit"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_pins_open_the_tun_and_hand_the_platform_their_overlay_routes() {
    let rig = Rig::new().await;
    let pins = pins(rig.port, &[Protocol::Tcp, Protocol::Udp]);
    let plan = pinned_plan(&RuleLists::new(), Mode::Off, TunnelState::Up, &pins);

    rig.router.apply(&plan).await.unwrap();
    rig.router.apply(&plan).await.unwrap();
    assert_eq!(rig.router.tun_up(), Some(true));
    rig.router
        .apply(&pinned_plan(
            &RuleLists::new(),
            Mode::Off,
            TunnelState::Up,
            &[],
        ))
        .await
        .unwrap();
    assert_eq!(rig.router.tun_up(), None);

    let asked = rig.platform.asked();
    let [
        Asked::Sweep,
        Asked::Open,
        Asked::Configure(wanted),
        Asked::Clear,
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    let texts =
        |networks: &[crate::Network]| networks.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(texts(&wanted.tun_routes), ["127.0.0.1/32"]);
    assert_eq!(texts(&wanted.overlay_routes), ["127.0.0.1/32"]);
    assert!(wanted.excluded_routes.is_empty());
    assert_eq!(wanted.dns, DnsCapture::None);
}

/// The names of `royalmac`, which is reached at the returned address, and of `nas`, which is not
/// reached now.
fn peer_names() -> (PeerNames, Ipv4Addr) {
    let address = Ipv4Addr::new(10, 201, 0, 20);
    let peer = |name: &str, host: u8, reached| NamedPeer {
        peer: ProvenPeer {
            place: DeviceAddress {
                hub: PROFILE,
                peer: Peer::new(
                    name.parse().unwrap(),
                    DeviceKind::Node,
                    HostNumber::new(host).unwrap(),
                    Vec::new(),
                )
                .unwrap(),
                address: Ipv4Addr::new(10, 201, 0, host),
                presence: None,
            },
            device: None,
            names: Vec::new(),
        },
        reached,
    };
    let hub = NamedHub {
        name: "home".parse().unwrap(),
        peers: vec![peer("royalmac", 20, true), peer("nas", 24, false)],
    };
    (PeerNames::new(&[hub]), address)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_peers_name_is_answered_here_and_never_asked_of_another_resolver() {
    let (names, address) = peer_names();
    for mode in Mode::ALL {
        for tunnel in [TunnelState::Up, TunnelState::Down] {
            let physical = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let rig = Rig::new().await;
            rig.platform.set_resolver(physical.local_addr().unwrap());
            rig.router.set_peer_names(names.clone());
            rig.router
                .apply(&plan(&sample(), mode, tunnel).with_peer_names(true))
                .await
                .unwrap();
            let host = rig.platform.host();

            for known in [
                "royalmac",
                "RoyalMac",
                "royalmac.groupn.internal",
                "royalmac.home.groupn.internal",
            ] {
                assert_eq!(host.address(known), address, "{mode:?} {known}");
                let v6 = host.ask(known, TYPE::AAAA);
                assert_eq!(dns::tests::rcode(&v6), RCODE::NoError);
                assert!(dns::addresses(&v6).is_empty());
            }
            for missing in [
                "nas",
                "nas.groupn.internal",
                "nas.home.groupn.internal",
                "nosuch.groupn.internal",
                "royalmac.nohub.groupn.internal",
            ] {
                for kind in [TYPE::A, TYPE::AAAA, TYPE::MX] {
                    let reply = host.ask(missing, kind);
                    let case = format!("{mode:?} {missing} {kind:?}");
                    assert_eq!(dns::tests::rcode(&reply), RCODE::NameError, "{case}");
                }
            }

            let mut buffer = [0; 512];
            let asked = physical.try_recv_from(&mut buffer);
            assert!(asked.is_err(), "{mode:?} {tunnel:?}: the home network");
            assert_eq!(rig.exit.tls_dials(), 0, "{mode:?} {tunnel:?}: the hub");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_peer_names_open_the_tun_for_its_resolver_alone_and_close_it_again() {
    let rig = Rig::new().await;
    let lan = plan(&RuleLists::new(), Mode::Lan, TunnelState::Up);

    rig.router
        .apply(&lan.clone().with_peer_names(true))
        .await
        .unwrap();
    assert_eq!(rig.router.tun_up(), Some(true));
    assert_eq!(
        rig.platform.host().address("example.com"),
        Ipv4Addr::LOCALHOST,
        "other names go to the physical network's resolver"
    );
    rig.router.apply(&lan).await.unwrap();
    assert_eq!(rig.router.tun_up(), None);

    let asked = rig.platform.asked();
    let [
        Asked::Sweep,
        Asked::Open,
        Asked::Configure(wanted),
        Asked::Clear,
    ] = asked.as_slice()
    else {
        panic!("{asked:?}");
    };
    assert!(wanted.peer_names && wanted.tun_routes.is_empty());
    assert_eq!(
        wanted.dns,
        DnsCapture::Names(vec!["groupn.internal".to_owned()])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_peer_names_need_no_tun_where_the_platform_has_another_way_or_none() {
    for naming in [PeerNaming::Direct, PeerNaming::Unsupported] {
        let rig = Rig::new().await;
        *rig.platform.naming.lock().unwrap() = Some(naming);

        for (mode, tun) in [(Mode::Lan, None), (Mode::Full, Some(true))] {
            let plan = plan(&RuleLists::new(), mode, TunnelState::Up);
            rig.router.apply(&plan.with_peer_names(true)).await.unwrap();
            assert_eq!(rig.router.tun_up(), tun, "{naming:?} {mode:?}");
        }

        let asked = rig.platform.asked();
        let Some(Asked::Configure(full)) = asked.last() else {
            panic!("{asked:?}");
        };
        assert!(!full.peer_names);
        assert_eq!(full.dns, DnsCapture::All);
    }
}

#[tokio::test]
async fn test_router_lends_the_platform_it_was_made_with() {
    let rig = Rig::new().await;

    assert!(Arc::ptr_eq(rig.router.platform(), &rig.platform));
    rig.router
        .platform()
        .refuse_overlay
        .store(true, Ordering::Relaxed);
    assert!(rig.platform.refuse_overlay.load(Ordering::Relaxed));
}

const ALWAYS_APP: &str = "/apps/always";
const NEVER_APP: &str = "/apps/never";

/// An application rule on each list, a name on each, and a platform that needs the capture.
fn app_rules() -> RuleLists {
    lists(
        &["app:/apps/always", "always.example"],
        &["app:/apps/never", "never.example"],
    )
}

fn app_plan(lists: &RuleLists, mode: Mode) -> RouterPlan {
    RouterPlan::new(RouterInput {
        lists,
        mode,
        tunnel: TunnelState::Up,
        when_down: WhenDown::Wait,
        exit: Some(PROFILE),
        others_up: &[],
        hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
        pins: &[],
        apps_capture_all: true,
    })
}

/// Starts a TCP request from `owner`, whose client port is told to the fake lookup first.
fn from_app(rig: &Rig, host: &mut Host, owner: Option<&str>) {
    if let Some(owner) = owner {
        rig.platform
            .owners
            .set(Protocol::Tcp, host.next_client_port(), owner);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_always_app_goes_through_the_exit_in_every_mode() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&app_plan(&app_rules(), mode)).await;
        let mut host = rig.platform.host();

        from_app(&rig, &mut host, Some(ALWAYS_APP));

        rig.through_exit(
            &mut host,
            Ipv4Addr::LOCALHOST,
            rig.address(Ipv4Addr::LOCALHOST),
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_never_app_stays_direct_even_to_an_always_name_in_every_mode() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&app_plan(&app_rules(), mode)).await;
        let mut host = rig.platform.host();
        let name = host.address("www.always.example");

        from_app(&rig, &mut host, Some(NEVER_APP));

        rig.direct(&mut host, name);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_flow_without_a_known_owner_gets_the_name_rules_and_the_profile() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&app_plan(&app_rules(), mode)).await;
        let mut host = rig.platform.host();
        let always = host.address("www.always.example");
        let never = host.address("never.example");

        rig.through_exit(&mut host, always, rig.name("www.always.example"));
        rig.direct(&mut host, never);
        from_app(&rig, &mut host, Some("/apps/other"));
        rig.direct(&mut host, Ipv4Addr::LOCALHOST);
        if mode.captures_all() {
            rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_app_rules_take_everything_into_the_tun_in_off_and_lan() {
    for mode in [Mode::Off, Mode::Lan] {
        let rig = Rig::applied(&app_plan(&app_rules(), mode)).await;

        let asked = rig.platform.asked();
        let Some(Asked::Configure(wanted)) =
            asked.iter().find(|a| matches!(a, Asked::Configure(_)))
        else {
            panic!("{asked:?}");
        };

        assert_eq!(wanted.dns, DnsCapture::All, "{mode:?}");
        assert!(wanted.tun_routes.len() >= 4, "{mode:?}");
        assert_eq!(rig.router.tun_up(), Some(true));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_without_the_platform_flag_an_always_app_rule_needs_no_tun_in_off() {
    let lists = lists(&["app:/apps/always"], &[]);
    let rig = Rig::new().await;

    rig.router
        .apply(&plan(&lists, Mode::Off, TunnelState::Up))
        .await
        .unwrap();

    assert_eq!(rig.router.tun_up(), None);
    assert_eq!(rig.opens(), 0);
}

/// A rig whose platform marks applications itself, as Linux does, and so needs no capture.
async fn marking_rig() -> Rig {
    let rig = Rig::new().await;
    rig.platform.marks_apps.store(true, Ordering::Relaxed);
    rig
}

fn configured(rig: &Rig) -> NetworkConfig {
    rig.platform
        .asked()
        .into_iter()
        .rev()
        .find_map(|asked| match asked {
            Asked::Configure(wanted) => Some(wanted),
            _ => None,
        })
        .expect("the platform was configured")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_marking_platform_gets_a_rule_of_each_list_and_keeps_the_tun_up_for_always() {
    for mode in Mode::ALL {
        let rig = marking_rig().await;

        rig.router
            .apply(&plan(&app_rules(), mode, TunnelState::Up))
            .await
            .unwrap();

        let marks = configured(&rig).app_marks;
        assert_eq!(
            marks.rule(AppGroup::Always(None)),
            Some(&ALWAYS_APP.parse().unwrap()),
            "{mode:?}"
        );
        assert_eq!(
            marks.rule(AppGroup::Never),
            Some(&NEVER_APP.parse().unwrap())
        );
        assert_eq!(rig.router.tun_up(), Some(true), "{mode:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_an_always_app_rule_opens_the_tun_in_off_with_no_route_and_no_capture() {
    let rig = marking_rig().await;
    let lists = lists(&["app:/apps/always"], &[]);

    rig.router
        .apply(&plan(&lists, Mode::Off, TunnelState::Up))
        .await
        .unwrap();

    let wanted = configured(&rig);
    assert!(wanted.tun_routes.is_empty());
    assert_eq!(wanted.dns, DnsCapture::None);
    assert!(wanted.app_marks.groups().eq([AppGroup::Always(None)]));
    assert_eq!(rig.router.tun_up(), Some(true));
    assert_eq!(rig.opens(), 1);

    rig.router
        .apply(&plan(&RuleLists::new(), Mode::Off, TunnelState::Up))
        .await
        .unwrap();
    assert_eq!(rig.router.tun_up(), None);
    assert!(rig.platform.asked().contains(&Asked::Clear));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_never_app_rule_alone_needs_no_tun_in_off_and_the_groups_are_released() {
    let rig = marking_rig().await;
    let lists = lists(&[], &["app:/apps/never"]);

    for _ in 0..2 {
        rig.router
            .apply(&plan(&lists, Mode::Off, TunnelState::Up))
            .await
            .unwrap();
    }

    assert_eq!(rig.router.tun_up(), None);
    assert_eq!(rig.opens(), 0);
    assert_eq!(rig.platform.released.load(Ordering::Relaxed), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_platform_that_marks_nothing_is_given_no_marks() {
    let rig = Rig::new().await;

    rig.router
        .apply(&plan(&app_rules(), Mode::Full, TunnelState::Up))
        .await
        .unwrap();

    assert!(configured(&rig).app_marks.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_rules_for_another_profile_have_a_group_of_their_own() {
    let rig = marking_rig().await;
    let mut lists = lists(
        &["app:/apps/always", "app:/apps/work", "app:/apps/also"],
        &[],
    );
    send(&mut lists, "app:/apps/work", OTHER);
    send(&mut lists, "app:/apps/also", OTHER);

    rig.router
        .apply(&plan(&lists, Mode::Off, TunnelState::Up))
        .await
        .unwrap();

    let marks = configured(&rig).app_marks;
    let groups = [AppGroup::Always(None), AppGroup::Always(Some(OTHER))];
    assert!(marks.groups().eq(groups));
    let own = marks.rule(AppGroup::Always(Some(OTHER))).unwrap().as_str();
    assert!(["/apps/work", "/apps/also"].contains(&own), "{own}");
}

const EXCEPTED_APP: &str = "/apps/wifi";
const WIFI: u32 = 3;
const USB: u32 = 4;

/// A plan where [`EXCEPTED_APP`] has an adapter exception.
fn excepting_plan(lists: &RuleLists, mode: Mode, apps_capture_all: bool) -> RouterPlan {
    RouterPlan::with_exceptions(
        RouterInput {
            lists,
            mode,
            tunnel: TunnelState::Up,
            when_down: WhenDown::Wait,
            exit: Some(PROFILE),
            others_up: &[],
            hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
            pins: &[],
            apps_capture_all,
        },
        vec![EXCEPTED_APP.parse().unwrap()],
    )
}

fn preferring(adapters: &[u32], ready: &[u32]) -> AppPaths {
    AppPaths {
        apps: vec![(EXCEPTED_APP.parse().unwrap(), adapters.to_vec())],
        ready: ready.to_vec(),
    }
}

/// A rig where [`EXCEPTED_APP`] prefers `adapters`, all of them ready.
async fn excepting_rig(mode: Mode, adapters: &[u32]) -> Rig {
    let rig = Rig::applied(&excepting_plan(&sample(), mode, true)).await;
    rig.router.set_app_paths(preferring(adapters, adapters));
    rig
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_an_excepted_apps_direct_flow_leaves_by_its_adapter_and_no_others_does() {
    for mode in Mode::ALL {
        let rig = excepting_rig(mode, &[WIFI]).await;
        let mut host = rig.platform.host();
        let name = host.address("never.example");

        rig.direct(&mut host, name);
        assert!(rig.platform.kept_on.lock().unwrap().is_empty(), "{mode:?}");
        from_app(&rig, &mut host, Some(EXCEPTED_APP));
        rig.direct(&mut host, name);

        // One socket asks for the name and one connects, both on the preferred adapter.
        assert_eq!(*rig.platform.kept_on.lock().unwrap(), [WIFI, WIFI]);
        assert_eq!(*rig.platform.preferred.lock().unwrap(), [WIFI]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_an_excepted_apps_flow_through_the_hub_dials_it_by_its_adapter() {
    let rig = excepting_rig(Mode::Full, &[WIFI]).await;
    let mut host = rig.platform.host();

    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
    rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));

    assert_eq!(rig.exit.adapters(), [Some(WIFI), None]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_private_address_keeps_an_excepted_app_on_the_device_wide_path() {
    let rig = excepting_rig(Mode::Off, &[WIFI]).await;
    let mut host = rig.platform.host();

    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    rig.direct(&mut host, Ipv4Addr::LOCALHOST);

    assert!(rig.platform.kept_on.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_dead_adapter_is_passed_over_once_another_way_worked() {
    let mut rig = excepting_rig(Mode::Off, &[WIFI, USB]).await;
    let mut host = rig.platform.host();
    let name = host.address("never.example");
    *rig.platform.dead.lock().unwrap() = vec![WIFI];

    for _ in 0..2 {
        from_app(&rig, &mut host, Some(EXCEPTED_APP));
        rig.direct(&mut host, name);
    }

    // The first flow fails to ask for the name by Wi-Fi; the second does not try it.
    assert_eq!(
        *rig.platform.kept_on.lock().unwrap(),
        [WIFI, USB, USB, USB, USB]
    );
    assert_eq!(
        rig.router.app_failures(),
        [AppFailure {
            app: EXCEPTED_APP.parse().unwrap(),
            adapter: WIFI,
            toward: Toward::Direct,
        }]
    );
    assert_eq!(rig.events.recv().await, Some(Event::AppPathsChanged));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_hub_that_is_blocked_by_one_adapter_is_dialed_on_the_device_wide_path() {
    let rig = excepting_rig(Mode::Full, &[WIFI]).await;
    let mut host = rig.platform.host();
    rig.exit.block(&[WIFI]);

    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));

    assert_eq!(rig.exit.adapters(), [Some(WIFI), None]);
    let failures = rig.router.app_failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].toward, Toward::Hub(PROFILE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_target_no_path_reaches_passes_no_adapter_over() {
    let rig = excepting_rig(Mode::Full, &[WIFI]).await;
    let mut host = rig.platform.host();
    rig.exit.block(&[WIFI]);
    rig.exit.fail(true);

    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    let target = SocketAddrV4::new(PUBLIC, rig.port);

    assert_eq!(host.fetch(target, b"ping", 1), Outcome::Reset);
    assert!(rig.router.app_failures().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_losing_the_preferred_adapter_resets_the_apps_open_flow() {
    let rig = excepting_rig(Mode::Full, &[WIFI]).await;
    let mut host = rig.platform.host();
    let target = SocketAddrV4::new(PUBLIC, rig.port);
    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    let preferred = host.connect(target);
    let plain = host.connect(target);
    for handle in [preferred, plain] {
        let reply = Rig::vpn_reply(b"ping");
        assert_eq!(
            host.exchange(handle, b"ping", reply.len()),
            Outcome::Data(reply)
        );
    }

    rig.router.set_app_paths(preferring(&[], &[USB]));

    assert!(host.is_reset(preferred));
    assert!(!host.is_reset(plain));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_dial_by_an_adapter_that_is_lost_goes_on_by_the_next_way_at_once() {
    let rig = excepting_rig(Mode::Full, &[WIFI]).await;
    let mut host = rig.platform.host();
    let target = SocketAddrV4::new(PUBLIC, rig.port);
    rig.exit.silence(&[WIFI]);
    from_app(&rig, &mut host, Some(EXCEPTED_APP));
    let handle = host.connect(target);
    host.until(|_| (rig.exit.adapters() == [Some(WIFI)]).then_some(()));

    rig.router.set_app_paths(preferring(&[], &[USB]));

    let reply = Rig::vpn_reply(b"ping");
    assert_eq!(
        host.exchange(handle, b"ping", reply.len()),
        Outcome::Data(reply)
    );
    assert_eq!(rig.exit.adapters(), [Some(WIFI), None]);
    assert!(rig.router.app_failures().is_empty(), "lost, not dead");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_marking_platform_gives_an_excepted_app_a_group_and_the_tun_in_every_mode() {
    let rules = lists(&["app:/apps/always"], &["app:/apps/wifi"]);
    for mode in Mode::ALL {
        let rig = marking_rig().await;

        rig.router
            .apply(&excepting_plan(&rules, mode, false))
            .await
            .unwrap();

        let app = EXCEPTED_APP.parse().unwrap();
        let own = AppGroup::own(&app, false);
        let marks = configured(&rig).app_marks;
        assert_eq!(marks.rule(own), Some(&app), "{mode:?}");
        assert_eq!(own.marking(), Marking::TunWhileUp);
        assert_eq!(rig.router.tun_up(), Some(true));
    }
    let always = lists(&["app:/apps/wifi", "app:/apps/always"], &[]);
    let rig = marking_rig().await;
    rig.router
        .apply(&excepting_plan(&always, Mode::Off, false))
        .await
        .unwrap();
    let marks = configured(&rig).app_marks;
    let own = AppGroup::own(&EXCEPTED_APP.parse().unwrap(), true);
    assert!(marks.rule(own).is_some());
    assert_eq!(own.marking(), Marking::Tun);
    assert_eq!(
        marks.rule(AppGroup::Always(None)),
        Some(&ALWAYS_APP.parse().unwrap()),
        "the list's group stands for a rule with no exception"
    );
}

/// A hub profile that is not the selected one.
const OTHER: ProfileId = ProfileId::from_hub_key(WgPublicKey::from_bytes([9; 32]));

/// Makes the *always* rule `value` go through `profile`.
fn send(lists: &mut RuleLists, value: &str, profile: ProfileId) {
    let rule = RoutingRule::parse(value, DomainMatch::WithSubdomains).unwrap();
    assert!(lists.set_via(&rule, Some(profile)));
}

/// A plan in `off` where the selected profile is up, and [`OTHER`] is when `other_up`.
fn two_hub_plan(lists: &RuleLists, other_up: bool) -> RouterPlan {
    let others_up: &[ProfileId] = if other_up { &[OTHER] } else { &[] };
    RouterPlan::new(RouterInput {
        lists,
        mode: Mode::Off,
        tunnel: TunnelState::Up,
        when_down: WhenDown::Wait,
        exit: Some(PROFILE),
        others_up,
        hub_addresses: &[Ipv4Addr::new(203, 0, 113, 10)],
        pins: &[],
        apps_capture_all: false,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_rule_that_names_a_profile_goes_through_that_profiles_exit() {
    let mut lists = lists(&["always.example", "other.example"], &[]);
    send(&mut lists, "other.example", OTHER);
    let rig = Rig::applied(&two_hub_plan(&lists, true)).await;
    let (selected, other) = (FakeExit::default(), FakeExit::default());
    let exits = vec![(PROFILE, selected.clone()), (OTHER, other.clone())];
    rig.router.set_exits(exits);
    let mut host = rig.platform.host();
    let reply = Rig::vpn_reply(b"ping");

    for name in ["always.example", "other.example"] {
        let target = SocketAddrV4::new(host.address(name), rig.port);
        let got = host.fetch(target, b"ping", reply.len());
        assert_eq!(got, Outcome::Data(reply.clone()), "{name}");
    }

    assert_eq!(selected.targets(), [rig.name("always.example")]);
    assert_eq!(other.targets(), [rig.name("other.example")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_flow_whose_named_profile_is_down_or_cannot_dial_takes_the_next_rule() {
    let mut lists = lists(&["always.example", "www.always.example"], &[]);
    send(&mut lists, "www.always.example", OTHER);
    for other_up in [false, true] {
        let rig = Rig::applied(&two_hub_plan(&lists, other_up)).await;
        let selected = FakeExit::default();
        rig.router.set_exits(vec![(PROFILE, selected.clone())]);
        let mut host = rig.platform.host();
        let reply = Rig::vpn_reply(b"ping");
        let target = SocketAddrV4::new(host.address("www.always.example"), rig.port);

        let got = host.fetch(target, b"ping", reply.len());

        assert_eq!(got, Outcome::Data(reply), "{other_up}");
        assert_eq!(selected.targets(), [rig.name("www.always.example")]);
        let udp = host.datagram(4001, target, b"ping");
        assert_eq!(udp, Some(Rig::vpn_reply(b"ping")), "{other_up}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_an_always_port_rule_takes_that_port_alone_through_the_exit_in_off() {
    let rig = Rig::new().await;
    let lists = lists(&[&format!("tcp/{}", rig.port)], &[]);
    rig.router
        .apply(&plan(&lists, Mode::Off, TunnelState::Up))
        .await
        .unwrap();
    let mut host = rig.platform.host();

    rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
    rig.direct(&mut host, Ipv4Addr::LOCALHOST);
    let wanted = configured(&rig);

    assert_eq!(wanted.dns, DnsCapture::All);
    assert!(wanted.tun_routes.len() >= 4);
    let udp = SocketAddrV4::new(Ipv4Addr::LOCALHOST, rig.port);
    assert_eq!(
        host.datagram(4001, udp, b"ping").as_deref(),
        Some(DIRECT),
        "another protocol is not the rule's"
    );
}

/// The owner of a flow that reaches the TUN from a marked group is a rule of that group's list:
/// the router decides it as it decides that rule's application, before names and addresses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_marked_always_flow_goes_through_the_exit_in_off_and_a_never_one_stays_direct() {
    for mode in Mode::ALL {
        let rig = marking_rig().await;
        rig.router
            .apply(&plan(&app_rules(), mode, TunnelState::Up))
            .await
            .unwrap();
        let mut host = rig.platform.host();
        let never_name = host.address("www.never.example");
        let always_name = host.address("www.always.example");

        from_app(&rig, &mut host, Some(ALWAYS_APP));
        rig.through_exit(&mut host, PUBLIC, rig.address(PUBLIC));
        from_app(&rig, &mut host, Some(ALWAYS_APP));
        rig.through_exit(&mut host, never_name, rig.name("www.never.example"));
        from_app(&rig, &mut host, Some(NEVER_APP));
        rig.direct(&mut host, always_name);
        from_app(&rig, &mut host, Some(NEVER_APP));
        rig.direct(&mut host, Ipv4Addr::LOCALHOST);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_owners_are_looked_up_only_while_an_application_has_a_rule() {
    let without = Rig::applied(&plan(&sample(), Mode::Full, TunnelState::Up)).await;
    let mut host = without.platform.host();
    without.through_exit(&mut host, PUBLIC, without.address(PUBLIC));
    assert_eq!(without.platform.owners.lookups(), 0);

    let with = Rig::applied(&app_plan(&app_rules(), Mode::Full)).await;
    let mut host = with.platform.host();
    with.through_exit(&mut host, PUBLIC, with.address(PUBLIC));
    assert_eq!(with.platform.owners.lookups(), 1);
}

/// An application in a bundle is owned by the bundle's path and known by its bundle id and its
/// main executable too (macOS), whichever of them a rule names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_an_owner_known_by_other_names_follows_the_rule_of_any_of_them() {
    let lists = lists(
        &["app:org.always.app", "always.example"],
        &["app:/Apps/Never.app/Contents/MacOS/never"],
    );
    for mode in Mode::ALL {
        let rig = Rig::applied(&app_plan(&lists, mode)).await;
        let mut host = rig.platform.host();
        let name = host.address("www.always.example");
        let owners = &rig.platform.owners;
        owners.set_aliases(
            "/Apps/Always.app",
            &["org.always.app", "/Apps/Always.app/Contents/MacOS/always"],
        );
        owners.set_aliases(
            "/Apps/Never.app",
            &["org.never.app", "/Apps/Never.app/Contents/MacOS/never"],
        );

        owners.set(Protocol::Tcp, host.next_client_port(), "/Apps/Always.app");
        rig.through_exit(
            &mut host,
            Ipv4Addr::LOCALHOST,
            rig.address(Ipv4Addr::LOCALHOST),
        );
        owners.set(Protocol::Tcp, host.next_client_port(), "/Apps/Never.app");
        rig.direct(&mut host, name);
        owners.set(Protocol::Tcp, host.next_client_port(), "/Apps/Other.app");
        rig.through_exit(&mut host, name, rig.name("www.always.example"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_flow_missing_from_the_owner_table_is_asked_again_and_follows_its_owner() {
    let rig = Rig::applied(&app_plan(&app_rules(), Mode::Off)).await;
    let mut host = rig.platform.host();
    let port = host.next_client_port();
    rig.platform.owners.set(Protocol::Tcp, port, ALWAYS_APP);
    rig.platform.owners.set_missing(Protocol::Tcp, port, 3);

    rig.through_exit(
        &mut host,
        Ipv4Addr::LOCALHOST,
        rig.address(Ipv4Addr::LOCALHOST),
    );

    assert_eq!(
        rig.platform.owners.lookups(),
        4,
        "missing at 0, 2 and 10 ms"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_flow_that_never_turns_up_in_the_owner_table_gets_no_application_rule() {
    let rig = Rig::applied(&app_plan(&app_rules(), Mode::Off)).await;
    let mut host = rig.platform.host();
    let port = host.next_client_port();
    rig.platform.owners.set(Protocol::Tcp, port, ALWAYS_APP);
    rig.platform
        .owners
        .set_missing(Protocol::Tcp, port, u32::MAX);

    rig.direct(&mut host, Ipv4Addr::LOCALHOST);

    assert_eq!(
        rig.platform.owners.lookups(),
        5,
        "asked at 0, 2, 10, 50 and 250 ms, then routed without an owner"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_udp_follows_the_owner_too() {
    for mode in Mode::ALL {
        let rig = Rig::applied(&app_plan(&app_rules(), mode)).await;
        let host = rig.platform.host();
        rig.platform.owners.set(Protocol::Udp, 4001, ALWAYS_APP);
        rig.platform.owners.set(Protocol::Udp, 4002, NEVER_APP);
        let never_name = SocketAddrV4::new(host.address("never.example"), rig.port);
        let always_name = SocketAddrV4::new(host.address("always.example"), rig.port);

        let through = Some(Rig::vpn_reply(b"ping"));
        let direct = Some(DIRECT.to_vec());
        assert_eq!(
            host.datagram(4001, never_name, b"ping"),
            through,
            "{mode:?}"
        );
        assert_eq!(
            host.datagram(4002, always_name, b"ping"),
            direct,
            "{mode:?}"
        );
    }
}

/// Counts the warnings about a pinned flow that could not be bound, from every thread.
static PIN_WARNINGS: AtomicUsize = AtomicUsize::new(0);

/// Installs, once, a subscriber that counts [`PIN_WARNINGS`] and drops the rest.
fn warnings() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // Global, because the flows run on the runtime's worker threads.
        let _ = tracing::subscriber::set_global_default(CountWarnings);
    });
}

struct CountWarnings;

#[derive(Default)]
struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for CountWarnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= tracing::Level::WARN
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = Message::default();
        event.record(&mut message);
        if *event.metadata().level() == tracing::Level::WARN
            && message.0.starts_with("a pinned flow could not be bound")
        {
            PIN_WARNINGS.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

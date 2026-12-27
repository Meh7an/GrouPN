//! Every `shared` value survives the trip to protobuf bytes and back unchanged.

use std::{fmt::Debug, net::Ipv4Addr, num::NonZeroU16};

use contract::{
    AgentError, BundleHub, BundleSummary, Error, InOverlay, MappingError, PlaceRefusal, RuleImport,
    ServiceLevelChange, ServiceView, SkipReason, SkippedLine, admin_outcome_to_proto, v1,
};
use prost::Message;
use shared::{
    AccessLevel, AdapterEnforcement, AdapterException, AdapterExceptionStatus, AdapterExceptions,
    AdapterKind, AdapterRule, AdapterRuleEntry, AdapterRules, AdapterSkip, AdapterStatus,
    AddressLease, AdminAction, AdminKeyAlgorithm, AdminKeyRef, AdminOutcome, AgentStatus,
    AppEnforcement, AppRuleStatus, AuditEntry, AuditOutcome, CdnPort, CdnSettings, ClientProfile,
    ConnectionState, DeviceKind, DomainMatch, DomainProblem, EncodedKind, Exit, ExitFailure,
    ExitHealth, HealthCheck, HostNumber, LabelProblem, LocalService, LoggedEntry, NewerEntry,
    NewerOutcome, Overlay, Peer, PeerName, PeerStatus, PhoneApp, PortHealth, PreferredAdapter,
    Presence, ProcessEntry, ProcessHealth, Profile, ProfileId, ProfileStatus, Protocol,
    Reachability, RealityPublicKey, RouteState, Routes, RoutingRule, RuleCounts, RuleError,
    RuleListKind, RuleLists, Selection, ServerEndpoint, ServiceEntry, ServiceSpec, ShortId,
    StreamHealth, TextProblem, Timestamp, TunnelHealth, ValidationError, VlessUuid, WgPrivateKey,
    WgPublicKey,
    api::{
        AddressChangeRequest, AdminChallenge, AdminChallengeRequest, AdminSettings, ApiError,
        AuditLog, CDN_ON_STEP, FreeAddresses, ListedNames, Nonce, PeerList, ServiceList,
        SignedAdminAction, SshSignature,
    },
    device_list::{Device, DeviceAddress, DeviceList, HubListing, ListedHub},
    direct::{HubLanDirect, LanDirectOffer},
    peer_names::{NameEntry, NameList, NameSupport},
    tunnel::Slot,
};

/// Sends `value` through its message and the wire format, and checks it comes back equal.
fn round_trip<S, P>(value: S)
where
    S: Clone + Debug + PartialEq + TryFrom<P, Error = MappingError>,
    P: From<S> + Message + Default,
{
    let bytes = P::from(value.clone()).encode_to_vec();
    let decoded = P::decode(bytes.as_slice()).unwrap();
    assert_eq!(S::try_from(decoded).unwrap(), value);
}

/// As [`round_trip`], for a value whose host numbers are shown in a hub's overlay.
fn round_trip_in<S, P>(value: S)
where
    S: Clone + Debug + PartialEq + TryFrom<P, Error = MappingError>,
    P: From<InOverlay<S>> + Message + Default,
{
    for overlay in [Overlay::DEFAULT, "10.67.0.0/24".parse().unwrap()] {
        let bytes = P::from(InOverlay::new(value.clone(), overlay)).encode_to_vec();
        let decoded = P::decode(bytes.as_slice()).unwrap();
        assert_eq!(S::try_from(decoded).unwrap(), value);
    }
}

fn at(seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(seconds)
}

fn host(number: u8) -> HostNumber {
    HostNumber::new(number).unwrap()
}

fn name(text: &str) -> PeerName {
    text.parse().unwrap()
}

fn full_over_reality() -> Selection {
    Selection {
        profile: Profile::Full,
        exit: Exit::Reality,
    }
}

fn node() -> Peer {
    let subnet = "192.168.50.0/24".parse().unwrap();
    Peer::new(name("nas-04"), DeviceKind::Node, host(24), vec![subnet]).unwrap()
}

fn phone() -> Peer {
    Peer::new(name("phone-05"), DeviceKind::App, host(26), vec![]).unwrap()
}

fn rule(text: &str) -> RoutingRule {
    RoutingRule::parse(text, DomainMatch::WithSubdomains).unwrap()
}

fn spec(service: &str, protocol: Protocol, port: u16) -> ServiceSpec {
    leveled_spec(service, protocol, port, AccessLevel::Lan)
}

fn leveled_spec(service: &str, protocol: Protocol, port: u16, level: AccessLevel) -> ServiceSpec {
    ServiceSpec {
        name: service.parse().unwrap(),
        protocol,
        port: NonZeroU16::new(port).unwrap(),
        level,
    }
}

fn fingerprint_text() -> String {
    format!("SHA256:{}8", "/".repeat(42))
}

fn nonce() -> Nonce {
    "0f".repeat(32).parse().unwrap()
}

fn healthy_check(stream: StreamHealth, frame_port: PortHealth) -> HealthCheck {
    HealthCheck {
        checked_at: at(1_764_320_160),
        tunnel: Some(TunnelHealth {
            up: true,
            mtu: Some(60000),
            latest_handshake: Some(at(1_764_320_148)),
            received_bytes: 1_200_000_000,
            sent_bytes: 384_000_000,
            stream,
        }),
        frame_port: Some(frame_port),
        processes: vec![ProcessEntry {
            name: "transport".to_owned(),
            health: ProcessHealth::Running { restarts_24h: 0 },
        }],
        exit: Some(ExitHealth {
            exit: Exit::Reality,
            last_success: Some(at(1_764_320_150)),
            failures: 0,
            last_failure: None,
        }),
        router_tun_up: Some(true),
        router_problem: None,
    }
}

#[test]
fn test_agent_status_round_trips_in_every_connection_state() {
    let states = [
        ConnectionState::Off,
        ConnectionState::Connecting {
            selection: full_over_reality(),
        },
        ConnectionState::Connected {
            selection: full_over_reality(),
            since: at(1_764_320_040),
        },
        ConnectionState::Reconnecting {
            selection: Selection {
                profile: Profile::Lan,
                exit: Exit::Cdn,
            },
            since: at(1_764_320_050),
            cause: None,
        },
        ConnectionState::Reconnecting {
            selection: full_over_reality(),
            since: at(1_764_320_055),
            cause: Some(shared::ReconnectCause::Network),
        },
        ConnectionState::Down {
            selection: Selection {
                profile: Profile::Internet,
                exit: Exit::Reality,
            },
            since: at(1_764_320_100),
        },
    ];
    for connection in states {
        round_trip::<_, v1::AgentStatus>(AgentStatus {
            connection,
            selection: Some(full_over_reality()),
            exits: vec![Exit::Reality, Exit::Cdn],
            routes: Routes {
                lan: Some(RouteState::Through),
                internet: Some(RouteState::Waiting),
                always: Some(RouteState::Bypassed),
                never: Some(RouteState::Direct),
            },
            rules: RuleCounts {
                always: 3,
                never: 2,
            },
            services_kept: 4,
            app_rules: AppRuleStatus {
                stored: 3,
                active: 2,
                enforcement: AppEnforcement::BestEffort,
                not_enforceable: vec!["com.apple.Safari".parse().unwrap()],
            },
            adapters: vec![
                adapter_status("{3F25}", Some(AdapterKind::Wired), AdapterRule::Automatic),
                adapter_status("aa:bb:cc:dd:ee:ff", None, AdapterRule::Never),
            ],
            adapter_enforcement: AdapterEnforcement::Exact,
            adapter_exceptions: vec![AdapterExceptionStatus {
                app: "/usr/bin/firefox".parse().unwrap(),
                adapters: vec![
                    PreferredAdapter {
                        id: "wlan0".parse().unwrap(),
                        name: "wlan0".to_owned(),
                        present: true,
                        skipped: Some(AdapterSkip::Failing),
                        failing_hubs: vec![ProfileId::from_hub_key(WgPublicKey::from_bytes(
                            [7; 32],
                        ))],
                    },
                    PreferredAdapter {
                        id: "{3F25}".parse().unwrap(),
                        name: String::new(),
                        present: false,
                        skipped: None,
                        failing_hubs: Vec::new(),
                    },
                ],
                in_use: Some("{3F25}".parse().unwrap()),
                not_enforceable: true,
            }],
            address: Some(Ipv4Addr::new(10, 66, 0, 21)),
            health: Some(healthy_check(StreamHealth::Flowing, PortHealth::Listening)),
            profiles: vec![
                profile_status("dehost", "10.66.0.0/24", 0, connection),
                ProfileStatus {
                    refused: Some("old's overlay overlaps dehost's".to_owned()),
                    exit_up: Some(false),
                    ..profile_status("old", "10.66.0.0/24", 2, ConnectionState::Off)
                },
            ],
            max_profiles: 8,
            lan_direct: Some(true),
        });
    }
}

#[test]
fn test_lan_direct_on_a_hub_round_trips_and_an_unknown_offer_is_refused() {
    let offers = [
        None,
        Some(LanDirectOffer::Offered),
        Some(LanDirectOffer::TurnedOff),
        Some(LanDirectOffer::TooOld),
    ];
    for offer in offers {
        round_trip::<_, v1::HubLanDirect>(HubLanDirect {
            offer,
            problem: Some("nft is not installed".to_owned()),
            peers: vec![Ipv4Addr::new(10, 66, 0, 12), Ipv4Addr::new(10, 66, 0, 13)],
        });
    }
    let unknown = v1::HubLanDirect {
        offer: 99,
        ..v1::HubLanDirect::default()
    };
    assert!(HubLanDirect::try_from(unknown).is_err());
}

#[test]
fn test_an_agent_before_lan_direct_reads_as_one_that_does_not_say() {
    let mut older = v1::ProfileStatus::from(profile_status(
        "oracle",
        "10.67.0.0/24",
        1,
        ConnectionState::Off,
    ));
    older.lan_direct = None;

    let read = ProfileStatus::try_from(older).unwrap();

    assert_eq!(read.lan_direct, HubLanDirect::default());
}

/// A hub profile on `overlay` in `slot`, selected in slot 0.
fn profile_status(
    name: &str,
    overlay: &str,
    slot: u8,
    connection: ConnectionState,
) -> ProfileStatus {
    let overlay: shared::Ipv4Network = overlay.parse().unwrap();
    let [a, b, c, _] = overlay.network().octets();
    ProfileStatus {
        id: ProfileId::from_hub_key(WgPublicKey::from_bytes([slot; 32])),
        name: name.parse().unwrap(),
        overlay,
        address: Ipv4Addr::new(a, b, c, 21),
        slot: Slot::new(slot).unwrap(),
        selected: slot == 0,
        connection,
        refused: None,
        exit_up: None,
        lan_direct: HubLanDirect::default(),
    }
}

#[test]
fn test_a_profile_status_with_a_slot_past_the_last_is_refused() {
    let mut status = v1::ProfileStatus::from(profile_status(
        "oracle",
        "10.67.0.0/24",
        1,
        ConnectionState::Off,
    ));
    status.slot = 8;

    assert!(ProfileStatus::try_from(status).is_err());
}

#[test]
fn test_agent_status_without_a_profile_round_trips() {
    round_trip::<_, v1::AgentStatus>(AgentStatus {
        connection: ConnectionState::Off,
        selection: None,
        exits: vec![],
        routes: Routes {
            lan: None,
            internet: None,
            always: Some(RouteState::Unreachable),
            never: None,
        },
        rules: RuleCounts::default(),
        services_kept: 0,
        app_rules: AppRuleStatus::default(),
        adapters: Vec::new(),
        adapter_enforcement: AdapterEnforcement::NotYet,
        adapter_exceptions: Vec::new(),
        address: None,
        health: None,
        profiles: Vec::new(),
        max_profiles: 0,
        lan_direct: None,
    });
}

#[test]
fn test_every_adapter_enforcement_round_trips_in_the_status() {
    for enforcement in [
        AdapterEnforcement::Exact,
        AdapterEnforcement::BestEffort,
        AdapterEnforcement::NotYet,
    ] {
        let status = AgentStatus {
            connection: ConnectionState::Off,
            selection: None,
            exits: vec![],
            routes: Routes::default(),
            rules: RuleCounts::default(),
            services_kept: 0,
            app_rules: AppRuleStatus::default(),
            adapters: Vec::new(),
            adapter_enforcement: enforcement,
            adapter_exceptions: Vec::new(),
            address: None,
            health: None,
            profiles: Vec::new(),
            max_profiles: 1,
            lan_direct: Some(false),
        };
        round_trip::<_, v1::AgentStatus>(status);
    }
}

#[test]
fn test_adapter_enforcement_not_reported_reads_as_not_yet_and_an_unknown_one_is_refused() {
    let with = |enforcement| v1::AgentStatus {
        connection: Some(ConnectionState::Off.into()),
        routes: Some(Routes::default().into()),
        rules: Some(RuleCounts::default().into()),
        adapter_enforcement: enforcement,
        ..v1::AgentStatus::default()
    };

    let unspecified = AgentStatus::try_from(with(0)).unwrap();
    let unknown = AgentStatus::try_from(with(99));

    assert_eq!(unspecified.adapter_enforcement, AdapterEnforcement::NotYet);
    assert!(matches!(
        unknown,
        Err(MappingError::UnknownValue { value: 99, .. })
    ));
}

fn prefer(number: u16) -> AdapterRule {
    AdapterRule::Prefer {
        priority: NonZeroU16::new(number).unwrap(),
    }
}

fn adapter_status(id: &str, kind: Option<AdapterKind>, rule: AdapterRule) -> AdapterStatus {
    AdapterStatus {
        id: id.parse().unwrap(),
        name: if kind.is_some() { "Ethernet" } else { "" }.to_owned(),
        kind,
        present: kind.is_some(),
        usable: kind.is_some(),
        rule,
        skipped: kind.is_none().then_some(AdapterSkip::Never),
        carries_tunnel: kind.is_some(),
        carries_direct: kind.is_some(),
    }
}

#[test]
fn test_every_adapter_kind_skip_and_rule_round_trips_in_a_status_entry() {
    for kind in [
        AdapterKind::Wired,
        AdapterKind::Wireless,
        AdapterKind::Tunnel,
        AdapterKind::Virtual,
        AdapterKind::Loopback,
    ] {
        round_trip::<_, v1::AdapterStatus>(adapter_status("eth0", Some(kind), prefer(2)));
    }
    for skipped in [
        AdapterSkip::LinkDown,
        AdapterSkip::NoAddress,
        AdapterSkip::NoDefaultRoute,
        AdapterSkip::Loopback,
        AdapterSkip::GroupnTunnel,
        AdapterSkip::Tailscale,
        AdapterSkip::Vpn,
        AdapterSkip::Virtual,
        AdapterSkip::Never,
        AdapterSkip::Failing,
    ] {
        round_trip::<_, v1::AdapterStatus>(AdapterStatus {
            skipped: Some(skipped),
            ..adapter_status("eth0", Some(AdapterKind::Wired), AdapterRule::Never)
        });
    }
    for rule in [
        AdapterRule::Automatic,
        prefer(1),
        prefer(65535),
        AdapterRule::Never,
    ] {
        round_trip::<_, v1::AdapterRule>(rule);
    }
}

#[test]
fn test_an_adapter_rule_needs_a_known_kind_and_a_priority_for_prefer() {
    let with = |kind: i32, priority| v1::AdapterRule { kind, priority };
    let prefer_kind = v1::AdapterRuleKind::Prefer as i32;

    assert!(matches!(
        AdapterRule::try_from(with(0, 0)),
        Err(MappingError::Unspecified { .. })
    ));
    assert!(matches!(
        AdapterRule::try_from(with(99, 0)),
        Err(MappingError::UnknownValue { .. })
    ));
    assert!(matches!(
        AdapterRule::try_from(with(prefer_kind, 0)),
        Err(MappingError::OutOfRange { .. })
    ));
    assert!(matches!(
        AdapterRule::try_from(with(prefer_kind, 65536)),
        Err(MappingError::OutOfRange { .. })
    ));
    assert_eq!(
        AdapterRule::try_from(with(v1::AdapterRuleKind::Never as i32, 7)).unwrap(),
        AdapterRule::Never,
        "the priority matters for prefer only"
    );
}

#[test]
fn test_adapter_rules_round_trip_in_order_with_and_without_a_profile() {
    let mut rules = AdapterRules::new();
    rules.set(AdapterRuleEntry::new(
        "eth0".parse().unwrap(),
        prefer(1),
        None,
    ));
    rules.set(AdapterRuleEntry::new(
        "{3F25}".parse().unwrap(),
        AdapterRule::Never,
        Some("work".to_owned()),
    ));
    round_trip::<_, v1::AdapterRules>(rules);
    round_trip::<_, v1::AdapterRules>(AdapterRules::new());
}

#[test]
fn test_an_adapter_rule_entry_with_an_empty_profile_reads_as_the_current_profile() {
    let entry = v1::AdapterRuleEntry {
        id: "eth0".to_owned(),
        rule: Some(AdapterRule::Never.into()),
        profile: Some(String::new()),
    };

    let read = AdapterRuleEntry::try_from(entry).unwrap();

    assert_eq!(read.profile(), None);
}

#[test]
fn test_an_adapter_rule_entry_with_a_bad_id_or_no_rule_is_refused() {
    let bad_id = v1::AdapterRuleEntry {
        id: String::new(),
        rule: Some(AdapterRule::Never.into()),
        profile: None,
    };
    let no_rule = v1::AdapterRuleEntry {
        id: "eth0".to_owned(),
        rule: None,
        profile: None,
    };

    assert!(matches!(
        AdapterRuleEntry::try_from(bad_id),
        Err(MappingError::Invalid {
            source: ValidationError::AdapterId(_),
            ..
        })
    ));
    assert!(matches!(
        AdapterRuleEntry::try_from(no_rule),
        Err(MappingError::Missing { .. })
    ));
}

#[test]
fn test_status_from_an_agent_before_revision_19_reads_no_adapters() {
    let status = v1::AgentStatus {
        connection: Some(ConnectionState::Off.into()),
        routes: Some(Routes::default().into()),
        rules: Some(RuleCounts::default().into()),
        ..v1::AgentStatus::default()
    };

    assert!(AgentStatus::try_from(status).unwrap().adapters.is_empty());
}

#[test]
fn test_a_rule_import_carries_how_many_adapter_rules_it_set() {
    let import = RuleImport {
        added: RuleCounts {
            always: 1,
            never: 0,
        },
        skipped: Vec::new(),
    };

    let message = contract::rule_import_to_proto(import.clone(), 3, 2);

    assert_eq!(message.adapters_applied, 3);
    assert_eq!(message.exceptions_applied, 2);
    assert_eq!(RuleImport::try_from(message).unwrap(), import);
    assert_eq!(v1::RuleImport::from(import).adapters_applied, 0);
}

#[test]
fn test_adapter_exceptions_round_trip_and_a_list_of_none_or_too_many_is_refused() {
    let firefox = || "/usr/bin/firefox".parse().unwrap();
    let ids = |count: usize| (0..count).map(|index| format!("eth{index}").parse().unwrap());
    let exception = AdapterException::new(firefox(), ids(4)).unwrap();
    let mut exceptions = AdapterExceptions::new();
    exceptions.set(exception.clone());

    round_trip::<_, v1::AdapterExceptions>(exceptions);
    let message = v1::AdapterException::from(exception);
    for adapters in [
        Vec::new(),
        (0..5).map(|index| format!("eth{index}")).collect(),
    ] {
        let refused = v1::AdapterException {
            adapters,
            ..message.clone()
        };
        assert!(matches!(
            AdapterException::try_from(refused),
            Err(contract::MappingError::OutOfRange { .. })
        ));
    }
}

#[test]
fn test_every_app_enforcement_round_trips_in_the_status() {
    for enforcement in [
        AppEnforcement::Exact,
        AppEnforcement::BestEffort,
        AppEnforcement::NotYet,
    ] {
        round_trip::<_, v1::AppRuleStatus>(AppRuleStatus {
            stored: 5,
            active: 1,
            enforcement,
            not_enforceable: Vec::new(),
        });
    }
}

#[test]
fn test_app_rules_that_cannot_be_enforced_round_trip_and_an_invalid_id_is_refused() {
    round_trip::<_, v1::AppRuleStatus>(AppRuleStatus {
        stored: 2,
        active: 1,
        enforcement: AppEnforcement::BestEffort,
        not_enforceable: vec![
            "com.apple.Safari".parse().unwrap(),
            "/Applications/Safari.app".parse().unwrap(),
        ],
    });

    let bad = v1::AppRuleStatus {
        enforcement: v1::AppEnforcement::Exact.into(),
        not_enforceable: vec![String::new()],
        ..v1::AppRuleStatus::default()
    };
    assert!(matches!(
        AppRuleStatus::try_from(bad),
        Err(MappingError::Invalid { .. })
    ));
}

#[test]
fn test_status_from_an_agent_before_revision_14_reads_no_app_rules() {
    let status = v1::AgentStatus {
        connection: Some(ConnectionState::Off.into()),
        routes: Some(Routes::default().into()),
        rules: Some(RuleCounts::default().into()),
        ..v1::AgentStatus::default()
    };

    let read = AgentStatus::try_from(status).unwrap();

    assert_eq!(read.app_rules, AppRuleStatus::default());
    assert_eq!(read.app_rules.enforcement, AppEnforcement::NotYet);
}

#[test]
fn test_app_enforcement_not_reported_reads_as_not_yet_and_an_unknown_one_is_refused() {
    let with = |enforcement| v1::AppRuleStatus {
        stored: 1,
        active: 0,
        enforcement,
        not_enforceable: Vec::new(),
    };

    let unspecified = AppRuleStatus::try_from(with(0)).unwrap();
    let unknown = AppRuleStatus::try_from(with(99));

    assert_eq!(unspecified.enforcement, AppEnforcement::NotYet);
    assert!(matches!(
        unknown,
        Err(MappingError::UnknownValue { value: 99, .. })
    ));
}

#[test]
fn test_a_place_refusal_round_trips_and_unspecified_and_unknown_ones_are_refused() {
    for refusal in [
        PlaceRefusal::NotSupported,
        PlaceRefusal::NoRule,
        PlaceRefusal::UnknownCaller,
    ] {
        let message = v1::PlaceCallerRefused {
            reason: v1::PlaceRefusal::from(refusal).into(),
        };
        let decoded = v1::PlaceCallerRefused::decode(message.encode_to_vec().as_slice()).unwrap();

        assert_eq!(PlaceRefusal::try_from(decoded.reason()), Ok(refusal));
    }
    assert!(matches!(
        PlaceRefusal::try_from(v1::PlaceRefusal::Unspecified),
        Err(MappingError::Unspecified { .. })
    ));
}

#[test]
fn test_a_place_request_carries_its_list_and_the_response_one_of_three_results() {
    let request = v1::PlaceCallerRequest {
        list: v1::RuleList::Never.into(),
        profile: None,
        app: None,
    };
    let decoded = v1::PlaceCallerRequest::decode(request.encode_to_vec().as_slice()).unwrap();
    assert_eq!(
        RuleListKind::try_from(decoded.list()),
        Ok(RuleListKind::Never)
    );

    for result in [
        v1::place_caller_response::Result::Placed(v1::Done {}),
        v1::place_caller_response::Result::Refused(v1::PlaceCallerRefused {
            reason: v1::PlaceRefusal::NoRule.into(),
        }),
        v1::place_caller_response::Result::Error(
            InOverlay::new(Error::Agent(AgentError::NoProfile), Overlay::DEFAULT).into(),
        ),
    ] {
        let response = v1::PlaceCallerResponse {
            result: Some(result),
        };
        let bytes = response.encode_to_vec();

        assert_eq!(
            v1::PlaceCallerResponse::decode(bytes.as_slice()).unwrap(),
            response
        );
    }
}

#[test]
fn test_health_check_round_trips_in_every_state() {
    let streams = [
        StreamHealth::Flowing,
        StreamHealth::SendOnly {
            since: at(1_764_320_100),
        },
        StreamHealth::Idle,
        StreamHealth::Closed,
    ];
    let ports = [
        PortHealth::Listening,
        PortHealth::NotListening,
        PortHealth::InUse {
            by: Some("sing-box".to_owned()),
        },
        PortHealth::InUse { by: None },
    ];
    for (stream, port) in streams.into_iter().zip(ports) {
        round_trip::<_, v1::HealthCheck>(healthy_check(stream, port));
    }
    let failures = [
        Some(ExitFailure::Refused),
        Some(ExitFailure::Timeout),
        Some(ExitFailure::Tls),
        Some(ExitFailure::Auth),
        Some(ExitFailure::Other),
    ];
    for (process, last_failure) in [
        ProcessHealth::Running { restarts_24h: 2 },
        ProcessHealth::CrashLoop { restarts_24h: 120 },
        ProcessHealth::Stopped,
    ]
    .into_iter()
    .cycle()
    .zip(failures)
    {
        round_trip::<_, v1::HealthCheck>(HealthCheck {
            checked_at: at(1),
            tunnel: Some(TunnelHealth {
                up: false,
                mtu: None,
                latest_handshake: None,
                received_bytes: 0,
                sent_bytes: 0,
                stream: StreamHealth::Closed,
            }),
            frame_port: None,
            processes: vec![ProcessEntry {
                name: "wireguard-go".to_owned(),
                health: process,
            }],
            exit: Some(ExitHealth {
                exit: Exit::Cdn,
                last_success: None,
                failures: 4,
                last_failure,
            }),
            router_tun_up: None,
            router_problem: None,
        });
    }
}

#[test]
fn test_health_check_round_trips_the_routers_problem_and_older_ones_have_none() {
    let mut health = healthy_check(StreamHealth::Flowing, PortHealth::Listening);
    health.router_tun_up = Some(false);
    health.router_problem = Some("nft is not installed".to_owned());

    round_trip::<_, v1::HealthCheck>(health);

    let old = v1::HealthCheck {
        checked_at: Some(prost_types::Timestamp {
            seconds: 1,
            nanos: 0,
        }),
        ..v1::HealthCheck::default()
    };
    assert_eq!(HealthCheck::try_from(old).unwrap().router_problem, None);
}

#[test]
fn test_health_check_from_revision_2_reads_without_the_new_fields() {
    #[expect(deprecated, reason = "an older agent still sends sing_box")]
    let old = v1::HealthCheck {
        checked_at: Some(prost_types::Timestamp {
            seconds: 1,
            nanos: 0,
        }),
        sing_box: Some(ProcessHealth::Stopped.into()),
        ..v1::HealthCheck::default()
    };
    let health = HealthCheck::try_from(old).unwrap();
    assert!(health.processes.is_empty());
    assert_eq!(health.exit, None);
    assert_eq!(health.router_tun_up, None);
}

#[test]
fn test_peer_list_round_trips_with_presence() {
    let list = PeerList {
        peers: vec![
            PeerStatus {
                peer: node(),
                presence: Presence::Online {
                    last_handshake: at(1_764_320_148),
                },
            },
            PeerStatus {
                peer: phone(),
                presence: Presence::Offline {
                    last_seen: Some(at(1_764_313_000)),
                },
            },
            PeerStatus {
                peer: Peer::new(name("desk-01"), DeviceKind::Node, host(22), vec![]).unwrap(),
                presence: Presence::Offline { last_seen: None },
            },
        ],
        devices: Vec::new(),
        names: None,
    };
    round_trip_in::<_, v1::PeerList>(list.clone());
    for names in [
        Vec::new(),
        vec![ListedNames {
            host: host(22),
            names: vec![name("bank"), name("files")],
        }],
    ] {
        round_trip_in::<_, v1::PeerList>(PeerList {
            names: Some(names),
            ..list.clone()
        });
    }
}

#[test]
fn test_device_list_round_trips_with_every_listing_and_an_unknown_presence() {
    let hub = |number| ProfileId::from_hub_key(WgPublicKey::from_bytes([number; 32]));
    let listings = [
        HubListing::Current,
        HubListing::LastKnown,
        HubListing::Unanswered,
        HubListing::Connecting,
        HubListing::Unused,
    ];
    let hubs = (1..)
        .zip(listings)
        .map(|(number, listing)| ListedHub {
            id: hub(number),
            name: format!("hub-{number}").parse().unwrap(),
            listing,
        })
        .collect();
    let online = Some(Presence::Online {
        last_handshake: at(1_764_320_148),
    });
    let list = DeviceList {
        hubs,
        devices: vec![
            Device {
                name: name("phone-05"),
                kind: DeviceKind::App,
                presence: online,
                addresses: vec![
                    DeviceAddress {
                        hub: hub(1),
                        peer: phone().with_phone_app(PhoneApp::Groupn),
                        address: Ipv4Addr::new(10, 66, 0, 26),
                        presence: online,
                    },
                    DeviceAddress {
                        hub: hub(2),
                        peer: phone(),
                        address: Ipv4Addr::new(10, 67, 0, 26),
                        presence: None,
                    },
                ],
            },
            Device {
                name: name("nas-04"),
                kind: DeviceKind::Node,
                presence: None,
                addresses: vec![DeviceAddress {
                    hub: hub(2),
                    peer: node(),
                    address: Ipv4Addr::new(10, 67, 0, 24),
                    presence: None,
                }],
            },
        ],
    };
    round_trip::<_, v1::DeviceList>(list.clone());

    let mut nowhere = v1::DeviceList::from(list);
    nowhere.devices[0].addresses.clear();
    assert!(matches!(
        DeviceList::try_from(nowhere),
        Err(MappingError::Missing {
            field: "Device.addresses"
        })
    ));
}

#[test]
fn test_peer_names_round_trip() {
    let entry = |label: &str, host, active| NameEntry {
        name: name(label),
        hub: ProfileId::from_hub_key(WgPublicKey::from_bytes([1; 32])),
        hub_name: "home".parse().unwrap(),
        address: Ipv4Addr::new(10, 66, 0, host),
        active,
        short: active,
        peer: name("nas-04"),
        device_address: Ipv4Addr::new(10, 67, 0, host),
    };
    for support in [
        NameSupport::Unsupported,
        NameSupport::FullOnly,
        NameSupport::Short,
    ] {
        round_trip::<_, v1::PeerNameList>(NameList {
            support,
            entries: vec![entry("nas-04", 24, true), entry("phone-05", 26, false)],
        });
    }

    let list = NameList {
        support: NameSupport::Short,
        entries: vec![entry("nas-04", 24, true)],
    };
    let mut broken = v1::PeerNameList::from(list);
    assert_eq!(broken.zone, "groupn.internal");
    let mut older = broken.clone();
    older.entries[0].peer.clear();
    older.entries[0].device_address.clear();
    let read = NameList::try_from(older).unwrap().entries.remove(0);
    assert!(!read.is_manual());
    assert_eq!(read.device_address, read.address);
    broken.entries[0].address = "nowhere".to_owned();
    assert!(matches!(
        NameList::try_from(broken),
        Err(MappingError::Invalid {
            field: "PeerNameEntry.address",
            ..
        })
    ));
}

#[test]
fn test_addresses_round_trip() {
    round_trip_in::<_, v1::AddressLease>(AddressLease {
        peer: name("royal-pc"),
        host: host(11),
        since: at(1_764_262_500),
    });
    round_trip_in::<_, v1::FreeAddresses>(FreeAddresses {
        hosts: vec![host(2), host(30), host(254)],
    });
    round_trip::<_, v1::RequestAddressRequest>(AddressChangeRequest { host: host(30) });
}

#[test]
fn test_overlay_host_carries_the_address_for_display() {
    let message = v1::OverlayHost::from(InOverlay::new(host(22), Overlay::DEFAULT));
    assert_eq!(message.number, 22);
    assert_eq!(message.address, "10.66.0.22");
    let own = v1::OverlayHost::from(InOverlay::new(host(22), "10.67.0.0/24".parse().unwrap()));
    assert_eq!(own.address, "10.67.0.22");
}

#[test]
fn test_services_round_trip_in_every_reachability() {
    let reachabilities = [
        Reachability::NotChecked,
        Reachability::Checking,
        Reachability::Reachable {
            checked_at: at(1_764_320_520),
        },
        Reachability::Unreachable {
            checked_at: at(1_764_320_520),
        },
    ];
    round_trip::<_, v1::ServiceList>(ServiceList {
        services: reachabilities
            .into_iter()
            .map(|reachability| ServiceEntry {
                peer: name("nas-04"),
                service: spec("Photos web app", Protocol::Tcp, 8080),
                reachability,
            })
            .collect(),
    });
    round_trip::<_, v1::LocalServiceList>(vec![
        LocalService {
            service: leveled_spec("Game server", Protocol::Udp, 27015, AccessLevel::Full),
            announced: true,
        },
        LocalService {
            service: spec("Printer settings page", Protocol::Tcp, 631),
            announced: false,
        },
    ]);
}

#[test]
fn test_every_access_level_round_trips_in_a_spec() {
    for level in [AccessLevel::Lan, AccessLevel::Internet, AccessLevel::Full] {
        round_trip::<_, v1::ServiceSpec>(leveled_spec("SSH", Protocol::Tcp, 22, level));
    }
}

fn view(announced: AccessLevel, local_level: Option<AccessLevel>) -> ServiceView {
    ServiceView {
        entry: ServiceEntry {
            peer: name("nas-04"),
            service: leveled_spec("Photos web app", Protocol::Tcp, 8080, announced),
            reachability: Reachability::NotChecked,
        },
        local_level,
        local_level_for_profile: false,
    }
}

#[test]
fn test_service_views_round_trip_with_and_without_an_override() {
    let views = vec![
        view(AccessLevel::Lan, None),
        view(AccessLevel::Internet, Some(AccessLevel::Full)),
        view(AccessLevel::Full, Some(AccessLevel::Lan)),
        ServiceView {
            local_level_for_profile: true,
            ..view(AccessLevel::Lan, Some(AccessLevel::Full))
        },
    ];
    let list = v1::ServiceList::from(views.clone());
    let decoded = v1::ServiceList::decode(list.encode_to_vec().as_slice()).unwrap();
    assert_eq!(Vec::<ServiceView>::try_from(decoded).unwrap(), views);
}

#[test]
fn test_service_list_says_when_it_is_the_saved_list() {
    let views = vec![view(AccessLevel::Lan, None)];
    let live = contract::service_list_to_proto(views.clone(), None);
    assert_eq!(contract::service_list_as_of(&live).unwrap(), None);
    assert_eq!(v1::ServiceList::from(views.clone()), live);

    let saved = contract::service_list_to_proto(views.clone(), Some(at(1_764_320_100)));
    let decoded = v1::ServiceList::decode(saved.encode_to_vec().as_slice()).unwrap();
    assert_eq!(
        contract::service_list_as_of(&decoded).unwrap(),
        Some(at(1_764_320_100))
    );
    assert_eq!(Vec::<ServiceView>::try_from(decoded).unwrap(), views);
}

#[test]
fn test_service_entry_message_carries_announced_local_and_effective_levels() {
    let message = v1::ServiceEntry::from(view(AccessLevel::Internet, Some(AccessLevel::Full)));
    assert_eq!(
        message.announced_level,
        i32::from(v1::AccessLevel::Internet)
    );
    assert_eq!(message.local_level, Some(i32::from(v1::AccessLevel::Full)));
    assert_eq!(message.effective_level, i32::from(v1::AccessLevel::Full));
    assert_eq!(
        message.service.map(|service| service.level),
        Some(i32::from(v1::AccessLevel::Internet))
    );

    let plain = v1::ServiceEntry::from(view(AccessLevel::Internet, None).entry);
    assert_eq!(plain.local_level, None);
    assert_eq!(plain.effective_level, i32::from(v1::AccessLevel::Internet));
}

#[test]
fn test_service_level_change_round_trips_to_set_and_to_clear() {
    for level in [None, Some(AccessLevel::Internet)] {
        let change = ServiceLevelChange {
            peer: name("nas-04"),
            protocol: Protocol::Tcp,
            port: NonZeroU16::new(8080).unwrap(),
            level,
            profile: None,
        };
        let message = v1::SetServiceLevelRequest::from(change.clone());
        assert_eq!(message.level.is_some(), level.is_some());
        let decoded = v1::SetServiceLevelRequest::decode(message.encode_to_vec().as_slice());
        assert_eq!(
            ServiceLevelChange::try_from(decoded.unwrap()).unwrap(),
            change
        );
    }
    let with_profile = ServiceLevelChange {
        peer: name("nas-04"),
        protocol: Protocol::Udp,
        port: NonZeroU16::new(53).unwrap(),
        level: Some(AccessLevel::Full),
        profile: Some("work".to_owned()),
    };
    let message = v1::SetServiceLevelRequest::from(with_profile.clone());
    assert_eq!(ServiceLevelChange::try_from(message).unwrap(), with_profile);
}

#[test]
fn test_rule_lists_round_trip_in_order() {
    let mut lists = RuleLists::new();
    lists
        .add(RuleListKind::Never, rule("media.example.com"))
        .unwrap();
    lists
        .add(RuleListKind::Always, rule("example.com"))
        .unwrap();
    let exact = RoutingRule::parse("intranet.example.org", DomainMatch::Exact).unwrap();
    lists.add(RuleListKind::Always, exact).unwrap();
    lists
        .add(RuleListKind::Never, rule("198.51.100.7"))
        .unwrap();
    lists
        .add(RuleListKind::Always, rule("203.0.113.0/24"))
        .unwrap();
    round_trip::<_, v1::RuleLists>(lists);
}

#[test]
fn test_app_rules_round_trip_in_a_list_and_alone() {
    let mut lists = RuleLists::new();
    for (kind, value) in [
        (RuleListKind::Always, "example.com"),
        (RuleListKind::Always, "app:/usr/bin/firefox"),
        (RuleListKind::Never, r"app:C:\Program Files\Foo\foo.exe"),
        (RuleListKind::Never, "app:com.apple.Safari"),
    ] {
        lists.add(kind, rule(value)).unwrap();
    }
    round_trip::<_, v1::RuleLists>(lists);

    round_trip::<_, v1::RoutingRule>(rule("app:/opt/C#/run"));
}

#[test]
fn test_rules_for_ports_and_for_a_profile_round_trip_in_a_list() {
    let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([7; 32]));
    let mut lists = RuleLists::new();
    for value in ["app:discord", "udp/50000-65535", "tcp/443"] {
        lists.add(RuleListKind::Always, rule(value)).unwrap();
    }
    lists.add(RuleListKind::Never, rule("tcp/25")).unwrap();
    for value in ["app:discord", "tcp/443"] {
        assert!(lists.set_via(&rule(value), Some(hub)));
    }

    let message = v1::RuleLists::from(lists.clone());

    let profiles: Vec<Option<&str>> = message
        .always
        .iter()
        .map(|rule| rule.profile.as_deref())
        .collect();
    let id = hub.to_text();
    assert_eq!(profiles, [Some(id.as_str()), None, Some(id.as_str())]);
    round_trip::<_, v1::RuleLists>(lists);
    round_trip::<_, v1::RoutingRule>(rule("udp/50000-65535"));
}

#[test]
fn test_a_never_rule_reads_without_the_profile_it_names() {
    let message = v1::RoutingRule {
        profile: Some(ProfileId::from_hub_key(WgPublicKey::from_bytes([7; 32])).to_text()),
        ..rule("tcp/25").into()
    };

    let lists = RuleLists::try_from(v1::RuleLists {
        always: Vec::new(),
        never: vec![message],
    })
    .unwrap();

    assert_eq!(lists.via(&rule("tcp/25")), None);
}

#[test]
fn test_a_rule_with_an_empty_profile_reads_as_the_selected_profiles() {
    let message = v1::RoutingRule {
        profile: Some(String::new()),
        ..rule("app:/usr/bin/firefox").into()
    };

    let lists = RuleLists::try_from(v1::RuleLists {
        always: vec![message],
        never: Vec::new(),
    })
    .unwrap();

    assert_eq!(lists.via(&rule("app:/usr/bin/firefox")), None);
    assert_eq!(lists.counts().always, 1);
}

#[test]
fn test_app_rule_with_a_bad_id_is_refused_with_the_field() {
    for id in ["", " /usr/bin/x", "a\nb"] {
        let message = v1::RoutingRule {
            rule: Some(v1::routing_rule::Rule::App(v1::AppRule {
                id: id.to_owned(),
                profile: None,
            })),
            profile: None,
        };

        let error = RoutingRule::try_from(message).unwrap_err();

        assert!(
            matches!(
                error,
                MappingError::Invalid {
                    field: "RoutingRule.app.id",
                    source: ValidationError::AppId(_)
                }
            ),
            "{id:?}"
        );
    }
}

#[test]
fn test_rule_import_round_trips() {
    round_trip::<_, v1::RuleImport>(RuleImport {
        added: RuleCounts {
            always: 6,
            never: 3,
        },
        skipped: vec![
            SkippedLine {
                line: 2,
                text: "example.com".to_owned(),
                reason: SkipReason::AlreadyIn(RuleListKind::Always),
            },
            SkippedLine {
                line: 7,
                text: "300.1.1.1".to_owned(),
                reason: SkipReason::Invalid(ValidationError::Address {
                    input: "300.1.1.1".to_owned(),
                }),
            },
            SkippedLine {
                line: 9,
                text: "[sometimes]".to_owned(),
                reason: SkipReason::Invalid(ValidationError::RuleListHeader {
                    input: "[sometimes]".to_owned(),
                }),
            },
            SkippedLine {
                line: 10,
                text: "lost.example".to_owned(),
                reason: SkipReason::Invalid(ValidationError::RuleOutsideList),
            },
        ],
    });
}

#[test]
fn test_bundle_summary_round_trips() {
    round_trip::<_, v1::BundleSummary>(BundleSummary {
        peer: node(),
        exits: vec![Exit::Reality],
        overlay: Overlay::DEFAULT,
        hub: None,
    });
    round_trip::<_, v1::BundleSummary>(BundleSummary {
        peer: node(),
        exits: vec![Exit::Reality],
        overlay: "10.67.0.0/24".parse().unwrap(),
        hub: Some(BundleHub {
            id: ProfileId::from_hub_key(WgPublicKey::from_bytes([7; 32])),
            name: "office".parse().unwrap(),
            replaces: true,
        }),
    });
}

#[test]
fn test_every_admin_action_round_trips() {
    let cdn = |edge: Option<&str>| CdnSettings {
        domain: "cdn.example.com".parse().unwrap(),
        origin_port: CdnPort::new(8443).unwrap(),
        edge: edge.map(|edge| edge.parse().unwrap()),
    };
    let actions = [
        AdminAction::Unlock,
        AdminAction::AddPeer { peer: phone() },
        AdminAction::AddPeer { peer: node() },
        AdminAction::RevokePeer {
            name: name("laptop-02"),
        },
        AdminAction::ReaddressPeer {
            name: name("nas-04"),
            host: host(24),
        },
        AdminAction::ExportBundle {
            name: name("phone-05"),
        },
        AdminAction::SetPeerServices {
            name: name("desk-01"),
            services: vec![
                spec("SSH", Protocol::Tcp, 22),
                leveled_spec("Web", Protocol::Tcp, 443, AccessLevel::Full),
            ],
        },
        AdminAction::SetRealitySni {
            sni: "www.example.com".parse().unwrap(),
        },
        AdminAction::SetCdn {
            cdn: Some(cdn(Some("104.16.0.1"))),
        },
        AdminAction::SetCdn {
            cdn: Some(cdn(Some("edge.example.net"))),
        },
        AdminAction::SetCdn {
            cdn: Some(cdn(None)),
        },
        AdminAction::SetCdn { cdn: None },
        AdminAction::SetPhoneApp {
            name: name("phone-05"),
            app: PhoneApp::Groupn,
        },
        AdminAction::SetPhoneApp {
            name: name("phone-05"),
            app: PhoneApp::SingBox,
        },
        AdminAction::SetPeerNames {
            name: name("nas-04"),
            names: vec![name("bank"), name("files")],
        },
        AdminAction::SetPeerNames {
            name: name("nas-04"),
            names: Vec::new(),
        },
    ];
    for action in actions {
        round_trip_in::<_, v1::AdminAction>(action.clone());
        round_trip_in::<_, v1::CreateAdminChallengeRequest>(AdminChallengeRequest { action });
    }
}

#[test]
fn test_admin_challenge_and_signature_round_trip() {
    round_trip_in::<_, v1::AdminChallenge>(AdminChallenge {
        nonce: nonce(),
        action: AdminAction::RevokePeer {
            name: name("laptop-02"),
        },
        issued_at: at(1_764_262_500),
        expires_at: at(1_764_262_560),
        message: "GrouPN admin challenge v1\naction: {\"action\":\"unlock\"}\n".to_owned(),
    });
    let signature: SshSignature =
        "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n"
            .parse()
            .unwrap();
    round_trip::<_, v1::RunAdminActionRequest>(SignedAdminAction {
        nonce: nonce(),
        signature,
    });
}

fn every_api_error() -> Vec<ApiError> {
    vec![
        ApiError::NotAPeer,
        ApiError::PeerNotFound {
            name: name("laptop-09"),
        },
        ApiError::NameTaken {
            name: name("desk-01"),
        },
        ApiError::AddressTaken {
            host: host(22),
            by: name("desk-01"),
        },
        ApiError::PoolFull,
        ApiError::AdminOnly,
        ApiError::Invalid {
            message: "a peer cannot announce port 0".to_owned(),
        },
        ApiError::ChallengeUnknown,
        ApiError::ChallengeUsed,
        ApiError::ChallengeExpired,
        ApiError::SignatureInvalid,
        ApiError::KeyNotAdmin,
        ApiError::Internal,
    ]
}

#[test]
fn test_audit_log_round_trips_with_every_refusal() {
    let signer = AdminKeyRef {
        fingerprint: fingerprint_text().parse().unwrap(),
        algorithm: AdminKeyAlgorithm::SkEd25519,
        comment: "you@laptop-07".to_owned(),
    };
    let mut entries = vec![AuditEntry {
        at: at(1_764_262_500),
        action: AdminAction::RevokePeer {
            name: name("laptop-02"),
        },
        signer: Some(AdminKeyRef {
            algorithm: AdminKeyAlgorithm::Ed25519,
            ..signer.clone()
        }),
        outcome: AuditOutcome::Done,
    }];
    entries.extend(every_api_error().into_iter().map(|reason| AuditEntry {
        at: at(1_764_200_000),
        action: AdminAction::Unlock,
        signer: None,
        outcome: AuditOutcome::Refused { reason },
    }));
    entries.push(AuditEntry {
        at: at(1_764_200_001),
        action: AdminAction::Unlock,
        signer: Some(signer),
        outcome: AuditOutcome::Refused {
            reason: ApiError::KeyNotAdmin,
        },
    });
    let entries = entries.into_iter().map(LoggedEntry::Known).collect();
    round_trip_in::<_, v1::AuditLog>(AuditLog { entries });
}

#[test]
fn test_audit_log_round_trips_lines_a_newer_hub_wrote() {
    let newer = |outcome| {
        LoggedEntry::Newer(NewerEntry {
            at: at(1_764_200_000),
            signer: None,
            outcome,
        })
    };
    let entries = vec![newer(NewerOutcome::Done), newer(NewerOutcome::Refused)];
    round_trip_in::<_, v1::AuditLog>(AuditLog { entries });

    let known = LoggedEntry::Known(AuditEntry {
        at: at(1_764_200_000),
        action: AdminAction::Unlock,
        signer: None,
        outcome: AuditOutcome::Done,
    });
    let mut unread = v1::AuditEntry::from(InOverlay::new(known, Overlay::DEFAULT));
    unread.action = Some(v1::AdminAction { action: None });
    assert_eq!(
        LoggedEntry::try_from(unread).unwrap(),
        newer(NewerOutcome::Done),
        "a case this build does not know reads as unset"
    );
}

#[test]
fn test_server_settings_round_trip_with_and_without_the_cdn() {
    let cdn = CdnSettings {
        domain: "cdn.example.com".parse().unwrap(),
        origin_port: CdnPort::new(2053).unwrap(),
        edge: Some("198.51.100.7".parse().unwrap()),
    };
    for cdn in [Some(cdn), None] {
        round_trip::<_, v1::ServerSettings>(AdminSettings {
            reality_sni: "www.example.com".parse().unwrap(),
            cdn,
        });
    }
    let bad = v1::ServerSettings {
        reality_sni: "not a domain".to_owned(),
        cdn: None,
    };
    assert!(AdminSettings::try_from(bad).is_err());
}

fn every_validation_error() -> Vec<ValidationError> {
    let encoded = [
        EncodedKind::WgPrivateKey,
        EncodedKind::WgPublicKey,
        EncodedKind::RealityPrivateKey,
        EncodedKind::RealityPublicKey,
        EncodedKind::ShortId,
        EncodedKind::VlessUuid,
        EncodedKind::TlsPrivateKey,
        EncodedKind::Certificate,
        EncodedKind::CdnPath,
        EncodedKind::KeyFingerprint,
        EncodedKind::Nonce,
        EncodedKind::SshSignature,
    ];
    let labels = [
        LabelProblem::Empty,
        LabelProblem::TooLong,
        LabelProblem::Uppercase,
        LabelProblem::BadCharacter,
        LabelProblem::HyphenAtEdge,
    ];
    let domains = [
        DomainProblem::Empty,
        DomainProblem::NotAscii,
        DomainProblem::TooLong,
        DomainProblem::Label(LabelProblem::HyphenAtEdge),
        DomainProblem::NumericLastLabel,
    ];
    let texts = [
        TextProblem::Empty,
        TextProblem::TooLong,
        TextProblem::ControlCharacter,
        TextProblem::EdgeWhitespace,
    ];
    let mut errors: Vec<ValidationError> =
        encoded.into_iter().map(ValidationError::Encoding).collect();
    errors.extend(labels.into_iter().map(|problem| ValidationError::PeerName {
        name: "Laptop".to_owned(),
        problem,
    }));
    errors.extend(domains.into_iter().map(|problem| ValidationError::Domain {
        input: "-bad.example".to_owned(),
        problem,
    }));
    errors.extend(texts.into_iter().map(ValidationError::ServiceName));
    errors.extend(texts.into_iter().map(ValidationError::AppId));
    errors.extend(texts.into_iter().map(ValidationError::AdapterId));
    errors.push(ValidationError::AdapterLine {
        input: "prefer x eth0".to_owned(),
    });
    errors.push(ValidationError::Ports {
        input: "tcp/443-80".to_owned(),
    });
    errors.extend([
        ValidationError::HostNumber(255),
        ValidationError::NotInOverlay(Ipv4Addr::new(10, 67, 0, 3)),
        ValidationError::Address {
            input: "300.1.1.1".to_owned(),
        },
        ValidationError::HostBitsSet {
            input: "203.0.113.7/24".to_owned(),
            network: "203.0.113.0/24".parse().unwrap(),
        },
        ValidationError::ZeroPrefix,
        ValidationError::SubnetInOverlay("10.66.0.0/16".parse().unwrap()),
        ValidationError::DuplicateSubnet("192.168.50.0/24".parse().unwrap()),
        ValidationError::SubnetsOnApp,
        ValidationError::CdnPort(443),
        ValidationError::AccessLevel {
            input: "wan".to_owned(),
        },
    ]);
    errors
}

#[test]
fn test_every_error_round_trips() {
    let mut errors: Vec<Error> = every_api_error().into_iter().map(Error::Server).collect();
    errors.extend(every_validation_error().into_iter().map(Error::Invalid));
    errors.push(Error::Rule(RuleError::AlreadyInList {
        rule: rule("example.com"),
        list: RuleListKind::Always,
    }));
    errors.extend(
        [
            AgentError::NoProfile,
            AgentError::NotConnected,
            AgentError::LanUnavailable {
                profile: Profile::Internet,
            },
            AgentError::ServerUnreachable,
            AgentError::Busy,
            AgentError::ExitUnavailable { exit: Exit::Cdn },
            AgentError::RuleNotFound {
                rule: rule("203.0.113.0/24"),
            },
            AgentError::BundleNotRecognized,
            AgentError::BundleForPhone {
                name: name("phone-03"),
            },
            AgentError::AgentFailure,
            AgentError::ApplyFailed {
                detail: "could not apply the rules: nft is not installed".to_owned(),
            },
            AgentError::PortInUse {
                port: 51821,
                by: Some("wgframe.exe".to_owned()),
            },
            AgentError::PortInUse {
                port: 51821,
                by: None,
            },
            AgentError::ServiceNotFound {
                peer: name("nas-04"),
                protocol: Protocol::Udp,
                port: NonZeroU16::new(53).unwrap(),
            },
            AgentError::ProfileNotFound {
                profile: "nowhere".to_owned(),
            },
            AgentError::ProfileConflict {
                detail: "old's overlay 10.66.0.0/24 overlaps dehost's 10.66.0.0/24".to_owned(),
            },
        ]
        .into_iter()
        .map(Error::Agent),
    );
    for error in errors {
        round_trip_in::<_, v1::Error>(error);
    }
}

fn sample_profile() -> ClientProfile {
    ClientProfile {
        peer: node(),
        wg_private_key: WgPrivateKey::from_bytes([1; 32]),
        vless_uuid: VlessUuid::from_bytes([2; 16]),
        server: ServerEndpoint {
            address: Ipv4Addr::new(203, 0, 113, 10),
            reality_sni: "www.example.com".parse().unwrap(),
            reality_public_key: RealityPublicKey::from_bytes([3; 32]),
            short_id: ShortId::from_bytes([4; 8]),
            wg_public_key: WgPublicKey::from_bytes([5; 32]),
            reality_port: 443,
        },
        cdn: None,
        lan_routes: vec!["10.66.0.0/24".parse().unwrap()],
        app_hosts: vec![host(26)],
        node_mtu: 60000,
        app_mtu: 9000,
        overlay: Overlay::DEFAULT,
    }
}

#[test]
fn test_admin_outcome_maps_every_variant_and_exports_bundles_as_files() {
    use v1::admin_outcome::Outcome;

    let export = |profile: ClientProfile| {
        vec![v1::ExportedFile {
            name: format!("{}.groupn", profile.peer.name()),
            content: b"opaque bundle bytes".to_vec(),
        }]
    };
    let lease = AddressLease {
        peer: name("nas-04"),
        host: host(24),
        since: at(1_764_262_500),
    };
    let cases = [
        AdminOutcome::Unlocked,
        AdminOutcome::PeerAdded { peer: phone() },
        AdminOutcome::PeerRevoked {
            name: name("laptop-02"),
        },
        AdminOutcome::PeerReaddressed {
            lease: lease.clone(),
        },
        AdminOutcome::BundleExported {
            profile: Box::new(sample_profile()),
        },
        AdminOutcome::PeerServicesSet {
            name: name("desk-01"),
        },
        AdminOutcome::SettingsChanged { root_step: None },
        AdminOutcome::SettingsChanged {
            root_step: Some(CDN_ON_STEP.to_owned()),
        },
        AdminOutcome::PhoneAppSet {
            name: name("phone-05"),
            app: PhoneApp::Groupn,
        },
    ];
    let outcomes: Vec<Outcome> = cases
        .into_iter()
        .map(|outcome| {
            admin_outcome_to_proto(outcome, Overlay::DEFAULT, export)
                .outcome
                .unwrap()
        })
        .collect();
    assert!(matches!(outcomes[0], Outcome::Unlocked(_)));
    assert!(matches!(&outcomes[1], Outcome::PeerAdded(added)
        if Peer::try_from(added.peer.clone().unwrap()).unwrap() == phone()));
    assert!(matches!(&outcomes[2], Outcome::PeerRevoked(revoked) if revoked.name == "laptop-02"));
    assert!(matches!(&outcomes[3], Outcome::PeerReaddressed(readdressed)
        if AddressLease::try_from(readdressed.lease.clone().unwrap()).unwrap() == lease));
    let Outcome::BundleExported(exported) = &outcomes[4] else {
        panic!("expected BundleExported, got {:?}", outcomes[4]);
    };
    let file = exported.file.as_ref().unwrap();
    assert_eq!(file.name, "nas-04.groupn");
    assert_eq!(file.content, b"opaque bundle bytes");
    assert_eq!(exported.files, std::slice::from_ref(file));
    assert!(matches!(&outcomes[5], Outcome::PeerServicesSet(set) if set.name == "desk-01"));
    assert!(matches!(&outcomes[6], Outcome::SettingsChanged(changed)
        if changed.root_step.is_none()));
    assert!(matches!(&outcomes[7], Outcome::SettingsChanged(changed)
        if changed.root_step.as_deref() == Some(CDN_ON_STEP)));
    assert!(matches!(&outcomes[8], Outcome::PhoneAppSet(set)
        if set.name == "phone-05" && set.groupn_app));
}

#[test]
fn test_admin_outcome_with_several_files_leaves_the_single_file_unset() {
    use v1::admin_outcome::Outcome;

    let export = |_: ClientProfile| {
        ["sing-box-lan.json", "sing-box-full.json"]
            .map(|name| v1::ExportedFile {
                name: name.to_owned(),
                content: b"{}".to_vec(),
            })
            .to_vec()
    };
    let outcome = AdminOutcome::BundleExported {
        profile: Box::new(sample_profile()),
    };
    let Some(Outcome::BundleExported(exported)) =
        admin_outcome_to_proto(outcome, Overlay::DEFAULT, export).outcome
    else {
        panic!("expected BundleExported");
    };
    assert_eq!(exported.file, None);
    assert_eq!(exported.files.len(), 2);
}

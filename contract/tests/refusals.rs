//! Messages the mapping refuses, and the ones it reads leniently on purpose.

use contract::{MappingError, v1};
use prost::Message;
use shared::{
    AgentStatus, ConnectionState, HostNumber, LabelProblem, Peer, Profile, RoutingRule, RuleLists,
    Selection, ServiceSpec, ValidationError, api::AdminChallenge,
};

fn reality_full() -> v1::Selection {
    v1::Selection {
        profile: v1::Profile::Full.into(),
        exit: v1::Exit::Reality.into(),
    }
}

#[test]
fn test_missing_required_message_is_refused() {
    assert_eq!(
        AgentStatus::try_from(v1::AgentStatus::default()),
        Err(MappingError::Missing {
            field: "AgentStatus.connection"
        })
    );
}

#[test]
fn test_admin_challenge_without_its_message_is_refused() {
    assert_eq!(
        AdminChallenge::try_from(v1::AdminChallenge::default()),
        Err(MappingError::Missing {
            field: "AdminChallenge.message"
        })
    );
}

#[test]
fn test_unspecified_and_unknown_enum_values_are_refused() {
    let unspecified = v1::Selection {
        profile: v1::Profile::Unspecified.into(),
        ..reality_full()
    };
    assert_eq!(
        Selection::try_from(unspecified),
        Err(MappingError::Unspecified {
            field: "Selection.profile"
        })
    );
    let unknown = v1::Selection {
        profile: 99,
        ..reality_full()
    };
    assert_eq!(
        Selection::try_from(unknown),
        Err(MappingError::UnknownValue {
            field: "Selection.profile",
            value: 99
        })
    );
}

#[test]
fn test_prost_getter_turns_an_unknown_value_into_a_refusal() {
    let request = v1::SetProfileRequest { profile: 42 };
    assert_eq!(
        Profile::try_from(request.profile()),
        Err(MappingError::Unspecified { field: "Profile" })
    );
    let request = v1::SetProfileRequest {
        profile: v1::Profile::Lan.into(),
    };
    assert_eq!(Profile::try_from(request.profile()), Ok(Profile::Lan));
}

#[test]
fn test_fractional_seconds_are_refused() {
    let connected = v1::ConnectionState {
        state: Some(v1::connection_state::State::Connected(
            v1::connection_state::Connected {
                selection: Some(reality_full()),
                since: Some(prost_types::Timestamp {
                    seconds: 1_764_320_040,
                    nanos: 5,
                }),
            },
        )),
    };
    assert_eq!(
        ConnectionState::try_from(connected),
        Err(MappingError::FractionalSeconds {
            field: "ConnectionState.since"
        })
    );
}

#[test]
fn test_port_outside_its_range_is_refused() {
    let spec = |port| v1::ServiceSpec {
        name: "SSH".to_owned(),
        transport: v1::Transport::Tcp.into(),
        port,
    };
    for port in [0, 70_000] {
        assert!(matches!(
            ServiceSpec::try_from(spec(port)),
            Err(MappingError::OutOfRange {
                field: "ServiceSpec.port",
                ..
            })
        ));
    }
    assert_eq!(ServiceSpec::try_from(spec(22)).unwrap().port.get(), 22);
}

#[test]
fn test_typed_value_is_refused_with_its_validation_error() {
    let peer = v1::Peer {
        name: "Laptop".to_owned(),
        kind: v1::DeviceKind::Node.into(),
        host: Some(v1::OverlayHost {
            number: 27,
            address: String::new(),
        }),
        subnets: vec![],
    };
    let error = Peer::try_from(peer).unwrap_err();
    assert_eq!(
        error.validation(),
        Some(&ValidationError::PeerName {
            name: "Laptop".to_owned(),
            problem: LabelProblem::Uppercase
        })
    );
    let status = tonic::Status::from(error);
    assert_eq!(status.code(), tonic::Code::InvalidArgument);
}

#[test]
fn test_phone_with_subnets_is_refused() {
    let phone = v1::Peer {
        name: "phone-05".to_owned(),
        kind: v1::DeviceKind::App.into(),
        host: Some(v1::OverlayHost {
            number: 26,
            address: String::new(),
        }),
        subnets: vec!["192.168.50.0/24".to_owned()],
    };
    assert!(matches!(
        Peer::try_from(phone),
        Err(MappingError::Invalid {
            source: ValidationError::SubnetsOnApp,
            ..
        })
    ));
}

#[test]
fn test_overlay_host_address_is_ignored_on_input() {
    let host = v1::OverlayHost {
        number: 22,
        address: "not an address".to_owned(),
    };
    assert_eq!(HostNumber::try_from(host).unwrap().get(), 22);
}

#[test]
fn test_range_rules_are_read_as_shared_stores_them() {
    let cidr = |text: &str| v1::RoutingRule {
        rule: Some(v1::routing_rule::Rule::Cidr(text.to_owned())),
    };
    assert_eq!(
        RoutingRule::try_from(cidr("203.0.113.7/32")).unwrap(),
        RoutingRule::Ip("203.0.113.7".parse().unwrap())
    );
    assert!(matches!(
        RoutingRule::try_from(cidr("0.0.0.0/0")),
        Err(MappingError::Invalid {
            source: ValidationError::ZeroPrefix,
            ..
        })
    ));
    assert!(matches!(
        RoutingRule::try_from(cidr("example.com")),
        Err(MappingError::Invalid {
            source: ValidationError::Address { .. },
            ..
        })
    ));
    let ip = v1::RoutingRule {
        rule: Some(v1::routing_rule::Rule::Ip("300.1.1.1".to_owned())),
    };
    assert!(matches!(
        RoutingRule::try_from(ip),
        Err(MappingError::Invalid {
            field: "RoutingRule.ip",
            ..
        })
    ));
}

#[test]
fn test_same_rule_in_both_lists_is_refused() {
    let address = |text: &str| v1::RoutingRule {
        rule: Some(v1::routing_rule::Rule::Ip(text.to_owned())),
    };
    let lists = v1::RuleLists {
        always: vec![address("198.51.100.7")],
        never: vec![address("198.51.100.7")],
    };
    assert!(matches!(
        RuleLists::try_from(lists),
        Err(MappingError::Rule(_))
    ));
}

#[test]
fn test_oneof_case_from_a_newer_contract_reads_as_missing() {
    // Field 9 of ConnectionState, an empty message: a state this build does not know.
    let newer = [0x4a, 0x00];
    let decoded = v1::ConnectionState::decode(newer.as_slice()).unwrap();
    assert_eq!(
        ConnectionState::try_from(decoded),
        Err(MappingError::Missing {
            field: "ConnectionState.state"
        })
    );
}

#[test]
fn test_unknown_fields_from_a_newer_contract_are_ignored() {
    let mut bytes = reality_full().encode_to_vec();
    bytes.extend([0x4a, 0x00]);
    let decoded = v1::Selection::decode(bytes.as_slice()).unwrap();
    assert_eq!(Selection::try_from(decoded).unwrap().profile, Profile::Full);
}

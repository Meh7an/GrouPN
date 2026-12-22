//! Errors: the server's, validation, rule lists and the agent's own.

use shared::{
    DomainProblem, EncodedKind, LabelProblem, RuleError, TextProblem, ValidationError,
    api::ApiError,
};

use super::{EnumField, InOverlay, convert, number, parse, parse_address, required, service_port};
use crate::{
    AgentError, Error, MappingError,
    v1::{self, agent_error, api_error, error, rule_error, validation_error},
};

enum_mapping!(EncodedKind <=> EncodedKind {
    WgPrivateKey <=> WgPrivateKey,
    WgPublicKey <=> WgPublicKey,
    RealityPrivateKey <=> RealityPrivateKey,
    RealityPublicKey <=> RealityPublicKey,
    ShortId <=> ShortId,
    VlessUuid <=> VlessUuid,
    TlsPrivateKey <=> TlsPrivateKey,
    Certificate <=> Certificate,
    CdnPath <=> CdnPath,
    KeyFingerprint <=> KeyFingerprint,
    Nonce <=> Nonce,
    SshSignature <=> SshSignature,
});

enum_mapping!(LabelProblem <=> LabelProblem {
    Empty <=> Empty,
    TooLong <=> TooLong,
    Uppercase <=> Uppercase,
    BadCharacter <=> BadCharacter,
    HyphenAtEdge <=> HyphenAtEdge,
});

enum_mapping!(TextProblem <=> TextProblem {
    Empty <=> Empty,
    TooLong <=> TooLong,
    ControlCharacter <=> ControlCharacter,
    EdgeWhitespace <=> EdgeWhitespace,
});

impl From<InOverlay<Error>> for v1::Error {
    fn from(error: InOverlay<Error>) -> Self {
        use error::Kind;

        let overlay = error.overlay;
        let kind = match error.value {
            Error::Server(error) => Kind::Server(InOverlay::new(error, overlay).into()),
            Error::Invalid(error) => Kind::Invalid(error.into()),
            Error::Rule(error) => Kind::Rule(error.into()),
            Error::Agent(error) => Kind::Agent(error.into()),
        };
        Self { kind: Some(kind) }
    }
}

impl TryFrom<v1::Error> for Error {
    type Error = MappingError;

    fn try_from(error: v1::Error) -> Result<Self, Self::Error> {
        use error::Kind;

        Ok(match required(error.kind, "Error.kind")? {
            Kind::Server(error) => Self::Server(error.try_into()?),
            Kind::Invalid(error) => Self::Invalid(error.try_into()?),
            Kind::Rule(error) => Self::Rule(error.try_into()?),
            Kind::Agent(error) => Self::Agent(error.try_into()?),
        })
    }
}

impl From<InOverlay<ApiError>> for v1::ApiError {
    fn from(error: InOverlay<ApiError>) -> Self {
        use api_error::{
            AddressTaken, AdminOnly, ChallengeExpired, ChallengeUnknown, ChallengeUsed, Code,
            Invalid, KeyNotAdmin, NameTaken, NotAPeer, PeerNotFound, PoolFull, ServerFailure,
            SignatureInvalid,
        };

        let overlay = error.overlay;
        let error = error.value;
        let code = match error {
            ApiError::NotAPeer => Code::NotAPeer(NotAPeer {}),
            ApiError::PeerNotFound { name } => Code::PeerNotFound(PeerNotFound {
                name: name.to_string(),
            }),
            ApiError::NameTaken { name } => Code::NameTaken(NameTaken {
                name: name.to_string(),
            }),
            ApiError::AddressTaken { host, by } => Code::AddressTaken(AddressTaken {
                host: Some(InOverlay::new(host, overlay).into()),
                by: by.to_string(),
            }),
            ApiError::PoolFull => Code::PoolFull(PoolFull {}),
            ApiError::AdminOnly => Code::AdminOnly(AdminOnly {}),
            ApiError::Invalid { message } => Code::Invalid(Invalid { message }),
            ApiError::ChallengeUnknown => Code::ChallengeUnknown(ChallengeUnknown {}),
            ApiError::ChallengeUsed => Code::ChallengeUsed(ChallengeUsed {}),
            ApiError::ChallengeExpired => Code::ChallengeExpired(ChallengeExpired {}),
            ApiError::SignatureInvalid => Code::SignatureInvalid(SignatureInvalid {}),
            ApiError::KeyNotAdmin => Code::KeyNotAdmin(KeyNotAdmin {}),
            ApiError::Internal => Code::ServerFailure(ServerFailure {}),
        };
        Self { code: Some(code) }
    }
}

impl TryFrom<v1::ApiError> for ApiError {
    type Error = MappingError;

    fn try_from(error: v1::ApiError) -> Result<Self, Self::Error> {
        use api_error::Code;

        Ok(match required(error.code, "ApiError.code")? {
            Code::NotAPeer(_) => Self::NotAPeer,
            Code::PeerNotFound(error) => Self::PeerNotFound {
                name: parse(&error.name, "ApiError.PeerNotFound.name")?,
            },
            Code::NameTaken(error) => Self::NameTaken {
                name: parse(&error.name, "ApiError.NameTaken.name")?,
            },
            Code::AddressTaken(error) => Self::AddressTaken {
                host: convert(error.host, "ApiError.AddressTaken.host")?,
                by: parse(&error.by, "ApiError.AddressTaken.by")?,
            },
            Code::PoolFull(_) => Self::PoolFull,
            Code::AdminOnly(_) => Self::AdminOnly,
            Code::Invalid(error) => Self::Invalid {
                message: error.message,
            },
            Code::ChallengeUnknown(_) => Self::ChallengeUnknown,
            Code::ChallengeUsed(_) => Self::ChallengeUsed,
            Code::ChallengeExpired(_) => Self::ChallengeExpired,
            Code::SignatureInvalid(_) => Self::SignatureInvalid,
            Code::KeyNotAdmin(_) => Self::KeyNotAdmin,
            Code::ServerFailure(_) => Self::Internal,
        })
    }
}

impl From<ValidationError> for v1::ValidationError {
    fn from(error: ValidationError) -> Self {
        use validation_error as invalid;
        use validation_error::Problem;

        let problem = match error {
            ValidationError::Encoding(kind) => Problem::Encoding(invalid::Encoding {
                kind: kind.encode(),
            }),
            ValidationError::PeerName { name, problem }
            | ValidationError::ProfileName { name, problem } => {
                Problem::PeerName(invalid::PeerName {
                    name,
                    problem: problem.encode(),
                })
            }
            ValidationError::Slot(slot) => Problem::Address(invalid::Address {
                input: format!("slot {slot}"),
            }),
            ValidationError::HostNumber(value) => Problem::HostNumber(invalid::HostNumber {
                value: u32::from(value),
            }),
            ValidationError::NotInOverlay(address) => {
                Problem::NotInOverlay(invalid::NotInOverlay {
                    address: address.to_string(),
                })
            }
            ValidationError::Address { input } => Problem::Address(invalid::Address { input }),
            ValidationError::Overlay(network) => Problem::Address(invalid::Address {
                input: network.to_string(),
            }),
            ValidationError::HostBitsSet { input, network } => {
                Problem::HostBitsSet(invalid::HostBitsSet {
                    input,
                    network: network.to_string(),
                })
            }
            ValidationError::ZeroPrefix => Problem::ZeroPrefix(invalid::ZeroPrefix {}),
            ValidationError::Domain { input, problem } => {
                let (problem, label) = encode_domain_problem(problem);
                Problem::Domain(invalid::Domain {
                    input,
                    problem,
                    label,
                })
            }
            ValidationError::SubnetInOverlay(subnet) => {
                Problem::SubnetInOverlay(invalid::SubnetInOverlay {
                    subnet: subnet.to_string(),
                })
            }
            ValidationError::DuplicateSubnet(subnet) => {
                Problem::DuplicateSubnet(invalid::DuplicateSubnet {
                    subnet: subnet.to_string(),
                })
            }
            ValidationError::SubnetsOnApp => Problem::SubnetsOnApp(invalid::SubnetsOnApp {}),
            ValidationError::CdnPort(port) => Problem::CdnPort(invalid::CdnPort {
                port: u32::from(port),
            }),
            ValidationError::ServiceName(problem) => Problem::ServiceName(invalid::ServiceName {
                problem: problem.encode(),
            }),
            ValidationError::AppId(problem) => Problem::AppId(invalid::AppId {
                problem: problem.encode(),
            }),
            ValidationError::AdapterId(problem) => Problem::AdapterId(invalid::AdapterId {
                problem: problem.encode(),
            }),
            ValidationError::AdapterLine { input } => {
                Problem::AdapterLine(invalid::AdapterLine { input })
            }
            ValidationError::Ports { input } => Problem::Ports(invalid::Ports { input }),
            ValidationError::AccessLevel { input } => {
                Problem::AccessLevel(invalid::AccessLevel { input })
            }
            ValidationError::RuleListHeader { input } => {
                Problem::RuleListHeader(invalid::RuleListHeader { input })
            }
            ValidationError::RuleOutsideList => {
                Problem::RuleOutsideList(invalid::RuleOutsideList {})
            }
        };
        Self {
            problem: Some(problem),
        }
    }
}

impl TryFrom<v1::ValidationError> for ValidationError {
    type Error = MappingError;

    fn try_from(error: v1::ValidationError) -> Result<Self, Self::Error> {
        use validation_error::Problem;

        Ok(match required(error.problem, "ValidationError.problem")? {
            Problem::Encoding(error) => Self::Encoding(EncodedKind::decode(
                error.kind,
                "ValidationError.Encoding.kind",
            )?),
            Problem::PeerName(error) => Self::PeerName {
                name: error.name,
                problem: LabelProblem::decode(error.problem, "ValidationError.PeerName.problem")?,
            },
            Problem::HostNumber(error) => {
                Self::HostNumber(number(error.value, "ValidationError.HostNumber.value")?)
            }
            Problem::NotInOverlay(error) => Self::NotInOverlay(parse_address(
                &error.address,
                "ValidationError.NotInOverlay.address",
            )?),
            Problem::Address(error) => Self::Address { input: error.input },
            Problem::HostBitsSet(error) => Self::HostBitsSet {
                input: error.input,
                network: parse(&error.network, "ValidationError.HostBitsSet.network")?,
            },
            Problem::ZeroPrefix(_) => Self::ZeroPrefix,
            Problem::Domain(error) => Self::Domain {
                input: error.input,
                problem: decode_domain_problem(error.problem, error.label)?,
            },
            Problem::SubnetInOverlay(error) => Self::SubnetInOverlay(parse(
                &error.subnet,
                "ValidationError.SubnetInOverlay.subnet",
            )?),
            Problem::DuplicateSubnet(error) => Self::DuplicateSubnet(parse(
                &error.subnet,
                "ValidationError.DuplicateSubnet.subnet",
            )?),
            Problem::SubnetsOnApp(_) => Self::SubnetsOnApp,
            Problem::CdnPort(error) => {
                Self::CdnPort(number(error.port, "ValidationError.CdnPort.port")?)
            }
            Problem::ServiceName(error) => Self::ServiceName(TextProblem::decode(
                error.problem,
                "ValidationError.ServiceName.problem",
            )?),
            Problem::AppId(error) => Self::AppId(TextProblem::decode(
                error.problem,
                "ValidationError.AppId.problem",
            )?),
            Problem::AdapterId(error) => Self::AdapterId(TextProblem::decode(
                error.problem,
                "ValidationError.AdapterId.problem",
            )?),
            Problem::AdapterLine(error) => Self::AdapterLine { input: error.input },
            Problem::Ports(error) => Self::Ports { input: error.input },
            Problem::AccessLevel(error) => Self::AccessLevel { input: error.input },
            Problem::RuleListHeader(error) => Self::RuleListHeader { input: error.input },
            Problem::RuleOutsideList(_) => Self::RuleOutsideList,
        })
    }
}

/// Splits a domain problem into the enum and, for a bad label, the label's problem.
fn encode_domain_problem(problem: DomainProblem) -> (i32, Option<i32>) {
    use v1::DomainProblem as Proto;

    let (problem, label) = match problem {
        DomainProblem::Empty => (Proto::Empty, None),
        DomainProblem::NotAscii => (Proto::NotAscii, None),
        DomainProblem::TooLong => (Proto::TooLong, None),
        DomainProblem::Label(label) => (Proto::Label, Some(label.encode())),
        DomainProblem::NumericLastLabel => (Proto::NumericLastLabel, None),
    };
    (i32::from(problem), label)
}

/// Joins the enum and the label's problem back into a domain problem.
fn decode_domain_problem(problem: i32, label: Option<i32>) -> Result<DomainProblem, MappingError> {
    use v1::DomainProblem as Proto;

    const PROBLEM: &str = "ValidationError.Domain.problem";
    const LABEL: &str = "ValidationError.Domain.label";
    let known = Proto::try_from(problem).map_err(|_| MappingError::UnknownValue {
        field: PROBLEM,
        value: problem,
    })?;
    Ok(match known {
        Proto::Unspecified => return Err(MappingError::Unspecified { field: PROBLEM }),
        Proto::Empty => DomainProblem::Empty,
        Proto::NotAscii => DomainProblem::NotAscii,
        Proto::TooLong => DomainProblem::TooLong,
        Proto::Label => DomainProblem::Label(LabelProblem::decode(required(label, LABEL)?, LABEL)?),
        Proto::NumericLastLabel => DomainProblem::NumericLastLabel,
    })
}

impl From<RuleError> for v1::RuleError {
    fn from(error: RuleError) -> Self {
        use rule_error::{AlreadyInList, Kind};

        let kind = match error {
            RuleError::AlreadyInList { rule, list } => Kind::AlreadyInList(AlreadyInList {
                rule: Some(rule.into()),
                list: list.encode(),
            }),
        };
        Self { kind: Some(kind) }
    }
}

impl TryFrom<v1::RuleError> for RuleError {
    type Error = MappingError;

    fn try_from(error: v1::RuleError) -> Result<Self, Self::Error> {
        use rule_error::Kind;

        Ok(match required(error.kind, "RuleError.kind")? {
            Kind::AlreadyInList(error) => Self::AlreadyInList {
                rule: convert(error.rule, "RuleError.AlreadyInList.rule")?,
                list: shared::RuleListKind::decode(error.list, "RuleError.AlreadyInList.list")?,
            },
        })
    }
}

impl From<AgentError> for v1::AgentError {
    fn from(error: AgentError) -> Self {
        use agent_error::{
            AgentFailure, BundleForPhone, BundleNotRecognized, Busy, ExitUnavailable, Kind,
            LanUnavailable, NoProfile, NotConnected, PortInUse, ProfileConflict, ProfileNotFound,
            RuleNotFound, ServerUnreachable, ServiceNotFound,
        };

        let kind = match error {
            AgentError::NoProfile => Kind::NoProfile(NoProfile {}),
            AgentError::NotConnected => Kind::NotConnected(NotConnected {}),
            AgentError::LanUnavailable { profile } => Kind::LanUnavailable(LanUnavailable {
                profile: profile.encode(),
            }),
            AgentError::ServerUnreachable => Kind::ServerUnreachable(ServerUnreachable {}),
            AgentError::Busy => Kind::Busy(Busy {}),
            AgentError::ExitUnavailable { exit } => Kind::ExitUnavailable(ExitUnavailable {
                exit: exit.encode(),
            }),
            AgentError::RuleNotFound { rule } => Kind::RuleNotFound(RuleNotFound {
                rule: Some(rule.into()),
            }),
            AgentError::BundleNotRecognized => Kind::BundleNotRecognized(BundleNotRecognized {}),
            AgentError::BundleForPhone { name } => Kind::BundleForPhone(BundleForPhone {
                name: name.to_string(),
            }),
            AgentError::AgentFailure => Kind::AgentFailure(AgentFailure::default()),
            AgentError::ApplyFailed { detail } => Kind::AgentFailure(AgentFailure { detail }),
            AgentError::PortInUse { port, by } => Kind::PortInUse(PortInUse {
                port: port.into(),
                by: by.unwrap_or_default(),
            }),
            AgentError::ServiceNotFound {
                peer,
                protocol,
                port,
            } => Kind::ServiceNotFound(ServiceNotFound {
                peer: peer.to_string(),
                transport: protocol.encode(),
                port: u32::from(port.get()),
            }),
            AgentError::ProfileNotFound { profile } => {
                Kind::ProfileNotFound(ProfileNotFound { profile })
            }
            AgentError::ProfileConflict { detail } => {
                Kind::ProfileConflict(ProfileConflict { detail })
            }
        };
        Self { kind: Some(kind) }
    }
}

impl TryFrom<v1::AgentError> for AgentError {
    type Error = MappingError;

    fn try_from(error: v1::AgentError) -> Result<Self, Self::Error> {
        use agent_error::Kind;

        Ok(match required(error.kind, "AgentError.kind")? {
            Kind::NoProfile(_) => Self::NoProfile,
            Kind::NotConnected(_) => Self::NotConnected,
            Kind::LanUnavailable(error) => Self::LanUnavailable {
                profile: shared::Profile::decode(
                    error.profile,
                    "AgentError.LanUnavailable.profile",
                )?,
            },
            Kind::ServerUnreachable(_) => Self::ServerUnreachable,
            Kind::Busy(_) => Self::Busy,
            Kind::ExitUnavailable(error) => Self::ExitUnavailable {
                exit: shared::Exit::decode(error.exit, "AgentError.ExitUnavailable.exit")?,
            },
            Kind::RuleNotFound(error) => Self::RuleNotFound {
                rule: convert(error.rule, "AgentError.RuleNotFound.rule")?,
            },
            Kind::BundleNotRecognized(_) => Self::BundleNotRecognized,
            Kind::BundleForPhone(error) => Self::BundleForPhone {
                name: parse(&error.name, "AgentError.BundleForPhone.name")?,
            },
            Kind::AgentFailure(error) if error.detail.is_empty() => Self::AgentFailure,
            Kind::AgentFailure(error) => Self::ApplyFailed {
                detail: error.detail,
            },
            Kind::PortInUse(error) => Self::PortInUse {
                port: number(error.port, "AgentError.PortInUse.port")?,
                by: Some(error.by).filter(|by| !by.is_empty()),
            },
            Kind::ServiceNotFound(error) => Self::ServiceNotFound {
                peer: parse(&error.peer, "AgentError.ServiceNotFound.peer")?,
                protocol: shared::Protocol::decode(
                    error.transport,
                    "AgentError.ServiceNotFound.transport",
                )?,
                port: service_port(error.port, "AgentError.ServiceNotFound.port")?,
            },
            Kind::ProfileNotFound(error) => Self::ProfileNotFound {
                profile: error.profile,
            },
            Kind::ProfileConflict(error) => Self::ProfileConflict {
                detail: error.detail,
            },
        })
    }
}

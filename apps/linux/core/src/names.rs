//! Display names for the contract's values, and the wording of its errors.

use contract::{AgentError, Error};
use shared::{Exit, Overlay, Profile, RuleError, RuleListKind, ValidationError, api::ApiError};

use crate::{CallFailure, strings};

/// The profiles in the order every picker shows them.
pub const PROFILES: [Profile; 3] = [Profile::Lan, Profile::Internet, Profile::Full];

/// The exit routes in the order the tray menu shows them.
pub const EXITS: [Exit; 2] = [Exit::Reality, Exit::Cdn];

/// The name a profile is shown with.
pub fn profile(profile: Profile) -> &'static str {
    match profile {
        Profile::Lan => strings::PROFILE_LAN,
        Profile::Internet => strings::PROFILE_INTERNET,
        Profile::Full => strings::PROFILE_FULL,
    }
}

/// The name an exit route is shown with.
pub fn exit(exit: Exit) -> &'static str {
    match exit {
        Exit::Reality => strings::EXIT_REALITY,
        Exit::Cdn => strings::EXIT_CDN,
    }
}

/// The name a rule list is shown with: "Always via VPN".
pub fn rule_list(list: RuleListKind) -> &'static str {
    match list {
        RuleListKind::Always => strings::LIST_ALWAYS,
        RuleListKind::Never => strings::LIST_NEVER,
    }
}

/// What is wrong with a rule's value, short, as the import preview lists it: "not a valid
/// address".
pub fn problem(error: &ValidationError) -> String {
    match error {
        ValidationError::Address { .. } => strings::SKIP_ADDRESS.to_owned(),
        ValidationError::HostBitsSet { network, .. } => {
            strings::skip_host_bits(&network.to_string())
        }
        ValidationError::ZeroPrefix => strings::SKIP_ZERO_PREFIX.to_owned(),
        ValidationError::Domain { .. } => strings::SKIP_DOMAIN.to_owned(),
        ValidationError::RuleListHeader { .. } => strings::SKIP_HEADER.to_owned(),
        ValidationError::RuleOutsideList => strings::SKIP_OUTSIDE_LIST.to_owned(),
        ValidationError::Ports { .. } => strings::SKIP_PORTS.to_owned(),
        _ => strings::SKIP_INVALID.to_owned(),
    }
}

/// Words a failed call, as the design's errors read.
pub fn describe(failure: &CallFailure) -> String {
    match failure {
        CallFailure::Refused(error) => describe_refusal(error),
        CallFailure::Unavailable => strings::error_unavailable(),
        CallFailure::Fault => strings::error_agent_failure(),
    }
}

/// Words a typed refusal on a page that knows the hub's `overlay`, so a taken address is named
/// in full; the pages that change addresses use it.
pub fn describe_refusal_in(error: &Error, overlay: Overlay) -> String {
    match error {
        Error::Server(ApiError::AddressTaken { host, by }) => {
            strings::error_address_taken(&host.address(overlay).to_string(), by.as_str())
        }
        _ => describe_refusal(error),
    }
}

/// Words a typed refusal. A taken address is named by its host number: only the pages that
/// change addresses meet one, and they use [`describe_refusal_in`].
pub fn describe_refusal(error: &Error) -> String {
    match error {
        Error::Agent(error) => describe_agent(error),
        Error::Server(error) => describe_server(error),
        Error::Invalid(error) => strings::error_rule_invalid(&problem(error)),
        Error::Rule(RuleError::AlreadyInList { rule, list }) => {
            strings::rule_already_in_other(&rule.to_string(), rule_list(*list))
        }
    }
}

fn describe_server(error: &ApiError) -> String {
    match error {
        ApiError::AddressTaken { host, by } => {
            strings::error_address_taken(&host.to_string(), by.as_str())
        }
        ApiError::PoolFull => strings::ERROR_POOL_FULL.to_owned(),
        ApiError::AdminOnly => strings::ERROR_ADMIN_ONLY.to_owned(),
        ApiError::NotAPeer => strings::ERROR_NOT_A_PEER.to_owned(),
        ApiError::Invalid { message } => strings::error_server_invalid(message),
        ApiError::NameTaken { name } => strings::error_name_taken(name.as_str()),
        ApiError::PeerNotFound { name } => strings::error_peer_not_found(name.as_str()),
        ApiError::KeyNotAdmin => strings::ERROR_KEY_NOT_ADMIN.to_owned(),
        ApiError::SignatureInvalid => strings::ERROR_SIGNATURE_INVALID.to_owned(),
        ApiError::ChallengeUnknown | ApiError::ChallengeUsed | ApiError::ChallengeExpired => {
            strings::ERROR_CHALLENGE_SPENT.to_owned()
        }
        ApiError::Internal => strings::error_refused(),
    }
}

fn describe_agent(error: &AgentError) -> String {
    match error {
        AgentError::Busy => strings::error_busy(),
        AgentError::AgentFailure => strings::error_agent_failure(),
        AgentError::ApplyFailed { detail } => detail.clone(),
        AgentError::NoProfile => strings::ERROR_NO_PROFILE.to_owned(),
        AgentError::NotConnected => strings::ERROR_NOT_CONNECTED.to_owned(),
        AgentError::LanUnavailable { profile: lan } => {
            strings::error_lan_unavailable(profile(*lan))
        }
        AgentError::ServerUnreachable => strings::ERROR_SERVER_UNREACHABLE.to_owned(),
        AgentError::ExitUnavailable { exit: refused } => {
            strings::error_exit_unavailable(exit(*refused))
        }
        AgentError::BundleNotRecognized => strings::error_not_a_bundle(),
        AgentError::BundleForPhone { name } => strings::error_bundle_for_phone(name.as_str()),
        AgentError::PortInUse { port, by: Some(by) } => strings::error_port_in_use(*port, by),
        AgentError::PortInUse { port, by: None } => strings::error_port_in_use_unknown(*port),
        AgentError::RuleNotFound { .. } => strings::ERROR_RULE_NOT_FOUND.to_owned(),
        AgentError::ServiceNotFound { .. } => strings::ERROR_SERVICE_NOT_FOUND.to_owned(),
        AgentError::ProfileNotFound { .. } => strings::ERROR_HUB_GONE.to_owned(),
        // The Hubs page names both hubs of a conflict itself, from the status.
        AgentError::ProfileConflict { .. } => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_describe_port_in_use_names_the_program_when_known() {
        let known = Error::Agent(AgentError::PortInUse {
            port: 51821,
            by: Some("wgframe".to_owned()),
        });
        let unknown = Error::Agent(AgentError::PortInUse {
            port: 51821,
            by: None,
        });

        assert!(describe_refusal(&known).starts_with("wgframe is using UDP port 51821"));
        assert!(describe_refusal(&unknown).starts_with("Another program is using UDP port 51821"));
    }

    #[test]
    fn test_describe_unavailable_and_fault_differ() {
        assert_eq!(
            describe(&CallFailure::Unavailable),
            "Can't reach the GrouPN service."
        );
        assert_eq!(
            describe(&CallFailure::Fault),
            "The GrouPN service ran into a problem. Try again."
        );
    }

    #[test]
    fn test_describe_server_refusals_name_the_peer_and_the_message() {
        let taken = Error::Server(ApiError::AddressTaken {
            host: shared::HostNumber::new(22).unwrap(),
            by: "desk-01".parse().unwrap(),
        });
        let invalid = Error::Server(ApiError::Invalid {
            message: "port 445 is listed twice".to_owned(),
        });

        assert_eq!(
            describe_refusal_in(&taken, shared::Overlay::DEFAULT),
            "10.66.0.22 is used by desk-01. Pick a free address."
        );
        assert_eq!(
            describe_refusal_in(&taken, "10.67.0.0/24".parse().unwrap()),
            "10.67.0.22 is used by desk-01. Pick a free address."
        );
        assert_eq!(
            describe_refusal(&invalid),
            "The server refused this: port 445 is listed twice"
        );
        assert_eq!(
            describe_refusal(&Error::Server(ApiError::PoolFull)),
            "No free address is left. Ask an admin to free one."
        );
    }

    #[test]
    fn test_describe_rule_refusals_by_kind() {
        let not_found = Error::Agent(AgentError::RuleNotFound {
            rule: shared::RoutingRule::parse("example.com", shared::DomainMatch::Exact).unwrap(),
        });
        let invalid = Error::Invalid(ValidationError::RuleOutsideList);

        assert_eq!(
            describe_refusal(&not_found),
            "That rule is no longer in either list."
        );
        assert_eq!(
            describe_refusal(&invalid),
            "This rule isn't valid: not under [always] or [never]."
        );
    }

    #[test]
    fn test_describe_lan_unavailable_names_the_profile() {
        let error = Error::Agent(AgentError::LanUnavailable {
            profile: Profile::Internet,
        });

        assert_eq!(
            describe_refusal(&error),
            "LAN features are off in the Internet profile."
        );
    }
}

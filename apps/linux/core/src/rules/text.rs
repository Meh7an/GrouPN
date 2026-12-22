//! Rules as the Rules view words them, and the form's check of a value. The check is the agent's
//! own parse (`shared`'s `RoutingRule::parse`), so the form refuses exactly what the agent
//! refuses; this module only puts the refusal in the form's words.

use shared::{DomainMatch, DomainProblem, RoutingRule, RuleListKind, ValidationError};

use crate::strings;

/// The longest domain name the agent takes, without its final dot.
pub const MAX_DOMAIN_CHARS: usize = 253;

/// Reads the form's value as the agent will: trimmed, then parsed. `domain_match` applies to
/// domains only; a /32 range is the address itself.
///
/// # Errors
/// Why the value is not a rule, in the form's words.
pub fn parse(text: &str, domain_match: DomainMatch) -> Result<RoutingRule, String> {
    let input = text.trim();
    if input.is_empty() {
        return Err(strings::RULE_VALUE_EMPTY.to_owned());
    }
    RoutingRule::parse(input, domain_match).map_err(|error| refusal(input, &error))
}

/// Whether the value is an address or a range rather than a domain: the form then hides its
/// Match choice.
pub fn looks_like_address(text: &str) -> bool {
    let input = text.trim();
    !input.is_empty()
        && input
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.' || byte == b'/')
}

/// How the rule matches, as a row's line says it: "And subdomains".
pub fn kind(rule: &RoutingRule) -> &'static str {
    match rule {
        RoutingRule::Domain(_) => strings::RULE_KIND_DOMAIN,
        RoutingRule::DomainSuffix(_) => strings::RULE_KIND_SUFFIX,
        RoutingRule::Ip(_) => strings::RULE_KIND_ADDRESS,
        RoutingRule::Cidr(_) => strings::RULE_KIND_RANGE,
        RoutingRule::App(_) => strings::RULE_KIND_APP,
        RoutingRule::Port(_) => strings::RULE_KIND_PORTS,
    }
}

/// The form's Match choice for a rule: exact for a domain-only rule.
pub fn domain_match(rule: &RoutingRule) -> DomainMatch {
    match rule {
        RoutingRule::Domain(_) => DomainMatch::Exact,
        RoutingRule::DomainSuffix(_)
        | RoutingRule::Ip(_)
        | RoutingRule::Cidr(_)
        | RoutingRule::App(_)
        | RoutingRule::Port(_) => DomainMatch::WithSubdomains,
    }
}

pub fn other(list: RuleListKind) -> RuleListKind {
    match list {
        RuleListKind::Always => RuleListKind::Never,
        RuleListKind::Never => RuleListKind::Always,
    }
}

/// Whether `rule` wins over `broader` where they overlap: it matches only inside what `broader`
/// matches, and is more specific.
pub fn overrides(rule: &RoutingRule, broader: &RoutingRule) -> bool {
    if rule.is_domain() != broader.is_domain() || rule.specificity() <= broader.specificity() {
        return false;
    }
    match (rule, broader) {
        (
            RoutingRule::Domain(name) | RoutingRule::DomainSuffix(name),
            RoutingRule::DomainSuffix(parent),
        ) => {
            let (name, parent) = (name.as_str(), parent.as_str());
            name == parent
                || name
                    .strip_suffix(parent)
                    .is_some_and(|start| start.ends_with('.'))
        }
        (RoutingRule::Ip(address), RoutingRule::Cidr(outer)) => outer.contains(*address),
        (RoutingRule::Cidr(inner), RoutingRule::Cidr(outer)) => outer.contains(inner.network()),
        _ => false,
    }
}

/// Why the agent's parse refused `input`, in the form's words.
fn refusal(input: &str, error: &ValidationError) -> String {
    match error {
        ValidationError::ZeroPrefix => strings::RULE_ZERO_PREFIX.to_owned(),
        // A /0 range with host bits set would be told to use 0.0.0.0/0, which is refused too.
        ValidationError::HostBitsSet { network, .. } if network.prefix_len() == 0 => {
            strings::RULE_ZERO_PREFIX.to_owned()
        }
        ValidationError::HostBitsSet { network, .. } => {
            strings::rule_host_bits(input, &network.to_string())
        }
        ValidationError::Address { .. } if input.contains('/') => {
            strings::rule_range_invalid(input)
        }
        ValidationError::Domain { problem, .. } => match problem {
            DomainProblem::NotAscii => strings::rule_domain_not_ascii(input),
            DomainProblem::TooLong => strings::rule_domain_too_long(input, MAX_DOMAIN_CHARS),
            DomainProblem::NumericLastLabel => strings::rule_domain_numeric(input),
            DomainProblem::Empty | DomainProblem::Label(_) => strings::rule_domain_invalid(input),
        },
        _ => strings::rule_address_invalid(input),
    }
}

//! Routing rules, the two lists, and rules-file imports.

use shared::{
    AppRule, DomainMatch, RoutingRule, RuleCounts, RuleListKind, RuleLists, ValidationError,
};

use super::{EnumField, convert_all, encode_all, parse, parse_address, required};
use crate::{
    MappingError, RuleImport, SkipReason, SkippedLine,
    v1::{self, routing_rule, skipped_line},
};

enum_mapping!(RuleListKind <=> RuleList {
    Always <=> Always,
    Never <=> Never,
});

enum_mapping!(DomainMatch <=> DomainMatch {
    WithSubdomains <=> WithSubdomains,
    Exact <=> Exact,
});

impl From<RoutingRule> for v1::RoutingRule {
    fn from(rule: RoutingRule) -> Self {
        use routing_rule::Rule;

        let rule = match rule {
            RoutingRule::Domain(name) => Rule::Domain(name.to_string()),
            RoutingRule::DomainSuffix(name) => Rule::DomainSuffix(name.to_string()),
            RoutingRule::Ip(address) => Rule::Ip(address.to_string()),
            RoutingRule::Cidr(network) => Rule::Cidr(network.to_string()),
            RoutingRule::App(rule) => Rule::App(v1::AppRule {
                id: rule.id().to_string(),
                profile: rule.profile().map(str::to_owned),
            }),
        };
        Self { rule: Some(rule) }
    }
}

/// Reads a rule as `shared` stores it: a `/32` range becomes its address, and `/0` is refused.
impl TryFrom<v1::RoutingRule> for RoutingRule {
    type Error = MappingError;

    fn try_from(rule: v1::RoutingRule) -> Result<Self, Self::Error> {
        use routing_rule::Rule;

        Ok(match required(rule.rule, "RoutingRule.rule")? {
            Rule::Domain(name) => Self::Domain(parse(&name, "RoutingRule.domain")?),
            Rule::DomainSuffix(name) => {
                Self::DomainSuffix(parse(&name, "RoutingRule.domain_suffix")?)
            }
            Rule::Ip(address) => Self::Ip(parse_address(&address, "RoutingRule.ip")?),
            Rule::Cidr(range) => read_range(&range)?,
            Rule::App(rule) => Self::App(AppRule::new(
                parse(&rule.id, "RoutingRule.app.id")?,
                rule.profile,
            )),
        })
    }
}

/// Reads a range through the add form's parser, which keeps `/32` and `/0` out.
fn read_range(range: &str) -> Result<RoutingRule, MappingError> {
    const FIELD: &str = "RoutingRule.cidr";
    if !range.contains('/') {
        return Err(MappingError::Invalid {
            field: FIELD,
            source: ValidationError::Address {
                input: range.to_owned(),
            },
        });
    }
    RoutingRule::parse(range, DomainMatch::Exact).map_err(|source| MappingError::Invalid {
        field: FIELD,
        source,
    })
}

impl From<RuleCounts> for v1::RuleCounts {
    fn from(counts: RuleCounts) -> Self {
        Self {
            always: counts.always,
            never: counts.never,
        }
    }
}

impl From<v1::RuleCounts> for RuleCounts {
    fn from(counts: v1::RuleCounts) -> Self {
        Self {
            always: counts.always,
            never: counts.never,
        }
    }
}

impl From<RuleLists> for v1::RuleLists {
    fn from(lists: RuleLists) -> Self {
        let encode = |kind| encode_all(lists.list(kind).to_vec());
        Self {
            always: encode(RuleListKind::Always),
            never: encode(RuleListKind::Never),
        }
    }
}

/// Reads both lists, refusing a rule that appears twice.
impl TryFrom<v1::RuleLists> for RuleLists {
    type Error = MappingError;

    fn try_from(lists: v1::RuleLists) -> Result<Self, Self::Error> {
        let mut rules = Self::new();
        let entries = [
            (RuleListKind::Always, lists.always),
            (RuleListKind::Never, lists.never),
        ];
        for (kind, list) in entries {
            for rule in convert_all::<_, RoutingRule>(list)? {
                rules.add(kind, rule).map_err(MappingError::Rule)?;
            }
        }
        Ok(rules)
    }
}

impl From<SkippedLine> for v1::SkippedLine {
    fn from(skipped: SkippedLine) -> Self {
        use skipped_line::Reason;

        let reason = match skipped.reason {
            SkipReason::AlreadyIn(list) => Reason::AlreadyIn(list.encode()),
            SkipReason::Invalid(error) => Reason::Invalid(error.into()),
        };
        Self {
            line: skipped.line,
            text: skipped.text,
            reason: Some(reason),
        }
    }
}

impl TryFrom<v1::SkippedLine> for SkippedLine {
    type Error = MappingError;

    fn try_from(skipped: v1::SkippedLine) -> Result<Self, Self::Error> {
        use skipped_line::Reason;

        let reason = match required(skipped.reason, "SkippedLine.reason")? {
            Reason::AlreadyIn(list) => {
                SkipReason::AlreadyIn(RuleListKind::decode(list, "SkippedLine.already_in")?)
            }
            Reason::Invalid(error) => SkipReason::Invalid(ValidationError::try_from(error)?),
        };
        Ok(Self {
            line: skipped.line,
            text: skipped.text,
            reason,
        })
    }
}

impl From<RuleImport> for v1::RuleImport {
    fn from(import: RuleImport) -> Self {
        rule_import_to_proto(import, 0)
    }
}

/// Turns what an import did into its message: the lists' `import`, and how many adapters' rules
/// the file's `[adapters]` section set, which has no `shared` counterpart in [`RuleImport`].
pub fn rule_import_to_proto(import: RuleImport, adapters_applied: u32) -> v1::RuleImport {
    v1::RuleImport {
        added: Some(import.added.into()),
        skipped: encode_all(import.skipped),
        adapters_applied,
    }
}

impl TryFrom<v1::RuleImport> for RuleImport {
    type Error = MappingError;

    fn try_from(import: v1::RuleImport) -> Result<Self, Self::Error> {
        Ok(Self {
            added: required(import.added, "RuleImport.added")?.into(),
            skipped: convert_all(import.skipped)?,
        })
    }
}

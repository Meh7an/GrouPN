//! Network adapter rules, the per-app exceptions to them, and the adapters of the status.

use std::num::NonZeroU16;

use shared::{
    AdapterException, AdapterExceptionStatus, AdapterExceptions, AdapterKind, AdapterRule,
    AdapterRuleEntry, AdapterRules, AdapterSkip, AdapterStatus, PreferredAdapter, ProfileId,
};

use super::{EnumField, convert, convert_all, encode_all, number, parse, parse_all, required};
use crate::{MappingError, v1};

enum_mapping!(AdapterKind <=> AdapterKind {
    Wired <=> Wired,
    Wireless <=> Wireless,
    Tunnel <=> Tunnel,
    Virtual <=> Virtual,
    Loopback <=> Loopback,
});

enum_mapping!(AdapterSkip <=> AdapterSkip {
    LinkDown <=> LinkDown,
    NoAddress <=> NoAddress,
    NoDefaultRoute <=> NoDefaultRoute,
    Loopback <=> Loopback,
    GroupnTunnel <=> GroupnTunnel,
    Tailscale <=> Tailscale,
    Vpn <=> Vpn,
    Virtual <=> Virtual,
    Never <=> Never,
    Failing <=> Failing,
});

impl From<AdapterRule> for v1::AdapterRule {
    fn from(rule: AdapterRule) -> Self {
        let (kind, priority) = match rule {
            AdapterRule::Automatic => (v1::AdapterRuleKind::Automatic, 0),
            AdapterRule::Prefer { priority } => {
                (v1::AdapterRuleKind::Prefer, u32::from(priority.get()))
            }
            AdapterRule::Never => (v1::AdapterRuleKind::Never, 0),
        };
        Self {
            kind: kind.into(),
            priority,
        }
    }
}

/// Reads a rule; the priority matters for `prefer` only, where it must be 1 to 65535.
impl TryFrom<v1::AdapterRule> for AdapterRule {
    type Error = MappingError;

    fn try_from(rule: v1::AdapterRule) -> Result<Self, Self::Error> {
        const KIND: &str = "AdapterRule.kind";
        let kind =
            v1::AdapterRuleKind::try_from(rule.kind).map_err(|_| MappingError::UnknownValue {
                field: KIND,
                value: rule.kind,
            })?;
        Ok(match kind {
            v1::AdapterRuleKind::Unspecified => {
                return Err(MappingError::Unspecified { field: KIND });
            }
            v1::AdapterRuleKind::Automatic => Self::Automatic,
            v1::AdapterRuleKind::Prefer => Self::Prefer {
                priority: priority(rule.priority)?,
            },
            v1::AdapterRuleKind::Never => Self::Never,
        })
    }
}

fn priority(value: u32) -> Result<NonZeroU16, MappingError> {
    const FIELD: &str = "AdapterRule.priority";
    NonZeroU16::new(number(value, FIELD)?).ok_or(MappingError::OutOfRange {
        field: FIELD,
        value: 0,
    })
}

impl From<AdapterRuleEntry> for v1::AdapterRuleEntry {
    fn from(entry: AdapterRuleEntry) -> Self {
        Self {
            id: entry.id().to_string(),
            rule: Some(entry.rule().into()),
            profile: entry.profile().map(str::to_owned),
        }
    }
}

impl TryFrom<v1::AdapterRuleEntry> for AdapterRuleEntry {
    type Error = MappingError;

    fn try_from(entry: v1::AdapterRuleEntry) -> Result<Self, Self::Error> {
        Ok(Self::new(
            parse(&entry.id, "AdapterRuleEntry.id")?,
            convert(entry.rule, "AdapterRuleEntry.rule")?,
            entry.profile,
        ))
    }
}

impl From<AdapterRules> for v1::AdapterRules {
    fn from(rules: AdapterRules) -> Self {
        Self {
            entries: encode_all(rules.entries().to_vec()),
        }
    }
}

/// Reads the rules as the agent stores them: an adapter that appears twice keeps its last rule,
/// and an automatic rule is dropped.
impl TryFrom<v1::AdapterRules> for AdapterRules {
    type Error = MappingError;

    fn try_from(rules: v1::AdapterRules) -> Result<Self, Self::Error> {
        Ok(Self::from(convert_all::<_, AdapterRuleEntry>(
            rules.entries,
        )?))
    }
}

impl From<AdapterStatus> for v1::AdapterStatus {
    fn from(status: AdapterStatus) -> Self {
        Self {
            id: status.id.to_string(),
            name: status.name,
            kind: status.kind.map(EnumField::encode),
            present: status.present,
            usable: status.usable,
            rule: Some(status.rule.into()),
            skipped: status.skipped.map(EnumField::encode),
            carries_tunnel: status.carries_tunnel,
            carries_direct: status.carries_direct,
        }
    }
}

impl TryFrom<v1::AdapterStatus> for AdapterStatus {
    type Error = MappingError;

    fn try_from(status: v1::AdapterStatus) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse(&status.id, "AdapterStatus.id")?,
            name: status.name,
            kind: status
                .kind
                .map(|kind| AdapterKind::decode(kind, "AdapterStatus.kind"))
                .transpose()?,
            present: status.present,
            usable: status.usable,
            rule: required(status.rule, "AdapterStatus.rule")?.try_into()?,
            skipped: status
                .skipped
                .map(|skip| AdapterSkip::decode(skip, "AdapterStatus.skipped"))
                .transpose()?,
            carries_tunnel: status.carries_tunnel,
            carries_direct: status.carries_direct,
        })
    }
}

impl From<AdapterException> for v1::AdapterException {
    fn from(exception: AdapterException) -> Self {
        Self {
            app: exception.app().to_string(),
            adapters: exception
                .adapters()
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

/// Reads an exception; an adapter listed twice keeps its first place.
impl TryFrom<v1::AdapterException> for AdapterException {
    type Error = MappingError;

    fn try_from(exception: v1::AdapterException) -> Result<Self, Self::Error> {
        const ADAPTERS: &str = "AdapterException.adapters";
        let app = parse(&exception.app, "AdapterException.app")?;
        Self::new(app, parse_all(&exception.adapters, ADAPTERS)?).ok_or(MappingError::OutOfRange {
            field: ADAPTERS,
            value: exception.adapters.len() as u64,
        })
    }
}

impl From<AdapterExceptions> for v1::AdapterExceptions {
    fn from(exceptions: AdapterExceptions) -> Self {
        Self {
            entries: encode_all(exceptions.entries().to_vec()),
        }
    }
}

/// Reads the exceptions as the agent stores them: an application that appears twice keeps its
/// last one.
impl TryFrom<v1::AdapterExceptions> for AdapterExceptions {
    type Error = MappingError;

    fn try_from(exceptions: v1::AdapterExceptions) -> Result<Self, Self::Error> {
        Ok(Self::from(convert_all::<_, AdapterException>(
            exceptions.entries,
        )?))
    }
}

impl From<PreferredAdapter> for v1::PreferredAdapter {
    fn from(adapter: PreferredAdapter) -> Self {
        Self {
            id: adapter.id.to_string(),
            name: adapter.name,
            present: adapter.present,
            skipped: adapter.skipped.map(EnumField::encode),
            failing_hubs: adapter
                .failing_hubs
                .iter()
                .map(ProfileId::to_text)
                .collect(),
        }
    }
}

impl TryFrom<v1::PreferredAdapter> for PreferredAdapter {
    type Error = MappingError;

    fn try_from(adapter: v1::PreferredAdapter) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse(&adapter.id, "PreferredAdapter.id")?,
            name: adapter.name,
            present: adapter.present,
            skipped: adapter
                .skipped
                .map(|skip| AdapterSkip::decode(skip, "PreferredAdapter.skipped"))
                .transpose()?,
            failing_hubs: parse_all(&adapter.failing_hubs, "PreferredAdapter.failing_hubs")?,
        })
    }
}

impl From<AdapterExceptionStatus> for v1::AdapterExceptionStatus {
    fn from(status: AdapterExceptionStatus) -> Self {
        Self {
            app: status.app.to_string(),
            adapters: encode_all(status.adapters),
            in_use: status.in_use.map(|id| id.to_string()),
            not_enforceable: status.not_enforceable,
        }
    }
}

impl TryFrom<v1::AdapterExceptionStatus> for AdapterExceptionStatus {
    type Error = MappingError;

    fn try_from(status: v1::AdapterExceptionStatus) -> Result<Self, Self::Error> {
        Ok(Self {
            app: parse(&status.app, "AdapterExceptionStatus.app")?,
            adapters: convert_all(status.adapters)?,
            in_use: status
                .in_use
                .map(|id| parse(&id, "AdapterExceptionStatus.in_use"))
                .transpose()?,
            not_enforceable: status.not_enforceable,
        })
    }
}

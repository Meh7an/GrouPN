//! Plain-text views of what the agent answers. `status --json` prints every field instead.

use std::{fmt::Write, num::NonZeroU16};

use anyhow::{Context, Result};
use contract::{BundleSummary, v1};
pub use shared::status_text::status;
use shared::{
    AuditOutcome, DeviceKind, LocalService, Presence, Protocol, Reachability, RoutingRule,
    RuleImport, RuleListKind, RuleLists, SkipReason, Timestamp,
    api::{AuditLog, PeerList, ServiceList},
    status_text::ago,
};

/// A rule as the lists show it and as `rules update` and `rules remove` take it.
pub fn rule(rule: &RoutingRule) -> String {
    rule.to_string()
}

/// Both lists, one rule per line, exact domains marked.
pub fn rules(rules: &RuleLists) -> String {
    let mut text = String::new();
    for kind in [RuleListKind::Always, RuleListKind::Never] {
        let _ = writeln!(text, "{kind}:");
        let list = rules.list(kind);
        if list.is_empty() {
            text.push_str("  (none)\n");
        }
        for entry in list {
            let exact = if matches!(entry, RoutingRule::Domain(_)) {
                "  (exact)"
            } else {
                ""
            };
            let _ = writeln!(text, "  {}{exact}", rule(entry));
        }
    }
    text
}

/// What a rules-file import added, or would add, and each line it skipped with the reason.
pub fn rule_import(report: &RuleImport, dry_run: bool) -> String {
    let verb = if dry_run { "would add" } else { "added" };
    let mut text = format!(
        "{verb} {} always and {} never\n",
        report.added.always, report.added.never
    );
    for skipped in &report.skipped {
        let reason = match &skipped.reason {
            SkipReason::AlreadyIn(list) => format!("already in {list}"),
            SkipReason::Invalid(error) => error.to_string(),
        };
        let _ = writeln!(
            text,
            "skipped line {}: {}, {reason}",
            skipped.line, skipped.text
        );
    }
    text
}

/// The automatic updates: on or off, the versions, and how the last check and install ended.
pub fn updates(updates: &v1::Updates, now: Timestamp) -> String {
    let outcome = |outcome: &Option<v1::UpdateOutcome>| {
        outcome.as_ref().map_or_else(
            || "none yet".to_owned(),
            |outcome| {
                let at = outcome.at.as_ref().map_or_else(
                    || "at an unknown time".to_owned(),
                    |at| format!("{} ago", ago(Timestamp::from_unix_seconds(at.seconds), now)),
                );
                format!("{at}: {}", outcome.detail)
            },
        )
    };
    let mut text = String::new();
    let _ = writeln!(
        text,
        "automatic updates  {}",
        if updates.enabled { "on" } else { "off" }
    );
    let _ = writeln!(text, "installed          {}", updates.installed_version);
    let _ = writeln!(
        text,
        "newest release     {}",
        updates.latest_version.as_deref().unwrap_or("not known yet")
    );
    let _ = writeln!(text, "last check         {}", outcome(&updates.last_check));
    let _ = writeln!(
        text,
        "last install       {}",
        outcome(&updates.last_install)
    );
    text
}

/// The audit log, newest first: when, the action, who signed it, and how it ended.
pub fn audit(log: &AuditLog, now: Timestamp) -> Result<String> {
    let mut text = String::new();
    if log.entries.is_empty() {
        text.push_str("(no entries)\n");
    }
    for entry in &log.entries {
        let signer = entry
            .signer
            .as_ref()
            .map_or("no admin key", |signer| signer.comment.as_str());
        let outcome = match &entry.outcome {
            AuditOutcome::Done => "done".to_owned(),
            AuditOutcome::Refused { reason } => format!("refused: {reason}"),
        };
        let _ = writeln!(
            text,
            "{:>8} ago  {}  {signer}  {outcome}",
            ago(entry.at, now),
            serde_json::to_string(&entry.action)?
        );
    }
    Ok(text)
}

/// Every peer, one per line: name, node or phone, address, presence, and published subnets.
pub fn peers(list: &PeerList, now: Timestamp) -> String {
    let mut text = String::new();
    if list.peers.is_empty() {
        text.push_str("(no peers)\n");
    }
    for status in &list.peers {
        let peer = &status.peer;
        let kind = match peer.kind() {
            DeviceKind::Node => "node",
            DeviceKind::App => "phone",
        };
        let presence = match status.presence {
            Presence::Online { last_handshake } => {
                format!("online, handshake {} ago", ago(last_handshake, now))
            }
            Presence::Offline {
                last_seen: Some(seen),
            } => format!("offline, last seen {} ago", ago(seen, now)),
            Presence::Offline { last_seen: None } => "offline, never seen".to_owned(),
        };
        let _ = write!(
            text,
            "{:<16}{kind:<7}{:<14}{presence}",
            peer.name().as_str(),
            peer.address().to_string()
        );
        if !peer.subnets().is_empty() {
            let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
            let _ = write!(text, ", publishes {}", subnets.join(", "));
        }
        text.push('\n');
    }
    text
}

/// A service's protocol and port as the CLI takes and shows them, such as `tcp/445`.
pub fn service_key(protocol: Protocol, port: NonZeroU16) -> String {
    let protocol = match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    };
    format!("{protocol}/{port}")
}

/// Every announced service, one per line: the peer, the port, the name and the last probe.
pub fn services(list: &ServiceList, now: Timestamp) -> String {
    let mut text = String::new();
    if list.services.is_empty() {
        text.push_str("(no services)\n");
    }
    for entry in &list.services {
        let spec = &entry.service;
        let reachability = match entry.reachability {
            Reachability::NotChecked => "not checked".to_owned(),
            Reachability::Checking => "checking".to_owned(),
            Reachability::Reachable { checked_at } => {
                format!("reachable {} ago", ago(checked_at, now))
            }
            Reachability::Unreachable { checked_at } => {
                format!("unreachable {} ago", ago(checked_at, now))
            }
        };
        let _ = writeln!(
            text,
            "{:<16}{:<11}{:<24}{reachability}",
            entry.peer.as_str(),
            service_key(spec.protocol, spec.port),
            spec.name.as_str()
        );
    }
    text
}

/// This device's services, announced or hidden.
pub fn local_services(services: &[LocalService]) -> String {
    let mut text = String::new();
    if services.is_empty() {
        text.push_str("(no services)\n");
    }
    for local in services {
        let spec = &local.service;
        let shown = if local.announced {
            "announced"
        } else {
            "hidden"
        };
        let _ = writeln!(
            text,
            "{:<11}{:<24}{shown}",
            service_key(spec.protocol, spec.port),
            spec.name.as_str()
        );
    }
    text
}

/// What a bundle is for.
pub fn bundle(summary: v1::BundleSummary) -> Result<String> {
    let summary = BundleSummary::try_from(summary)
        .context("the agent described the bundle in a way this build cannot read")?;
    let peer = &summary.peer;
    let exits: Vec<String> = summary.exits.iter().map(ToString::to_string).collect();
    let mut text = format!(
        "device      {} ({}), host {}\nexits       {}\n",
        peer.name(),
        peer.kind(),
        peer.host(),
        exits.join(", ")
    );
    if !peer.subnets().is_empty() {
        let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
        let _ = writeln!(text, "subnets     {}", subnets.join(", "));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rule_import_lists_each_skipped_line_with_its_reason() {
        let mut lists = RuleLists::new();
        let report = lists.import(b"[always]\nexample.com\nexample.com\n[never]\n300.1.1.1\n");
        assert_eq!(
            rule_import(&report, true),
            "would add 1 always and 0 never\n\
             skipped line 3: example.com, already in always via VPN\n\
             skipped line 5: 300.1.1.1, \"300.1.1.1\" is not a valid address\n"
        );
        assert!(rule_import(&report, false).starts_with("added 1 always"));
    }
}

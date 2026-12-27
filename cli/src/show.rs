//! Plain-text views of what the agent answers. `status --json` prints every field instead.

use std::{fmt::Write, num::NonZeroU16};

use anyhow::{Context, Result};
use contract::{BundleSummary, ServiceView, v1};
pub use shared::status_text::status;
use shared::{
    AdapterEnforcement, AdapterException, AdapterId, AdapterRule, AdapterStatus, AgentStatus,
    AppEnforcement, AppPlatform, AppRule, AppRuleStatus, AuditOutcome, DeviceKind, LocalService,
    LoggedEntry, NewerOutcome, Overlay, Peer, Presence, ProfileId, ProfileNames, Protocol,
    Reachability, RoutingRule, RuleImport, RuleListKind, RuleLists, SkipReason, Timestamp,
    api::{AuditLog, PeerList},
    device_list::{DeviceList, HubListing},
    peer_names::{NameEntry, NameList, NameSupport, PEER_ZONE},
    status_text::{ago, exception_text},
};

/// A rule as the lists show it and as `rules update` and `rules remove` take it.
pub fn rule(rule: &RoutingRule) -> String {
    rule.to_string()
}

/// How an application rule is marked in the lists, by how far this device's agent enforces
/// them, and by whether it can enforce this rule at all; `None` when that is not known.
fn app_mark(app: &AppRule, status: Option<&AppRuleStatus>) -> &'static str {
    let Some(status) = status else {
        return "  (app)";
    };
    if status.not_enforceable.contains(app.id()) {
        return "  (app, NOT ENFORCEABLE on this device: other apps share its network process)";
    }
    match status.enforcement {
        AppEnforcement::Exact => "  (app)",
        AppEnforcement::BestEffort => "  (app, best-effort)",
        AppEnforcement::NotYet => "  (app, not enforced on this device yet)",
    }
}

/// Says which hub profile a rule goes through, after its mark; nothing for one that goes through
/// whichever is selected.
fn via_mark(via: Option<ProfileId>, names: &ProfileNames) -> String {
    match via {
        None => String::new(),
        Some(id) => match names.name(id) {
            Some(name) => format!("  via {name}"),
            None => format!("  via {id}, INACTIVE: this device has no such profile"),
        },
    }
}

/// Both lists, one rule per line, exact domains and applications marked. An application rule
/// says how far this device's agent enforces it, `status` being the agent's application rule
/// status, and a rule for a hub profile names it from `names`.
pub fn rules(rules: &RuleLists, status: Option<&AppRuleStatus>, names: &ProfileNames) -> String {
    let mut text = String::new();
    for kind in [RuleListKind::Always, RuleListKind::Never] {
        let _ = writeln!(text, "{kind}:");
        let list = rules.list(kind);
        if list.is_empty() {
            text.push_str("  (none)\n");
        }
        for entry in list {
            let mark = match entry {
                RoutingRule::Domain(_) => "  (exact)",
                RoutingRule::App(app) => app_mark(app, status),
                RoutingRule::DomainSuffix(_)
                | RoutingRule::Ip(_)
                | RoutingRule::Cidr(_)
                | RoutingRule::Port(_) => "",
            };
            let via = via_mark(rules.via(entry), names);
            let _ = writeln!(text, "  {}{mark}{via}", rule(entry));
        }
    }
    text
}

/// What the adapters list says first: whether this device's agent acts on adapter rules.
fn adapter_enforcement_line(enforcement: AdapterEnforcement) -> &'static str {
    match enforcement {
        AdapterEnforcement::Exact => "adapter rules: enforced on this device",
        AdapterEnforcement::BestEffort => "adapter rules: enforced on this device, best-effort",
        AdapterEnforcement::NotYet => {
            "adapter rules: only stored; this device does not enforce them yet"
        }
    }
}

/// The adapters, one per line: name, kind, rule, id, and what the agent does with it, under a
/// line that says whether the rules are enforced here. Columns line up; an adapter a rule names
/// that is not present has `-` for its name and kind.
pub fn adapters(adapters: &[AdapterStatus], enforcement: AdapterEnforcement) -> String {
    let mut text = format!("{}\n", adapter_enforcement_line(enforcement));
    text.push_str(&adapter_rows(adapters));
    text
}

fn adapter_rows(adapters: &[AdapterStatus]) -> String {
    if adapters.is_empty() {
        return "no adapters known on this device\n".to_owned();
    }
    let rows: Vec<[String; 5]> = adapters
        .iter()
        .map(|adapter| {
            [
                if adapter.present {
                    adapter.name.clone()
                } else {
                    "-".to_owned()
                },
                adapter
                    .kind
                    .map_or_else(|| "-".to_owned(), |kind| kind.to_string()),
                adapter.rule.to_string(),
                adapter.id.to_string(),
                adapter_state(adapter),
            ]
        })
        .collect();
    let widths: [usize; 4] = std::array::from_fn(|column| {
        rows.iter()
            .map(|row| row[column].chars().count())
            .max()
            .unwrap_or(0)
    });
    let mut text = String::new();
    for row in &rows {
        for (cell, width) in row.iter().zip(widths) {
            let _ = write!(text, "{cell:<width$}  ");
        }
        text.push_str(&row[4]);
        text.push('\n');
    }
    text
}

/// What the agent does with one adapter.
fn adapter_state(adapter: &AdapterStatus) -> String {
    if !adapter.present {
        return "not present now".to_owned();
    }
    let carried = match (adapter.carries_tunnel, adapter.carries_direct) {
        (true, true) => Some("in use: tunnel and direct traffic"),
        (true, false) => Some("in use: tunnel"),
        (false, true) => Some("in use: direct traffic"),
        (false, false) => None,
    };
    match (carried, adapter.skipped) {
        (Some(carried), Some(skip)) => format!("{carried}; {skip}"),
        (Some(carried), None) => carried.to_owned(),
        (None, Some(skip)) => format!("skipped: {skip}"),
        (None, None) if adapter.usable => "ready".to_owned(),
        (None, None) => "not usable".to_owned(),
    }
}

/// How an adapter is named in a line: its name while it is present, else its id.
pub fn adapter_label(adapters: &[AdapterStatus], id: &AdapterId) -> String {
    adapters
        .iter()
        .find(|adapter| adapter.present && adapter.id == *id)
        .map_or_else(|| id.to_string(), |adapter| adapter.name.clone())
}

/// What `adapters prefer`, `never` and `auto` print once the agent has stored the rule, saying
/// when the adapter is not present, so that the rule waits for it.
pub fn adapter_rule_stored(
    adapters: &[AdapterStatus],
    id: &AdapterId,
    rule: AdapterRule,
) -> String {
    let label = adapter_label(adapters, id);
    let present = adapters
        .iter()
        .any(|adapter| adapter.present && adapter.id == *id);
    let waits = if present {
        ""
    } else {
        " (not present now; the rule waits for it)"
    };
    match rule {
        AdapterRule::Automatic => format!("stored: {label} is automatic{waits}"),
        AdapterRule::Prefer { priority } => {
            format!("stored: {label} is tried at priority {priority}{waits}")
        }
        AdapterRule::Never => format!("stored: {label} is never used{waits}"),
    }
}

/// The applications that prefer adapters of their own, one per line: the application, the
/// adapters in the order they are tried, and what comes of it now.
pub fn exceptions(status: &AgentStatus) -> String {
    if status.adapter_exceptions.is_empty() {
        return "no application prefers an adapter\n".to_owned();
    }
    let mut text = match status.exception_enforcement() {
        AdapterEnforcement::Exact => String::new(),
        AdapterEnforcement::BestEffort => {
            "best-effort on this device: some connections use the device's adapter order\n"
                .to_owned()
        }
        AdapterEnforcement::NotYet => "stored, not enforced on this device yet\n".to_owned(),
    };
    for exception in &status.adapter_exceptions {
        let _ = writeln!(
            text,
            "{}  prefers {}  ({})",
            exception.app,
            preferred(status, exception.adapters.iter().map(|adapter| &adapter.id)),
            exception_text(status, exception)
        );
    }
    text
}

/// The names of the adapters `ids`, in order, as in "Wi-Fi, then eth0".
fn preferred<'a>(status: &AgentStatus, ids: impl Iterator<Item = &'a AdapterId>) -> String {
    let names: Vec<String> = ids.map(|id| adapter_label(&status.adapters, id)).collect();
    names.join(", then ")
}

/// What `adapters app set` prints once the agent has stored `exception`, with what the user has
/// to know on `platform`: how the application must be started, or what the agent takes for it.
pub fn exception_stored(
    status: &AgentStatus,
    exception: &AdapterException,
    platform: AppPlatform,
) -> String {
    let app = exception.app();
    let mut text = format!(
        "stored: {app} prefers {}\n",
        preferred(status, exception.adapters().iter())
    );
    let absent: Vec<&str> = exception
        .adapters()
        .iter()
        .filter(|id| {
            !status
                .adapters
                .iter()
                .any(|adapter| adapter.present && adapter.id == **id)
        })
        .map(AdapterId::as_str)
        .collect();
    if !absent.is_empty() {
        let _ = writeln!(text, "not present now: {}", absent.join(", "));
    }
    match platform {
        _ if app.not_enforceable(platform) => {
            text.push_str("it cannot be enforced here: other applications share its traffic\n");
        }
        AppPlatform::Linux => {
            let _ = writeln!(
                text,
                "start it with `groupn run -- {app}`; if it is running, quit it first"
            );
        }
        AppPlatform::Windows | AppPlatform::MacOs => text.push_str(
            "while an application prefers an adapter, GrouPN takes all of this device's traffic, \
             also while off\n",
        ),
    }
    text
}

/// What a rules-file import added, or would add, and each line it skipped with the reason.
/// `adapters_applied` is how many adapters' rules the file's `[adapters]` section set, and
/// `exceptions_applied` how many applications' preferences its `[app adapters]` section did.
pub fn rule_import(
    report: &RuleImport,
    adapters_applied: u32,
    exceptions_applied: u32,
    dry_run: bool,
) -> String {
    let verb = if dry_run { "would add" } else { "added" };
    let mut text = format!(
        "{verb} {} always and {} never\n",
        report.added.always, report.added.never
    );
    for (count, one, several) in [
        (adapters_applied, "adapter rule", "adapter rules"),
        (
            exceptions_applied,
            "app adapter exception",
            "app adapter exceptions",
        ),
    ] {
        if count > 0 {
            let noun = if count == 1 { one } else { several };
            let verb = if dry_run { "would set" } else { "set" };
            let _ = writeln!(text, "{verb} {count} {noun}");
        }
    }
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
/// `tool` is this program's version, named when the service that runs is older.
pub fn updates(updates: &v1::Updates, tool: &str, now: Timestamp) -> String {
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
    if shared::is_older_version(&updates.installed_version, tool) {
        let _ = writeln!(
            text,
            "app and tool       {tool}, newer than the running service"
        );
    }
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
        let (at, action, signer, outcome) = match entry {
            LoggedEntry::Known(entry) => {
                let outcome = match &entry.outcome {
                    AuditOutcome::Done => "done".to_owned(),
                    AuditOutcome::Refused { reason } => format!("refused: {reason}"),
                };
                let action = serde_json::to_string(&entry.action)?;
                (entry.at, action, &entry.signer, outcome)
            }
            LoggedEntry::Newer(entry) => {
                let outcome = match entry.outcome {
                    NewerOutcome::Done => "done",
                    NewerOutcome::Refused => "refused",
                };
                let action = "(a change this version does not know; update GrouPN)".to_owned();
                (entry.at, action, &entry.signer, outcome.to_owned())
            }
        };
        let signer = signer
            .as_ref()
            .map_or("no admin key", |signer| signer.comment.as_str());
        let ago = ago(at, now);
        let _ = writeln!(text, "{ago:>8} ago  {action}  {signer}  {outcome}");
    }
    Ok(text)
}

/// Every peer, one per line: name, node or phone, address in the hub's `overlay`, presence, and
/// published subnets.
pub fn peers(list: &PeerList, overlay: Overlay, now: Timestamp) -> String {
    let mut text = String::new();
    if list.peers.is_empty() {
        text.push_str("(no peers)\n");
    }
    for status in &list.peers {
        let peer = &status.peer;
        let _ = writeln!(
            text,
            "{:<16}{:<7}{:<14}{}{}",
            peer.name().as_str(),
            kind(peer.kind()),
            peer.address(overlay).to_string(),
            presence(status.presence, now),
            publishes(peer)
        );
    }
    text
}

/// Every device on the connected hubs, one line per address: name and kind on its first line,
/// then the address, its hub, presence, the name it has there when that is another one, and
/// published subnets. A line for each hub whose peers are not listed as they are now follows.
pub fn devices(list: &DeviceList, now: Timestamp) -> String {
    let mut text = String::new();
    if list.devices.is_empty() {
        text.push_str("(no peers)\n");
    }
    let hub_name = |id: ProfileId| {
        let hub = list.hubs.iter().find(|hub| hub.id == id);
        hub.map_or("?", |hub| hub.name.as_str())
    };
    let width = list.hubs.iter().map(|hub| hub.name.as_str().len()).max();
    let width = width.unwrap_or(0) + 2;
    for device in &list.devices {
        let (mut name, mut device_kind) = (device.name.as_str(), kind(device.kind));
        for place in &device.addresses {
            let presence = place.presence.map_or_else(
                || "unknown".to_owned(),
                |presence| self::presence(presence, now),
            );
            let _ = write!(
                text,
                "{name:<16}{device_kind:<7}{:<16}{:<width$}{presence}",
                place.address.to_string(),
                hub_name(place.hub),
            );
            if place.peer.name() != &device.name {
                let _ = write!(text, ", as {}", place.peer.name());
            }
            let _ = writeln!(text, "{}", publishes(&place.peer));
            (name, device_kind) = ("", "");
        }
    }
    for hub in &list.hubs {
        let name = &hub.name;
        let _ = match hub.listing {
            HubListing::Current => Ok(()),
            HubListing::LastKnown => writeln!(
                text,
                "({name} can't be reached: its peers are the last it listed)"
            ),
            HubListing::Unanswered => {
                writeln!(
                    text,
                    "({name} can't be reached: its peers show once it answers)"
                )
            }
            HubListing::Connecting => writeln!(text, "({name} is still connecting)"),
            HubListing::Unused => writeln!(
                text,
                "({name}'s peers are not listed: the internet profile doesn't use its LAN)"
            ),
        };
    }
    text
}

/// Each device's names, one per line: the shortest that leads to it, the address it leads to, and
/// the full name. A device on two hubs shows a name both know once, beside its first address; the
/// line of the other hub then has the full name alone, with the address there.
pub fn names(list: &NameList) -> String {
    let mut text = String::new();
    if list.entries.is_empty() {
        text.push_str(
            "(no names: this device has no hub, or its hubs have not listed any peers)\n",
        );
    }
    let shortest = |entry: &NameEntry| match (entry.short, list.support) {
        (true, NameSupport::Short) => entry.name.to_string(),
        (true, _) => format!("{}.{PEER_ZONE}", entry.name),
        (false, _) => entry.full_name(),
    };
    let width = list.entries.iter().map(|entry| shortest(entry).len()).max();
    let width = width.unwrap_or(0) + 2;
    let mut devices: Vec<Vec<&NameEntry>> = Vec::new();
    for entry in &list.entries {
        let known = devices
            .iter_mut()
            .find(|device| device[0].device_address == entry.device_address);
        match known {
            Some(device) => device.push(entry),
            None => devices.push(vec![entry]),
        }
    }
    for device in &mut devices {
        device.sort_by_key(|entry| entry.address != entry.device_address);
        let mut shown = Vec::new();
        for entry in device {
            let mut name = shortest(entry);
            let leads_to = if entry.short {
                entry.device_address
            } else {
                entry.address
            };
            let mut address = leads_to.to_string();
            if shown.contains(&name) {
                (name, address) = (String::new(), String::new());
            } else {
                shown.push(name.clone());
            }
            let _ = write!(text, "{name:<width$}{address:<17}");
            if entry.active {
                text.push_str(&entry.full_name());
            } else {
                let _ = write!(text, "not reached now ({} is off)", entry.hub_name);
            }
            if entry.address != leads_to {
                let _ = write!(text, " at {}", entry.address);
            }
            text.push_str(if entry.is_manual() {
                ", set by hand\n"
            } else {
                "\n"
            });
        }
    }
    match list.support {
        NameSupport::Short => {}
        NameSupport::FullOnly => text.push_str(
            "(names need their ending on this device: systemd-resolved 259 or later takes short \
             ones)\n",
        ),
        NameSupport::Unsupported => {
            text.push_str("(names do not work on this device: they need systemd-resolved)\n");
        }
    }
    text
}

/// The names as JSON, each with every form it has.
pub fn names_json(list: &NameList) -> serde_json::Value {
    let names: Vec<_> = list
        .entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "name": entry.name,
                "full_name": entry.full_name(),
                "address": entry.address,
                "device_address": entry.device_address,
                "peer": entry.peer,
                "manual": entry.is_manual(),
                "hub": entry.hub_name,
                "active": entry.active,
                "short": entry.short && list.support == NameSupport::Short,
            })
        })
        .collect();
    serde_json::json!({
        "zone": PEER_ZONE,
        "names": names,
    })
}

const fn kind(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Node => "node",
        DeviceKind::App => "phone",
    }
}

fn presence(presence: Presence, now: Timestamp) -> String {
    match presence {
        Presence::Online { last_handshake } => {
            format!("online, handshake {} ago", ago(last_handshake, now))
        }
        Presence::Offline {
            last_seen: Some(seen),
        } => format!("offline, last seen {} ago", ago(seen, now)),
        Presence::Offline { last_seen: None } => "offline, never seen".to_owned(),
    }
}

/// The subnets `peer` publishes, as the end of its line.
fn publishes(peer: &Peer) -> String {
    if peer.subnets().is_empty() {
        return String::new();
    }
    let subnets: Vec<String> = peer.subnets().iter().map(ToString::to_string).collect();
    format!(", publishes {}", subnets.join(", "))
}

/// A service's protocol and port as the CLI takes and shows them, such as `tcp/445`.
pub fn service_key(protocol: Protocol, port: NonZeroU16) -> String {
    let protocol = match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    };
    format!("{protocol}/{port}")
}

/// A service's level as the table shows it: the level that applies, and when this device
/// changed it, that it is its own and what the peer announced.
fn level(view: &ServiceView) -> String {
    match view.local_level {
        Some(own) => format!("{own} (yours; announced {})", view.announced_level()),
        None => view.effective_level().to_string(),
    }
}

/// Every announced service, one per line: the peer, the port, the name, the level and the last
/// probe.
pub fn services(list: &[ServiceView], now: Timestamp) -> String {
    let mut text = String::new();
    if list.is_empty() {
        text.push_str("(no services)\n");
    }
    for view in list {
        let entry = &view.entry;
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
            "{:<16}{:<11}{:<24}{:<36}{reachability}",
            entry.peer.as_str(),
            service_key(spec.protocol, spec.port),
            spec.name.as_str(),
            level(view)
        );
    }
    text
}

/// The note under the table when the list is the saved one, from the last sync.
pub fn saved_list_note(as_of: Timestamp, now: Timestamp) -> String {
    format!("(saved list, as of {} ago)\n", ago(as_of, now))
}

/// The services as JSON: each entry as the server lists it, with the announced, local and
/// effective levels, and `as_of`, the Unix time of the sync a saved list is from (`null` for a
/// list read now).
///
/// # Errors
/// When an entry cannot be written as JSON.
pub fn services_json(list: &[ServiceView], as_of: Option<Timestamp>) -> Result<String> {
    let services = list
        .iter()
        .map(|view| {
            let mut entry = serde_json::to_value(&view.entry)?;
            if let Some(fields) = entry.as_object_mut() {
                let announced = view.announced_level().as_str();
                let effective = view.effective_level().as_str();
                fields.insert("announced_level".to_owned(), announced.into());
                fields.insert(
                    "local_level".to_owned(),
                    view.local_level.map(|level| level.as_str()).into(),
                );
                fields.insert("effective_level".to_owned(), effective.into());
            }
            Ok(entry)
        })
        .collect::<Result<Vec<_>>>()?;
    let as_of = as_of.map(Timestamp::unix_seconds);
    Ok(serde_json::json!({ "services": services, "as_of": as_of }).to_string())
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
            "{:<11}{:<24}{:<10}{shown}",
            service_key(spec.protocol, spec.port),
            spec.name.as_str(),
            spec.level.as_str()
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
    use shared::{AccessLevel, ServiceEntry, ServiceSpec};

    use super::*;

    fn named(name: &str, hub: (&str, u8), host: u8, active: bool, short: bool) -> NameEntry {
        let (hub_name, key) = hub;
        let address = std::net::Ipv4Addr::new(10, 200 + key, 0, host);
        NameEntry {
            name: name.parse().unwrap(),
            peer: name.parse().unwrap(),
            hub: ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([key; 32])),
            hub_name: hub_name.parse().unwrap(),
            address,
            device_address: address,
            active,
            short,
        }
    }

    #[test]
    fn test_names_shows_a_device_on_two_hubs_once_beside_its_first_address() {
        let home = named("royal-pc", ("home", 1), 11, true, true);
        let tv = named("tv", ("home", 1), 9, true, true);
        let office = NameEntry {
            address: std::net::Ipv4Addr::new(10, 202, 0, 6),
            device_address: std::net::Ipv4Addr::new(10, 202, 0, 6),
            ..named("royal-pc", ("office", 2), 6, true, true)
        };
        let bank = NameEntry {
            name: "bank".parse().unwrap(),
            ..home.clone()
        };
        let on_office = |entry: NameEntry| NameEntry {
            device_address: office.address,
            ..entry
        };
        let list = NameList {
            support: NameSupport::Short,
            entries: vec![on_office(home), on_office(bank), tv, office.clone()],
        };

        assert_eq!(
            names(&list).lines().collect::<Vec<_>>(),
            [
                "royal-pc  10.202.0.6       royal-pc.office.groupn.internal",
                "                           royal-pc.home.groupn.internal at 10.201.0.11",
                "bank      10.202.0.6       bank.home.groupn.internal at 10.201.0.11, set by hand",
                "tv        10.201.0.9       tv.home.groupn.internal",
            ]
        );
        let json = names_json(&list);
        assert_eq!(json["names"][1]["manual"], true);
        assert_eq!(json["names"][1]["peer"], "royal-pc");
        assert_eq!(json["names"][1]["device_address"], "10.202.0.6");
    }

    #[test]
    fn test_audit_shows_a_line_a_newer_hub_wrote() {
        let entry = shared::NewerEntry {
            at: Timestamp::from_unix_seconds(0),
            signer: None,
            outcome: NewerOutcome::Refused,
        };
        let log = AuditLog {
            entries: vec![LoggedEntry::Newer(entry)],
        };
        let text = audit(&log, Timestamp::from_unix_seconds(60)).unwrap();
        assert!(text.contains("does not know"), "{text}");
        assert!(text.ends_with("no admin key  refused\n"), "{text}");
    }

    #[test]
    fn test_names_shows_the_shortest_that_leads_to_each_peer() {
        let entries = vec![
            named("nas", ("home", 1), 24, true, true),
            named("nas", ("office", 2), 40, true, false),
            named("tv", ("lab", 3), 9, false, false),
        ];
        let list = |support| NameList {
            support,
            entries: entries.clone(),
        };

        let short = names(&list(NameSupport::Short));
        assert_eq!(
            short.lines().collect::<Vec<_>>(),
            [
                "nas                         10.201.0.24      nas.home.groupn.internal",
                "nas.office.groupn.internal  10.202.0.40      nas.office.groupn.internal",
                "tv.lab.groupn.internal      10.203.0.9       not reached now (lab is off)",
            ]
        );
        let full = names(&list(NameSupport::FullOnly));
        assert!(full.starts_with("nas.groupn.internal  "), "{full}");
        assert!(full.contains("systemd-resolved 259"));
        assert!(names(&list(NameSupport::Unsupported)).contains("do not work"));

        let json = names_json(&list(NameSupport::FullOnly));
        assert_eq!(json["zone"], "groupn.internal");
        assert_eq!(json["names"][0]["full_name"], "nas.home.groupn.internal");
        assert_eq!(json["names"][0]["address"], "10.201.0.24");
        assert_eq!(json["names"][0]["short"], false);
    }

    #[test]
    fn test_updates_names_the_tool_only_when_the_service_is_older() {
        let state = v1::Updates {
            enabled: true,
            installed_version: "0.3.0".to_owned(),
            ..v1::Updates::default()
        };
        let shown = |tool: &str| updates(&state, tool, Timestamp::from_unix_seconds(0));
        let line = "installed          0.3.0\n\
                    app and tool       0.3.1, newer than the running service\n";
        assert!(shown("0.3.1").contains(line), "{}", shown("0.3.1"));
        for same_or_older in ["0.3.0", "0.2.7"] {
            assert!(!shown(same_or_older).contains("app and tool"));
        }
    }

    fn view(
        peer: &str,
        port: u16,
        announced: AccessLevel,
        local_level: Option<AccessLevel>,
    ) -> ServiceView {
        ServiceView {
            entry: ServiceEntry {
                peer: peer.parse().unwrap(),
                service: ServiceSpec {
                    name: "SSH".parse().unwrap(),
                    protocol: Protocol::Tcp,
                    port: NonZeroU16::new(port).unwrap(),
                    level: announced,
                },
                reachability: Reachability::NotChecked,
            },
            local_level,
            local_level_for_profile: false,
        }
    }

    fn app_lists() -> RuleLists {
        let mut lists = RuleLists::new();
        for (kind, value) in [
            (RuleListKind::Always, "example.com"),
            (RuleListKind::Always, "app:/usr/bin/firefox"),
            (RuleListKind::Never, "app:com.apple.Safari"),
        ] {
            let rule = RoutingRule::parse(value, shared::DomainMatch::WithSubdomains).unwrap();
            lists.add(kind, rule).unwrap();
        }
        lists
    }

    #[test]
    fn test_rules_mark_each_application_by_how_far_it_is_enforced() {
        let lists = app_lists();

        let names = ProfileNames::default();

        let not_yet = rules(&lists, Some(&status(AppEnforcement::NotYet, &[])), &names);
        assert!(
            not_yet.contains("  app:/usr/bin/firefox  (app, not enforced on this device yet)\n"),
            "{not_yet}"
        );
        assert!(not_yet.contains("  example.com\n"), "{not_yet}");

        let best = rules(
            &lists,
            Some(&status(AppEnforcement::BestEffort, &[])),
            &names,
        );
        assert!(
            best.contains("  app:com.apple.Safari  (app, best-effort)\n"),
            "{best}"
        );

        let exact = status(AppEnforcement::Exact, &[]);
        for known in [None, Some(&exact)] {
            let plain = rules(&lists, known, &names);
            assert!(plain.contains("  app:/usr/bin/firefox  (app)\n"), "{plain}");
        }
    }

    #[test]
    fn test_rules_name_the_hub_profile_and_say_when_the_device_has_no_such_profile() {
        let mut lists = app_lists();
        let parse = |value| RoutingRule::parse(value, shared::DomainMatch::WithSubdomains).unwrap();
        lists.add(RuleListKind::Always, parse("tcp/443")).unwrap();
        let hub = |byte| ProfileId::from_hub_key(shared::WgPublicKey::from_bytes([byte; 32]));
        lists.set_via(&parse("app:/usr/bin/firefox"), Some(hub(7)));
        lists.set_via(&parse("tcp/443"), Some(hub(9)));
        let names = ProfileNames::from_iter([(hub(7), "oracle".parse().unwrap())]);

        let text = rules(&lists, None, &names);

        assert!(
            text.contains("  app:/usr/bin/firefox  (app)  via oracle\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!("  tcp/443  via {}, INACTIVE: ", hub(9))),
            "{text}"
        );
        assert!(text.contains("  example.com\n"), "{text}");
    }

    fn status(enforcement: AppEnforcement, not_enforceable: &[&str]) -> AppRuleStatus {
        AppRuleStatus {
            stored: 2,
            active: 1,
            enforcement,
            not_enforceable: not_enforceable
                .iter()
                .map(|id| id.parse().unwrap())
                .collect(),
        }
    }

    #[test]
    fn test_rules_say_which_application_rule_cannot_be_enforced_at_all() {
        let lists = app_lists();
        let status = status(AppEnforcement::BestEffort, &["com.apple.Safari"]);

        let text = rules(&lists, Some(&status), &ProfileNames::default());

        assert!(
            text.contains(
                "  app:com.apple.Safari  (app, NOT ENFORCEABLE on this device: \
                 other apps share its network process)\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  app:/usr/bin/firefox  (app, best-effort)\n"),
            "{text}"
        );
    }

    #[test]
    fn test_services_table_shows_the_effective_level_and_an_override() {
        let list = [
            view("nas-04", 22, AccessLevel::Full, None),
            view(
                "nas-04",
                8080,
                AccessLevel::Lan,
                Some(AccessLevel::Internet),
            ),
        ];

        let text = services(&list, Timestamp::from_unix_seconds(0));

        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            format!(
                "{:<16}{:<11}{:<24}{:<36}not checked",
                "nas-04", "tcp/22", "SSH", "full"
            )
        );
        assert!(
            lines[1].contains("internet (yours; announced lan)"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn test_services_json_carries_the_three_levels() {
        let list = [view(
            "nas-04",
            8080,
            AccessLevel::Lan,
            Some(AccessLevel::Full),
        )];

        let json: serde_json::Value =
            serde_json::from_str(&services_json(&list, None).unwrap()).unwrap();

        let entry = &json["services"][0];
        assert_eq!(entry["peer"], "nas-04");
        assert_eq!(entry["announced_level"], "lan");
        assert_eq!(entry["local_level"], "full");
        assert_eq!(entry["effective_level"], "full");
        assert!(json["as_of"].is_null());
        let plain = services_json(
            &[view("nas-04", 22, AccessLevel::Lan, None)],
            Some(Timestamp::from_unix_seconds(1_764_320_100)),
        )
        .unwrap();
        let plain: serde_json::Value = serde_json::from_str(&plain).unwrap();
        assert!(plain["services"][0]["local_level"].is_null());
        assert_eq!(plain["as_of"], 1_764_320_100);
    }

    #[test]
    fn test_saved_list_note_says_how_old_the_list_is() {
        let at = Timestamp::from_unix_seconds;

        assert_eq!(
            saved_list_note(at(1_000), at(1_185)),
            "(saved list, as of 3m 5s ago)\n"
        );
    }

    #[test]
    fn test_local_services_table_shows_the_level_peers_get() {
        let local = [LocalService {
            service: view("laptop-07", 445, AccessLevel::Internet, None)
                .entry
                .service,
            announced: true,
        }];

        let text = local_services(&local);

        assert_eq!(
            text,
            format!(
                "{:<11}{:<24}{:<10}announced\n",
                "tcp/445", "SSH", "internet"
            )
        );
    }

    #[test]
    fn test_rule_import_lists_each_skipped_line_with_its_reason() {
        let mut lists = RuleLists::new();
        let report = lists.import(b"[always]\nexample.com\nexample.com\n[never]\n300.1.1.1\n");
        assert_eq!(
            rule_import(&report, 0, 0, true),
            "would add 1 always and 0 never\n\
             skipped line 3: example.com, already in always via VPN\n\
             skipped line 5: 300.1.1.1, \"300.1.1.1\" is not a valid address\n"
        );
        assert!(rule_import(&report, 0, 0, false).starts_with("added 1 always"));
    }

    #[test]
    fn test_rule_import_says_how_many_adapter_rules_it_set_only_when_there_are_some() {
        let mut lists = RuleLists::new();
        let report = lists.import(b"[always]\nexample.com\n");

        assert_eq!(
            rule_import(&report, 1, 2, false),
            "added 1 always and 0 never\nset 1 adapter rule\nset 2 app adapter exceptions\n"
        );
        assert_eq!(
            rule_import(&report, 2, 1, true),
            "would add 1 always and 0 never\nwould set 2 adapter rules\n\
             would set 1 app adapter exception\n"
        );
        assert!(!rule_import(&report, 0, 0, false).contains("adapter"));
    }

    #[test]
    fn test_a_stored_exception_says_what_the_user_has_to_know_on_each_system() {
        let status = AgentStatus {
            adapters: vec![adapter("{1}", "Wi-Fi", AdapterRule::Automatic)],
            ..shared::AgentStatus::try_from(v1::AgentStatus {
                connection: Some(shared::ConnectionState::Off.into()),
                routes: Some(shared::Routes::default().into()),
                rules: Some(shared::RuleCounts::default().into()),
                ..v1::AgentStatus::default()
            })
            .unwrap()
        };
        let stored = |app: &str, platform| {
            let adapters = ["{1}", "usb0"].map(|id| id.parse().unwrap());
            let exception = AdapterException::new(app.parse().unwrap(), adapters).unwrap();
            exception_stored(&status, &exception, platform)
        };

        assert_eq!(
            stored("/usr/bin/x", AppPlatform::Linux),
            "stored: /usr/bin/x prefers Wi-Fi, then usb0\nnot present now: usb0\n\
             start it with `groupn run -- /usr/bin/x`; if it is running, quit it first\n"
        );
        let mac = stored("org.x", AppPlatform::MacOs);
        assert!(mac.contains("GrouPN takes all of this device's traffic"));
        let safari = stored("com.apple.Safari", AppPlatform::MacOs);
        assert!(safari.contains("cannot be enforced here"), "{safari}");
    }

    fn adapter(id: &str, name: &str, rule: AdapterRule) -> AdapterStatus {
        AdapterStatus {
            id: id.parse().unwrap(),
            name: name.to_owned(),
            kind: Some(shared::AdapterKind::Wired),
            present: true,
            usable: true,
            rule,
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        }
    }

    fn absent(id: &str, rule: AdapterRule) -> AdapterStatus {
        AdapterStatus {
            name: String::new(),
            kind: None,
            present: false,
            usable: false,
            ..adapter(id, "", rule)
        }
    }

    fn prefer(number: u16) -> AdapterRule {
        AdapterRule::Prefer {
            priority: NonZeroU16::new(number).unwrap(),
        }
    }

    #[test]
    fn test_adapters_with_none_known_says_so_under_the_enforcement_line() {
        assert_eq!(
            adapters(&[], AdapterEnforcement::Exact),
            "adapter rules: enforced on this device\nno adapters known on this device\n"
        );
        assert_eq!(
            adapters(&[], AdapterEnforcement::NotYet),
            "adapter rules: only stored; this device does not enforce them yet\n\
             no adapters known on this device\n"
        );
        assert!(
            adapters(&[], AdapterEnforcement::BestEffort)
                .starts_with("adapter rules: enforced on this device, best-effort\n")
        );
    }

    #[test]
    fn test_adapters_lines_up_name_kind_rule_id_and_state() {
        let mut eth0 = adapter("aa:bb:cc:dd:ee:01", "eth0", prefer(1));
        eth0.carries_tunnel = true;
        eth0.carries_direct = true;
        let mut wlan0 = adapter("{3F25}", "Wi-Fi", AdapterRule::Automatic);
        wlan0.kind = Some(shared::AdapterKind::Wireless);
        let mut docker = adapter("docker0", "docker0", AdapterRule::Automatic);
        docker.kind = Some(shared::AdapterKind::Virtual);
        docker.skipped = Some(shared::AdapterSkip::Virtual);
        let mut down = adapter("eth9", "eth9", AdapterRule::Never);
        down.usable = false;
        down.skipped = Some(shared::AdapterSkip::Never);

        let text = adapter_rows(&[eth0, wlan0, docker, down, absent("{GONE}", prefer(2))]);

        let expected = [
            "eth0     wired     priority 1  aa:bb:cc:dd:ee:01  in use: tunnel and direct traffic",
            "Wi-Fi    wireless  automatic   {3F25}             ready",
            "docker0  virtual   automatic   docker0            skipped: a virtual adapter",
            "eth9     wired     never       eth9               skipped: never, by its rule",
            "-        -         priority 2  {GONE}             not present now",
        ];
        assert_eq!(text, format!("{}\n", expected.join("\n")));
    }

    #[test]
    fn test_adapter_state_says_what_carries_and_why_a_carrier_is_also_flagged() {
        let mut tunnel_only = adapter("eth0", "eth0", AdapterRule::Automatic);
        tunnel_only.carries_tunnel = true;
        let mut failing = tunnel_only.clone();
        failing.carries_direct = true;
        failing.skipped = Some(shared::AdapterSkip::Failing);
        let mut direct_only = adapter("eth1", "eth1", AdapterRule::Automatic);
        direct_only.carries_direct = true;
        let mut unusable = adapter("eth2", "eth2", AdapterRule::Automatic);
        unusable.usable = false;

        assert_eq!(adapter_state(&tunnel_only), "in use: tunnel");
        assert_eq!(adapter_state(&direct_only), "in use: direct traffic");
        assert_eq!(
            adapter_state(&failing),
            "in use: tunnel and direct traffic; the exit did not answer through it"
        );
        assert_eq!(adapter_state(&unusable), "not usable");
    }

    #[test]
    fn test_adapter_rule_stored_names_the_adapter_and_says_when_the_rule_waits() {
        let here = [adapter("{3F25}", "Wi-Fi", AdapterRule::Automatic)];
        let id = |text: &str| text.parse::<AdapterId>().unwrap();

        assert_eq!(
            adapter_rule_stored(&here, &id("{3F25}"), prefer(2)),
            "stored: Wi-Fi is tried at priority 2"
        );
        assert_eq!(
            adapter_rule_stored(&here, &id("{3f25}"), AdapterRule::Never),
            "stored: Wi-Fi is never used"
        );
        assert_eq!(
            adapter_rule_stored(&here, &id("{GONE}"), AdapterRule::Never),
            "stored: {GONE} is never used (not present now; the rule waits for it)"
        );
        assert_eq!(
            adapter_rule_stored(&here, &id("{3F25}"), AdapterRule::Automatic),
            "stored: Wi-Fi is automatic"
        );
    }
}

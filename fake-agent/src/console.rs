//! The commands typed into the fake agent's console, one per line, for manual checks.

use std::{fmt, str::FromStr};

use contract::AgentError;
use shared::{
    AdapterEnforcement, AdapterKind, AdapterRule, AdapterSkip, AdapterStatus, AgentStatus,
    AppEnforcement, ConnectionState, PeerName, ProfileStatus, RuleCounts, Selection,
    peer_names::NameSupport, tunnel::Slot,
};

use crate::{
    ExceptionFault, FakeAgent, Fault, HealthMode, ParseError, Phase,
    agent::hubs::HubPart,
    lan::{NotOnLan, Probe},
};

/// The console's help text.
pub const HELP: &str = "\
commands:
  off | connecting | up | reconnecting | down   move the tunnel to that state now
  busy | fail        the next call answers \"busy\" or \"the agent failed\"
  reset              forget the profile, as before first run
  rules <always> <never>                         replace the lists with that many rules
  cdn on | cdn off   offer the CDN exit route, or take it away
  hubs <count>       hold that many hubs, 1 to 8: the selected one and samples beside it
  hub <name> up | down                           whether a hub answers, on or off
  hub <name> silent | listed                     a hub that never listed its peers, or did
  hub <name> old-names | names                   a hub from before names set by hand, or not
  peer <name> called [names...]                  give a peer names, as another admin would
  peer <name> online | offline                   change a peer's presence
  peer <name> direct | through-hub               put a peer on this device's LAN, or take it off
  peer <name> unproven                           a peer that does not say which device it is
                                                 (office/nas-04 names a peer of another hub)
  devices on | older                             list every hub's peers, or an agent before it
  names short | full-only | none | older         which names of peers work here, or an agent
                                                 before them
  admin answers | silent                         whether the hub answers an admin's change
  lan-direct on | off | older                    the LAN direct switch, or an agent before it
  lan-direct <hub> offered | off | too-old | blocked
                                                 a hub's part in it; blocked: no nftables here
  service <peer> <port> reachable | unreachable | checking | unchecked
                                                 change what the last probe found
  lan sample | lan empty                         the sample peers and services, or none
  local sample | local empty                     this device's sample services, or none
  health ok | crash-loop | stale-stream          the health the status reports
  adapters sample | failover | mac | linux | none
                                                 the machine's adapters: the design's sample,
                                                 the same with Ethernet passed over, a Mac's,
                                                 a Linux machine's, or none
  apps exact | best-effort | not-yet             how far app rules are enforced
  adapter-rules exact | best-effort | not-yet    how far adapter rules are enforced
  app-adapter <adapter> down | failing | hub-blocked | ok
                                                 what is wrong with an adapter for the apps that
                                                 prefer it, by its name or id
  app-adapters on | older                        apps may prefer adapters, or an agent before it
  status           print the status
  help               print this text
  quit               stop the fake agent";

/// One console command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Moves the tunnel to a state at once, stopping any script.
    Enter(Phase),
    /// The next unary call answers this error.
    Fail(Fault),
    /// Forgets the profile.
    Reset,
    /// Replaces the lists with this many rules each.
    Rules(RuleCounts),
    /// Offers the CDN exit route (`true`), or takes it away.
    Cdn(bool),
    /// Holds this many hubs.
    Hubs(u8),
    /// Makes a hub's exit answer (`true`), or not.
    Hub {
        name: String,
        answers: bool,
    },
    /// Makes a hub one that listed its peers (`true`), or one that never did.
    HubLists {
        name: String,
        lists: bool,
    },
    /// Takes a peer's proof of which device it is.
    Unproven {
        peer: String,
    },
    /// Lists the devices of every hub (`true`), or plays an agent from before it.
    Devices(bool),
    /// Says which names of peers work here; `None` plays an agent from before them.
    Names(Option<NameSupport>),
    /// Makes a hub one that knows names set by hand (`true`), or one from before them.
    HubNames {
        name: String,
        takes_names: bool,
    },
    /// Gives a peer these names by hand.
    Call {
        peer: String,
        names: Vec<PeerName>,
    },
    /// Has the hub answer an admin's change (`true`), or say nothing.
    AdminAnswers(bool),
    /// Brings a peer online (`true`) or takes it offline.
    Presence {
        peer: String,
        online: bool,
    },
    /// Puts a peer on this device's LAN (`true`), or takes it off.
    Direct {
        peer: String,
        direct: bool,
    },
    /// Turns LAN direct on or off; `None` plays an agent from before it.
    LanDirect(Option<bool>),
    /// Sets what a hub does with LAN direct.
    HubPart {
        hub: String,
        part: HubPart,
    },
    /// Sets what the last probe of a peer's service found.
    Probe {
        peer: String,
        port: u16,
        probe: Probe,
    },
    /// Fills the LAN with the sample (`true`), or empties it.
    Lan(bool),
    /// Fills this device's services with the sample (`true`), or empties them.
    Local(bool),
    /// Reports this health from now on: a crash loop, a stale stream, or all well.
    Health(HealthMode),
    /// Gives the machine these adapters.
    Adapters(SampleAdapters),
    /// Says app rules are enforced this far.
    Apps(AppEnforcement),
    /// Says adapter rules are enforced this far.
    AdapterRules(AdapterEnforcement),
    /// Has something go wrong with an adapter for the apps that prefer it, or mends it.
    AppAdapter {
        adapter: String,
        fault: Option<ExceptionFault>,
    },
    /// Knows the adapters apps prefer (`true`), or plays an agent from before them.
    AppAdapters(bool),
    Status,
    Help,
    Quit,
}

impl FromStr for Command {
    type Err = ParseError;

    fn from_str(line: &str) -> Result<Self, Self::Err> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let command = match words.as_slice() {
            ["off"] => Self::Enter(Phase::Off),
            ["connecting"] => Self::Enter(Phase::Connecting),
            ["up" | "connected"] => Self::Enter(Phase::Connected),
            ["reconnecting"] => Self::Enter(Phase::Reconnecting),
            ["down"] => Self::Enter(Phase::Down),
            ["busy"] => Self::Fail(Fault::Busy),
            ["fail"] => Self::Fail(Fault::Failure),
            ["reset"] => Self::Reset,
            ["rules", always, never] => Self::Rules(RuleCounts {
                always: count(always)?,
                never: count(never)?,
            }),
            ["cdn", "on"] => Self::Cdn(true),
            ["cdn", "off"] => Self::Cdn(false),
            ["hubs", count] => Self::Hubs(
                count
                    .parse()
                    .ok()
                    .filter(|count| (1..=Slot::COUNT).contains(count))
                    .ok_or_else(|| ParseError::new(format!("{count:?} is not 1 to 8 hubs")))?,
            ),
            ["hub", name, state @ ("up" | "down")] => Self::Hub {
                name: (*name).to_owned(),
                answers: *state == "up",
            },
            ["hub", name, state @ ("silent" | "listed")] => Self::HubLists {
                name: (*name).to_owned(),
                lists: *state == "listed",
            },
            ["peer", peer, "unproven"] => Self::Unproven {
                peer: (*peer).to_owned(),
            },
            ["devices", "on"] => Self::Devices(true),
            ["devices", "older"] => Self::Devices(false),
            ["names", "short"] => Self::Names(Some(NameSupport::Short)),
            ["names", "full-only"] => Self::Names(Some(NameSupport::FullOnly)),
            ["names", "none"] => Self::Names(Some(NameSupport::Unsupported)),
            ["names", "older"] => Self::Names(None),
            ["admin", "answers"] => Self::AdminAnswers(true),
            ["admin", "silent"] => Self::AdminAnswers(false),
            ["hub", name, state @ ("names" | "old-names")] => Self::HubNames {
                name: (*name).to_owned(),
                takes_names: *state == "names",
            },
            ["peer", peer, "called", names @ ..] => Self::Call {
                peer: (*peer).to_owned(),
                names: names
                    .iter()
                    .map(|name| {
                        name.parse()
                            .map_err(|error| ParseError::new(format!("{name:?}: {error}")))
                    })
                    .collect::<Result<_, _>>()?,
            },
            ["peer", peer, state @ ("online" | "offline")] => Self::Presence {
                peer: (*peer).to_owned(),
                online: *state == "online",
            },
            ["peer", peer, state @ ("direct" | "through-hub")] => Self::Direct {
                peer: (*peer).to_owned(),
                direct: *state == "direct",
            },
            ["lan-direct", "on"] => Self::LanDirect(Some(true)),
            ["lan-direct", "off"] => Self::LanDirect(Some(false)),
            ["lan-direct", "older"] => Self::LanDirect(None),
            ["lan-direct", hub, part] => Self::HubPart {
                hub: (*hub).to_owned(),
                part: hub_part(part)?,
            },
            ["service", peer, port, state] => Self::Probe {
                peer: (*peer).to_owned(),
                port: port
                    .parse()
                    .map_err(|_| ParseError::new(format!("{port:?} is not a port")))?,
                probe: probe(state)?,
            },
            ["lan", "sample"] => Self::Lan(true),
            ["lan", "empty"] => Self::Lan(false),
            ["local", "sample"] => Self::Local(true),
            ["local", "empty"] => Self::Local(false),
            ["health", mode] => Self::Health(mode.parse()?),
            ["adapters", "sample"] => Self::Adapters(SampleAdapters::Sample),
            ["adapters", "failover"] => Self::Adapters(SampleAdapters::Failover),
            ["adapters", "mac"] => Self::Adapters(SampleAdapters::Mac),
            ["adapters", "linux"] => Self::Adapters(SampleAdapters::Linux),
            ["adapters", "none"] => Self::Adapters(SampleAdapters::None),
            ["apps", level] => Self::Apps(match enforcement(level)? {
                Enforcement::Exact => AppEnforcement::Exact,
                Enforcement::BestEffort => AppEnforcement::BestEffort,
                Enforcement::NotYet => AppEnforcement::NotYet,
            }),
            ["adapter-rules", level] => Self::AdapterRules(match enforcement(level)? {
                Enforcement::Exact => AdapterEnforcement::Exact,
                Enforcement::BestEffort => AdapterEnforcement::BestEffort,
                Enforcement::NotYet => AdapterEnforcement::NotYet,
            }),
            // An adapter's name may hold spaces ("Ethernet 2").
            ["app-adapter", name @ .., state] if !name.is_empty() => Self::AppAdapter {
                adapter: name.join(" "),
                fault: match *state {
                    "down" => Some(ExceptionFault::Down),
                    "failing" => Some(ExceptionFault::Failing),
                    "hub-blocked" => Some(ExceptionFault::HubBlocked),
                    "ok" => None,
                    _ => {
                        return Err(ParseError::new(format!(
                            "{state:?} is not down, failing, hub-blocked or ok"
                        )));
                    }
                },
            },
            ["app-adapters", "on"] => Self::AppAdapters(true),
            ["app-adapters", "older"] => Self::AppAdapters(false),
            ["status"] => Self::Status,
            ["help"] => Self::Help,
            ["quit" | "exit"] => Self::Quit,
            _ => return Err(ParseError::new(format!("unknown command {line:?}"))),
        };
        Ok(command)
    }
}

fn count(word: &str) -> Result<u32, ParseError> {
    word.parse()
        .map_err(|_| ParseError::new(format!("{word:?} is not a rule count")))
}

/// The machine adapters the console can set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleAdapters {
    /// The design's page: Ethernet carrying everything, Wi-Fi, Tailscale and a VM switch.
    Sample,
    /// The same with Ethernet passed over and Wi-Fi carrying the tunnel.
    Failover,
    /// A Mac's: BSD names and MAC ids, the USB Ethernet carrying everything, Wi-Fi, Tailscale's
    /// utun and a VM bridge; the macOS app names them as System Settings does.
    Mac,
    /// A Linux machine's: kernel names and MAC ids, wired carrying everything, Wi-Fi, Tailscale,
    /// Docker's bridge and a USB adapter a never rule names that is unplugged; the Linux app
    /// names them as NetworkManager does.
    Linux,
    None,
}

impl SampleAdapters {
    fn adapters(self) -> Vec<AdapterStatus> {
        let failover = self == Self::Failover;
        let adapter = |id: &str, name: &str, kind: AdapterKind| AdapterStatus {
            id: id
                .parse()
                .unwrap_or_else(|_| unreachable!("sample ids are valid")),
            name: name.to_owned(),
            kind: Some(kind),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: false,
            carries_direct: false,
        };
        match self {
            Self::None => Vec::new(),
            Self::Mac => vec![
                AdapterStatus {
                    carries_tunnel: true,
                    carries_direct: true,
                    ..adapter("a0:ce:c8:01:02:03", "en11", AdapterKind::Wired)
                },
                adapter("en0", "en0", AdapterKind::Wireless),
                AdapterStatus {
                    skipped: Some(AdapterSkip::Tailscale),
                    ..adapter("utun5", "utun5", AdapterKind::Tunnel)
                },
                AdapterStatus {
                    skipped: Some(AdapterSkip::Virtual),
                    ..adapter("bridge100", "bridge100", AdapterKind::Virtual)
                },
            ],
            Self::Linux => vec![
                AdapterStatus {
                    carries_tunnel: true,
                    carries_direct: true,
                    ..adapter("00:1c:42:0a:0b:0c", "enp0s5", AdapterKind::Wired)
                },
                adapter("wlp2s0", "wlp2s0", AdapterKind::Wireless),
                AdapterStatus {
                    skipped: Some(AdapterSkip::Tailscale),
                    ..adapter("tailscale0", "tailscale0", AdapterKind::Tunnel)
                },
                AdapterStatus {
                    skipped: Some(AdapterSkip::Virtual),
                    ..adapter("02:42:ac:11:00:01", "docker0", AdapterKind::Virtual)
                },
                AdapterStatus {
                    name: String::new(),
                    kind: None,
                    present: false,
                    usable: false,
                    rule: AdapterRule::Never,
                    ..adapter("00:e0:4c:68:00:01", "", AdapterKind::Wired)
                },
            ],
            Self::Sample | Self::Failover => vec![
                AdapterStatus {
                    skipped: failover.then_some(AdapterSkip::Failing),
                    carries_tunnel: !failover,
                    carries_direct: true,
                    ..adapter("{E7A1-ETHERNET}", "Ethernet", AdapterKind::Wired)
                },
                AdapterStatus {
                    carries_tunnel: failover,
                    ..adapter("{51F0-WIFI}", "Wi-Fi", AdapterKind::Wireless)
                },
                AdapterStatus {
                    skipped: Some(AdapterSkip::Tailscale),
                    ..adapter("{7A11-TAILSCALE}", "Tailscale", AdapterKind::Tunnel)
                },
                AdapterStatus {
                    skipped: Some(AdapterSkip::Virtual),
                    ..adapter(
                        "{0D5E-VSWITCH}",
                        "vEthernet (Default Switch)",
                        AdapterKind::Virtual,
                    )
                },
            ],
        }
    }
}

/// How far a kind of rule is enforced, as the console's words name it.
enum Enforcement {
    Exact,
    BestEffort,
    NotYet,
}

fn enforcement(word: &str) -> Result<Enforcement, ParseError> {
    match word {
        "exact" => Ok(Enforcement::Exact),
        "best-effort" => Ok(Enforcement::BestEffort),
        "not-yet" => Ok(Enforcement::NotYet),
        _ => Err(ParseError::new(format!(
            "{word:?} is not exact, best-effort or not-yet"
        ))),
    }
}

fn hub_part(word: &str) -> Result<HubPart, ParseError> {
    match word {
        "offered" => Ok(HubPart::Offered),
        "off" => Ok(HubPart::TurnedOff),
        "too-old" => Ok(HubPart::TooOld),
        "blocked" => Ok(HubPart::Blocked),
        _ => Err(ParseError::new(format!(
            "{word:?} is not offered, off, too-old or blocked"
        ))),
    }
}

fn probe(word: &str) -> Result<Probe, ParseError> {
    match word {
        "reachable" => Ok(Probe::Reachable),
        "unreachable" => Ok(Probe::Unreachable),
        "checking" => Ok(Probe::Checking),
        "unchecked" => Ok(Probe::NotChecked),
        _ => Err(ParseError::new(format!("{word:?} is not a probe result"))),
    }
}

/// Why the console refused a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Agent(AgentError),
    Lan(NotOnLan),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent(error) => error.fmt(f),
            Self::Lan(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<AgentError> for Refusal {
    fn from(error: AgentError) -> Self {
        Self::Agent(error)
    }
}

impl From<NotOnLan> for Refusal {
    fn from(error: NotOnLan) -> Self {
        Self::Lan(error)
    }
}

/// Runs a command on the agent and returns the line to print. Quit is the caller's.
///
/// # Errors
/// [`AgentError::NoProfile`] for a command that needs an imported profile; [`NotOnLan`] for a
/// peer or service the fake LAN does not hold.
pub fn apply(agent: &FakeAgent, command: Command) -> Result<String, Refusal> {
    match command {
        Command::Enter(phase) => agent.enter(phase)?,
        Command::Fail(fault) => agent.set_fault(fault),
        Command::Reset => agent.reset(),
        Command::Rules(rules) => agent.set_rules(rules),
        Command::Cdn(offered) => agent.set_cdn(offered)?,
        Command::Hubs(count) => agent.set_hubs(count)?,
        Command::Hub { name, answers } => agent.set_hub_answers(&name, answers)?,
        Command::HubLists { name, lists } => {
            agent.set_hub_lists(&name, lists)?;
            return Ok(format!(
                "{name} {}",
                if lists { "listed" } else { "silent" }
            ));
        }
        Command::Unproven { peer } => {
            agent.forget_proof(&peer)?;
            return Ok(format!("{peer} unproven"));
        }
        Command::Devices(lists) => {
            agent.set_lists_devices(lists);
            return Ok(format!("devices {}", if lists { "on" } else { "older" }));
        }
        Command::Names(support) => {
            agent.set_names(support);
            return Ok(format!("names {support:?}"));
        }
        Command::HubNames { name, takes_names } => {
            agent.set_hub_takes_names(&name, takes_names)?;
            return Ok(format!(
                "{name} {}",
                if takes_names { "names" } else { "old-names" }
            ));
        }
        Command::Call { peer, names } => {
            agent.call_peer(&peer, &names)?;
            return Ok(format!("{peer} has {} names by hand", names.len()));
        }
        Command::AdminAnswers(answers) => {
            agent.set_admin_answers(answers);
            return Ok(format!(
                "admin {}",
                if answers { "answers" } else { "silent" }
            ));
        }
        Command::Presence { peer, online } => {
            agent.set_online(&peer, online)?;
            return Ok(format!(
                "{peer} {}",
                if online { "online" } else { "offline" }
            ));
        }
        Command::Direct { peer, direct } => agent.set_direct(&peer, direct)?,
        Command::LanDirect(state) => agent.set_lan_direct_as(state),
        Command::HubPart { hub, part } => agent.set_hub_part(&hub, part)?,
        Command::Probe { peer, port, probe } => {
            agent.set_reachability(&peer, port, probe)?;
            return Ok(format!("{peer} port {port}: {probe:?}"));
        }
        Command::Lan(sample) => {
            agent.set_sample_lan(sample);
            return Ok(format!("lan {}", if sample { "sample" } else { "empty" }));
        }
        Command::Local(sample) => {
            agent.set_sample_local(sample);
            return Ok(format!("local {}", if sample { "sample" } else { "empty" }));
        }
        Command::Health(mode) => {
            agent.set_health(mode);
            return Ok(format!("health {mode}"));
        }
        Command::Adapters(sample) => {
            agent.set_adapters(sample.adapters());
            return Ok(format!("adapters {sample:?}"));
        }
        Command::Apps(enforcement) => {
            agent.set_app_enforcement(enforcement);
            return Ok(format!("app rules {enforcement:?}"));
        }
        Command::AdapterRules(enforcement) => {
            agent.set_adapter_enforcement(enforcement);
            return Ok(format!("adapter rules {enforcement:?}"));
        }
        Command::AppAdapter { adapter, fault } => {
            match fault {
                Some(fault) => agent.set_exception_fault(&adapter, fault),
                None => agent.clear_exception_fault(&adapter),
            }
            return Ok(format!("{adapter} {fault:?}"));
        }
        Command::AppAdapters(known) => {
            agent.set_has_exceptions(known);
            return Ok(format!(
                "app adapters {}",
                if known { "on" } else { "older" }
            ));
        }
        Command::Help => return Ok(HELP.to_owned()),
        Command::Status | Command::Quit => {}
    }
    Ok(describe(&agent.status()))
}

/// Describes a status in one line, such as "connected in full via reality, 10.66.0.21, rules
/// 3 always and 2 never".
pub fn describe(status: &AgentStatus) -> String {
    let state = match status.connection {
        ConnectionState::Off => "off".to_owned(),
        ConnectionState::Connecting { selection } => format!("connecting in {}", with(selection)),
        ConnectionState::Connected { selection, .. } => {
            format!("connected in {}", with(selection))
        }
        ConnectionState::Reconnecting { selection, .. } => {
            format!("reconnecting in {}", with(selection))
        }
        ConnectionState::Down { selection, .. } => format!("down in {}", with(selection)),
    };
    let address = status
        .address
        .map_or_else(|| "no profile".to_owned(), |address| address.to_string());
    let mut line = format!(
        "{state}, {address}, rules {} always and {} never",
        status.rules.always, status.rules.never
    );
    if status.profiles.len() > 1 {
        let hubs: Vec<String> = status.profiles.iter().map(hub).collect();
        line.push_str(&format!(", hubs {}", hubs.join(" and ")));
    }
    let direct = status
        .profiles
        .iter()
        .map(|hub| hub.lan_direct.peers.len())
        .sum::<usize>();
    if direct > 0 {
        line.push_str(&format!(", {direct} direct on the LAN"));
    }
    line
}

/// One hub in a few words, such as "office connected".
fn hub(profile: &ProfileStatus) -> String {
    let state = match profile.connection {
        ConnectionState::Off if profile.exit_up == Some(false) => "off, exit down",
        ConnectionState::Off if profile.exit_up == Some(true) => "off, exit kept",
        ConnectionState::Off => "off",
        ConnectionState::Connecting { .. } => "connecting",
        ConnectionState::Connected { .. } => "connected",
        ConnectionState::Reconnecting { .. } => "reconnecting",
        ConnectionState::Down { .. } => "down",
    };
    let selected = if profile.selected { " (selected)" } else { "" };
    format!("{}{selected} {state}", profile.name)
}

fn with(selection: Selection) -> String {
    format!("{} via {}", selection.profile, selection.exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_parse_reads_every_form() {
        assert_eq!("up".parse(), Ok(Command::Enter(Phase::Connected)));
        assert_eq!(" down ".parse(), Ok(Command::Enter(Phase::Down)));
        assert_eq!("busy".parse(), Ok(Command::Fail(Fault::Busy)));
        assert_eq!(
            "rules 3 2".parse(),
            Ok(Command::Rules(RuleCounts {
                always: 3,
                never: 2
            }))
        );
        assert_eq!("cdn on".parse(), Ok(Command::Cdn(true)));
        assert_eq!("hubs 8".parse(), Ok(Command::Hubs(8)));
        assert!("hubs 9".parse::<Command>().is_err());
        assert_eq!(
            "hub office down".parse(),
            Ok(Command::Hub {
                name: "office".to_owned(),
                answers: false
            })
        );
        assert_eq!(
            "peer phone-03 online".parse(),
            Ok(Command::Presence {
                peer: "phone-03".to_owned(),
                online: true
            })
        );
        assert_eq!(
            "peer nas-04 direct".parse(),
            Ok(Command::Direct {
                peer: "nas-04".to_owned(),
                direct: true
            })
        );
        assert_eq!(
            "hub office silent".parse(),
            Ok(Command::HubLists {
                name: "office".to_owned(),
                lists: false
            })
        );
        assert_eq!(
            "peer office/nas-04 unproven".parse(),
            Ok(Command::Unproven {
                peer: "office/nas-04".to_owned()
            })
        );
        assert_eq!("devices older".parse(), Ok(Command::Devices(false)));
        assert_eq!(
            "names full-only".parse(),
            Ok(Command::Names(Some(NameSupport::FullOnly)))
        );
        assert_eq!("names older".parse(), Ok(Command::Names(None)));
        assert_eq!("admin silent".parse(), Ok(Command::AdminAnswers(false)));
        assert_eq!(
            "hub home old-names".parse(),
            Ok(Command::HubNames {
                name: "home".to_owned(),
                takes_names: false
            })
        );
        assert_eq!(
            "peer office/build-01 called cloud web".parse(),
            Ok(Command::Call {
                peer: "office/build-01".to_owned(),
                names: vec!["cloud".parse().unwrap(), "web".parse().unwrap()]
            })
        );
        assert!("peer nas-04 called two_words".parse::<Command>().is_err());
        assert_eq!("lan-direct older".parse(), Ok(Command::LanDirect(None)));
        assert_eq!(
            "lan-direct office too-old".parse(),
            Ok(Command::HubPart {
                hub: "office".to_owned(),
                part: HubPart::TooOld
            })
        );
        assert_eq!(
            "service nas-04 8080 unreachable".parse(),
            Ok(Command::Probe {
                peer: "nas-04".to_owned(),
                port: 8080,
                probe: Probe::Unreachable
            })
        );
        assert_eq!("lan empty".parse(), Ok(Command::Lan(false)));
        assert_eq!("local sample".parse(), Ok(Command::Local(true)));
        assert_eq!(
            "adapters failover".parse(),
            Ok(Command::Adapters(SampleAdapters::Failover))
        );
        assert_eq!(
            "apps best-effort".parse(),
            Ok(Command::Apps(AppEnforcement::BestEffort))
        );
        assert_eq!(
            "adapter-rules not-yet".parse(),
            Ok(Command::AdapterRules(AdapterEnforcement::NotYet))
        );
        assert_eq!(
            "app-adapter Ethernet 2 hub-blocked".parse(),
            Ok(Command::AppAdapter {
                adapter: "Ethernet 2".to_owned(),
                fault: Some(ExceptionFault::HubBlocked)
            })
        );
        assert_eq!(
            "app-adapters older".parse(),
            Ok(Command::AppAdapters(false))
        );
        assert_eq!("exit".parse(), Ok(Command::Quit));
    }

    #[test]
    fn test_sample_adapters_carry_by_the_design() {
        let sample = SampleAdapters::Sample.adapters();
        assert_eq!(sample.len(), 4);
        assert!(sample[0].carries_tunnel && sample[0].carries_direct);
        let failover = SampleAdapters::Failover.adapters();
        assert_eq!(failover[0].skipped, Some(AdapterSkip::Failing));
        assert!(!failover[0].carries_tunnel && failover[0].carries_direct);
        assert!(failover[1].carries_tunnel);
        assert!(SampleAdapters::None.adapters().is_empty());
        let mac = SampleAdapters::Mac.adapters();
        assert_eq!(
            mac.iter()
                .map(|adapter| adapter.name.as_str())
                .collect::<Vec<_>>(),
            ["en11", "en0", "utun5", "bridge100"]
        );
        assert!(mac[0].carries_tunnel && mac[0].carries_direct);
        assert_eq!(mac[2].skipped, Some(AdapterSkip::Tailscale));
        assert_eq!(
            "adapters mac".parse(),
            Ok(Command::Adapters(SampleAdapters::Mac))
        );
        let linux = SampleAdapters::Linux.adapters();
        assert_eq!(
            linux
                .iter()
                .map(|adapter| adapter.name.as_str())
                .collect::<Vec<_>>(),
            ["enp0s5", "wlp2s0", "tailscale0", "docker0", ""]
        );
        assert!(!linux[4].present && linux[4].rule == AdapterRule::Never);
        assert_eq!(
            "adapters linux".parse(),
            Ok(Command::Adapters(SampleAdapters::Linux))
        );
    }

    #[test]
    fn test_command_parse_refuses_unknown_input() {
        assert!("rules three 2".parse::<Command>().is_err());
        assert!("cdn maybe".parse::<Command>().is_err());
        assert!("peer phone-03 away".parse::<Command>().is_err());
        assert!("service nas-04 70000 reachable".parse::<Command>().is_err());
        assert!("service nas-04 8080 maybe".parse::<Command>().is_err());
        assert!("apps sometimes".parse::<Command>().is_err());
        assert!("adapters many".parse::<Command>().is_err());
        assert!("connect".parse::<Command>().is_err());
    }
}

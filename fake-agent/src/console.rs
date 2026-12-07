//! The commands typed into the fake agent's console, one per line, for manual checks.

use std::{fmt, str::FromStr};

use contract::AgentError;
use shared::{AgentStatus, ConnectionState, RuleCounts, Selection};

use crate::{
    FakeAgent, Fault, HealthMode, ParseError, Phase,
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
  peer <name> online | offline                   change a peer's presence
  service <peer> <port> reachable | unreachable | checking | unchecked
                                                 change what the last probe found
  lan sample | lan empty                         the sample peers and services, or none
  local sample | local empty                     this device's sample services, or none
  health ok | crash-loop | stale-stream          the health the status reports
  status            print the status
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
    /// Brings a peer online (`true`) or takes it offline.
    Presence {
        peer: String,
        online: bool,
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
            ["peer", peer, state @ ("online" | "offline")] => Self::Presence {
                peer: (*peer).to_owned(),
                online: *state == "online",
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
        Command::Presence { peer, online } => {
            agent.set_online(&peer, online)?;
            return Ok(format!(
                "{peer} {}",
                if online { "online" } else { "offline" }
            ));
        }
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
    format!(
        "{state}, {address}, rules {} always and {} never",
        status.rules.always, status.rules.never
    )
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
        assert_eq!(
            "peer phone-03 online".parse(),
            Ok(Command::Presence {
                peer: "phone-03".to_owned(),
                online: true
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
        assert_eq!("exit".parse(), Ok(Command::Quit));
    }

    #[test]
    fn test_command_parse_refuses_unknown_input() {
        assert!("rules three 2".parse::<Command>().is_err());
        assert!("cdn maybe".parse::<Command>().is_err());
        assert!("peer phone-03 away".parse::<Command>().is_err());
        assert!("service nas-04 70000 reachable".parse::<Command>().is_err());
        assert!("service nas-04 8080 maybe".parse::<Command>().is_err());
        assert!("connect".parse::<Command>().is_err());
    }
}

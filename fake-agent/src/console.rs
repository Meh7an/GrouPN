//! The commands typed into the fake agent's console, one per line, for manual checks.

use std::str::FromStr;

use contract::AgentError;
use shared::{AgentStatus, ConnectionState, RuleCounts, Selection};

use crate::{FakeAgent, Fault, ParseError, Phase};

/// The console's help text.
pub const HELP: &str = "\
commands:
  off | connecting | up | reconnecting | down   move the tunnel to that state now
  busy | fail        the next call answers \"busy\" or \"the agent failed\"
  reset              forget the profile, as before first run
  rules <always> <never>                         set the rule counts
  cdn on | cdn off   offer the CDN exit route, or take it away
  status             print the status
  help               print this text
  quit               stop the fake agent";

/// One console command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Moves the tunnel to a state at once, stopping any script.
    Enter(Phase),
    /// The next unary call answers this error.
    Fail(Fault),
    /// Forgets the profile.
    Reset,
    /// Sets how many rules each list holds.
    Rules(RuleCounts),
    /// Offers the CDN exit route (`true`), or takes it away.
    Cdn(bool),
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

/// Runs a command on the agent and returns the line to print. Quit is the caller's.
///
/// # Errors
/// [`AgentError::NoProfile`] for a command that needs an imported profile.
pub fn apply(agent: &FakeAgent, command: Command) -> Result<String, AgentError> {
    match command {
        Command::Enter(phase) => agent.enter(phase)?,
        Command::Fail(fault) => agent.set_fault(fault),
        Command::Reset => agent.reset(),
        Command::Rules(rules) => agent.set_rules(rules),
        Command::Cdn(offered) => agent.set_cdn(offered)?,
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
        assert_eq!("exit".parse(), Ok(Command::Quit));
    }

    #[test]
    fn test_command_parse_refuses_unknown_input() {
        assert!("rules three 2".parse::<Command>().is_err());
        assert!("cdn maybe".parse::<Command>().is_err());
        assert!("connect".parse::<Command>().is_err());
    }
}

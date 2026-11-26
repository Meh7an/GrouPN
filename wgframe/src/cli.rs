//! The Go wgframe's command line: `client -udp A -tcp B` and `server -tcp A -udp B`.
//!
//! Flags follow Go's `flag` package: `-name value`, `-name=value`, and the same with `--`.
//! Parsing stops at `--` or at the first argument that is not a flag. Unlike Go, which falls
//! back to an empty address, both flags are required.

pub(crate) const USAGE: &str =
    "usage: wgframe client -udp ADDR -tcp ADDR\n       wgframe server -tcp ADDR -udp ADDR";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Run(Mode),
    Help,
}

/// Which side to run, with its two addresses as given.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Client { udp: String, tcp: String },
    Server { tcp: String, udp: String },
}

/// A command line that does not match [`USAGE`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UsageError {
    #[error("missing mode: client or server")]
    MissingMode,
    #[error("mode must be client or server, not {0:?}")]
    UnknownMode(String),
    #[error("flag provided but not defined: {0}")]
    UnknownFlag(String),
    #[error("flag needs an argument: -{0}")]
    MissingValue(&'static str),
    #[error("missing -{0} ADDR")]
    MissingFlag(&'static str),
}

/// Parses the arguments after the program name.
///
/// # Errors
/// Returns the first [`UsageError`] found.
pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, UsageError> {
    let mut args = args.into_iter();
    let mode = args.next().ok_or(UsageError::MissingMode)?;
    if is_help(&mode) {
        return Ok(Command::Help);
    }
    let mut udp = None;
    let mut tcp = None;
    while let Some(arg) = args.next() {
        let Some(flag) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            break;
        };
        if flag.is_empty() {
            break;
        }
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (flag, None),
        };
        let (name, slot) = match name {
            "udp" => ("udp", &mut udp),
            "tcp" => ("tcp", &mut tcp),
            _ if is_help(&arg) => return Ok(Command::Help),
            _ => return Err(UsageError::UnknownFlag(arg)),
        };
        let value = match inline {
            Some(value) => value,
            None => args.next().ok_or(UsageError::MissingValue(name))?,
        };
        *slot = Some(value);
    }
    let side: fn(String, String) -> Mode = match mode.as_str() {
        "client" => |udp, tcp| Mode::Client { udp, tcp },
        "server" => |udp, tcp| Mode::Server { tcp, udp },
        _ => return Err(UsageError::UnknownMode(mode)),
    };
    let udp = udp.ok_or(UsageError::MissingFlag("udp"))?;
    let tcp = tcp.ok_or(UsageError::MissingFlag("tcp"))?;
    Ok(Command::Run(side(udp, tcp)))
}

fn is_help(arg: &str) -> bool {
    matches!(arg, "-h" | "-help" | "--h" | "--help")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> Result<Command, UsageError> {
        parse(line.split_whitespace().map(str::to_owned))
    }

    fn client(udp: &str, tcp: &str) -> Command {
        Command::Run(Mode::Client {
            udp: udp.to_owned(),
            tcp: tcp.to_owned(),
        })
    }

    fn server(tcp: &str, udp: &str) -> Command {
        Command::Run(Mode::Server {
            tcp: tcp.to_owned(),
            udp: udp.to_owned(),
        })
    }

    #[test]
    fn test_parse_unit_file_lines_match_the_go_tool() {
        assert_eq!(
            parse_line("client -udp 127.0.0.1:51821 -tcp 127.0.0.1:7000"),
            Ok(client("127.0.0.1:51821", "127.0.0.1:7000"))
        );
        assert_eq!(
            parse_line("server -tcp 127.0.0.1:7001 -udp 127.0.0.1:51820"),
            Ok(server("127.0.0.1:7001", "127.0.0.1:51820"))
        );
    }

    #[test]
    fn test_parse_flag_spellings_are_equivalent() {
        let expected = Ok(client("a:1", "b:2"));
        for line in [
            "client -udp a:1 -tcp b:2",
            "client -udp=a:1 -tcp=b:2",
            "client --udp a:1 --tcp=b:2",
            "client -tcp b:2 -udp a:1",
            "client -udp x:9 -udp a:1 -tcp b:2",
        ] {
            assert_eq!(parse_line(line), expected, "{line}");
        }
    }

    #[test]
    fn test_parse_stops_at_first_non_flag_like_go() {
        assert_eq!(
            parse_line("client -udp a:1 extra -tcp b:2"),
            Err(UsageError::MissingFlag("tcp"))
        );
        assert_eq!(
            parse_line("client -udp a:1 -- -tcp b:2"),
            Err(UsageError::MissingFlag("tcp"))
        );
    }

    #[test]
    fn test_parse_help_anywhere_asks_for_help() {
        for line in ["-h", "--help", "client -h", "server -udp a:1 -help"] {
            assert_eq!(parse_line(line), Ok(Command::Help), "{line}");
        }
    }

    #[test]
    fn test_parse_bad_lines_report_the_problem() {
        assert_eq!(parse_line(""), Err(UsageError::MissingMode));
        for line in ["relay -udp a:1 -tcp b:2", "relay"] {
            assert_eq!(
                parse_line(line),
                Err(UsageError::UnknownMode("relay".to_owned())),
                "{line}"
            );
        }
        assert_eq!(
            parse_line("client -udp a:1 -port 9"),
            Err(UsageError::UnknownFlag("-port".to_owned()))
        );
        assert_eq!(
            parse_line("client -tcp b:2 -udp"),
            Err(UsageError::MissingValue("udp"))
        );
        assert_eq!(
            parse_line("server -tcp b:2"),
            Err(UsageError::MissingFlag("udp"))
        );
    }
}

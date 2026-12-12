//! What the agent and the keeper say over the keeper's pipe: one request line, one reply line.
//!
//! ```text
//! hello 1              hello 1
//! make wireguard       made new 1234
//! claim router         claimed 5678        or   claimed none
//! keep wireguard       kept yes            or   kept no
//! remove router        removed
//!                      failed <why>
//! ```
//!
//! The numbers after `made` and `claimed` are the adapter's LUID, so the agent can check that
//! the adapter it opened by name is the keeper's.

use std::fmt;

/// The protocol this build speaks. An agent whose keeper answers another goes without it.
pub const VERSION: u32 = 1;

/// The adapters the keeper holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Adapter {
    /// The WireGuardNT adapter that carries the overlay.
    WireGuard,
    /// The Wintun adapter that is the router's TUN.
    Router,
}

impl Adapter {
    pub const ALL: [Self; 2] = [Self::WireGuard, Self::Router];

    /// The adapter's name, which is also its tunnel type. Never `wg0`: the old app's tunnel has
    /// that name.
    pub fn name(self) -> &'static str {
        match self {
            Self::WireGuard => "GrouPN",
            Self::Router => "GrouPN Router",
        }
    }

    /// Fixed, so Windows treats each run as the same network and finds the same adapter.
    pub fn guid(self) -> u128 {
        match self {
            Self::WireGuard => 0x5f2b_9c10_7e34_4d86_a10b_3c95_d847_e26f,
            Self::Router => 0x8d0f_31b6_42c7_4e5a_b9d1_6e73_05ac_28f4,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::WireGuard => "wireguard",
            Self::Router => "router",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|adapter| adapter.word() == word)
    }
}

/// A request from the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Request {
    /// The protocol the agent speaks; the first request on a connection.
    Hello { version: u32 },
    /// Creates the adapter, or hands over the one held.
    Make(Adapter),
    /// Takes over the adapter a hand-over left, if there is one.
    Claim(Adapter),
    /// Keeps the adapter after this connection closes, for the next agent to claim.
    Keep(Adapter),
    /// Removes the adapter; one that is not there is no error.
    Remove(Adapter),
}

/// The keeper's answer to one request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reply {
    Hello {
        version: u32,
    },
    /// `fresh` when the keeper created it for this request.
    Made {
        fresh: bool,
        luid: u64,
    },
    /// The LUID of the adapter claimed; `None` when nothing was left.
    Claimed(Option<u64>),
    /// Whether the adapter was held, and so is kept.
    Kept(bool),
    Removed,
    Failed(String),
}

impl Request {
    /// Reads one request line, without its line end.
    pub fn parse(line: &str) -> Option<Self> {
        let (verb, rest) = line.split_once(' ')?;
        if verb == "hello" {
            return rest.parse().ok().map(|version| Self::Hello { version });
        }
        let adapter = Adapter::parse(rest)?;
        match verb {
            "make" => Some(Self::Make(adapter)),
            "claim" => Some(Self::Claim(adapter)),
            "keep" => Some(Self::Keep(adapter)),
            "remove" => Some(Self::Remove(adapter)),
            _ => None,
        }
    }
}

impl fmt::Display for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version } => write!(f, "hello {version}"),
            Self::Make(adapter) => write!(f, "make {}", adapter.word()),
            Self::Claim(adapter) => write!(f, "claim {}", adapter.word()),
            Self::Keep(adapter) => write!(f, "keep {}", adapter.word()),
            Self::Remove(adapter) => write!(f, "remove {}", adapter.word()),
        }
    }
}

impl Reply {
    /// Reads one reply line, without its line end.
    pub fn parse(line: &str) -> Option<Self> {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match verb {
            "hello" => rest.parse().ok().map(|version| Self::Hello { version }),
            "made" => {
                let (age, luid) = rest.split_once(' ')?;
                let fresh = match age {
                    "new" => true,
                    "held" => false,
                    _ => return None,
                };
                Some(Self::Made {
                    fresh,
                    luid: luid.parse().ok()?,
                })
            }
            "claimed" if rest == "none" => Some(Self::Claimed(None)),
            "claimed" => rest.parse().ok().map(|luid| Self::Claimed(Some(luid))),
            "kept" => match rest {
                "yes" => Some(Self::Kept(true)),
                "no" => Some(Self::Kept(false)),
                _ => None,
            },
            "removed" if rest.is_empty() => Some(Self::Removed),
            "failed" => Some(Self::Failed(rest.to_owned())),
            _ => None,
        }
    }
}

impl fmt::Display for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version } => write!(f, "hello {version}"),
            Self::Made { fresh, luid } => {
                write!(f, "made {} {luid}", if *fresh { "new" } else { "held" })
            }
            Self::Claimed(Some(luid)) => write!(f, "claimed {luid}"),
            Self::Claimed(None) => f.write_str("claimed none"),
            Self::Kept(kept) => write!(f, "kept {}", if *kept { "yes" } else { "no" }),
            Self::Removed => f.write_str("removed"),
            // A line end inside would split the reply in two.
            Self::Failed(why) => write!(f, "failed {}", why.replace(['\r', '\n'], " ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_requests_read_back_what_they_write() {
        let requests = [
            Request::Hello { version: VERSION },
            Request::Make(Adapter::WireGuard),
            Request::Claim(Adapter::Router),
            Request::Keep(Adapter::Router),
            Request::Remove(Adapter::WireGuard),
        ];
        for request in requests {
            assert_eq!(Request::parse(&request.to_string()), Some(request));
        }
    }

    #[test]
    fn test_replies_read_back_what_they_write() {
        let replies = [
            Reply::Hello { version: VERSION },
            Reply::Made {
                fresh: true,
                luid: 1_689_399_632_478_208,
            },
            Reply::Made {
                fresh: false,
                luid: 7,
            },
            Reply::Claimed(Some(42)),
            Reply::Claimed(None),
            Reply::Kept(true),
            Reply::Kept(false),
            Reply::Removed,
            Reply::Failed("making the adapter failed".to_owned()),
        ];
        for reply in replies {
            assert_eq!(Reply::parse(&reply.to_string()), Some(reply.clone()));
        }
    }

    #[test]
    fn test_unknown_or_malformed_lines_are_refused() {
        for line in [
            "",
            "make",
            "make tap",
            "hello x",
            "drop router",
            "make  wireguard",
        ] {
            assert_eq!(Request::parse(line), None, "{line:?}");
        }
        for line in [
            "made new",
            "made old 3",
            "claimed x",
            "kept maybe",
            "removed now",
        ] {
            assert_eq!(Reply::parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn test_a_failure_stays_on_one_line() {
        let line = Reply::Failed("one\r\ntwo".to_owned()).to_string();
        assert_eq!(line, "failed one  two");
    }

    #[test]
    fn test_adapters_keep_the_agent_names_and_guids() {
        assert_eq!(Adapter::WireGuard.name(), "GrouPN");
        assert_eq!(Adapter::Router.name(), "GrouPN Router");
        assert_ne!(Adapter::WireGuard.guid(), Adapter::Router.guid());
    }
}

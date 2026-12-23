//! The states the fake agent starts in, chosen with `--scenario`.

use std::{fmt, str::FromStr};

use contract::BundleSummary;
use shared::RuleLists;

use crate::{ParseError, bundle, health::HealthMode};

/// The bundle the scenarios with a profile start from: the laptop-07 fixture.
const SAMPLE_BUNDLE: &[u8] = include_bytes!("../fixtures/laptop-07.groupn");

/// The rules the design's mockups show, as a rules file: "3 always via VPN, 2 never via VPN".
const SAMPLE_RULES: &str = "[always]\nexample.com\n=intranet.example.org\n203.0.113.0/24\n\
                            [never]\nmedia.example.com\n198.51.100.7\n";

/// Which state the fake agent starts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// No profile yet, so the app shows first run.
    FirstRun,
    /// laptop-07 imported and off, with no rules.
    Ready,
    /// laptop-07 off with 3 always and 2 never rules: "Off, 3 rules active".
    Rules,
    /// laptop-07 connected in Full, with the sample rules.
    Connected,
    /// Connected, then dropping and coming back in a loop: reconnecting, back, down, back.
    Flaky,
    /// Connected in Full while wgframe keeps stopping: a crash loop.
    CrashLoop,
    /// Reconnecting in Full because the stream sends and gets nothing back.
    StaleStream,
    /// laptop-07 off with the sample rules and the services it keeps while off: "Off, 1 service
    /// kept". Its status counts the kept services; the other scenarios leave the count at zero.
    Kept,
    /// The design's three hubs, with the sample rules: home selected and connected in Full,
    /// office connected with a rule through it, and lab off with a rule through it. lab has
    /// home's overlay, so it cannot connect beside it.
    Hubs,
}

impl Scenario {
    /// Every scenario, in the order `--help` lists them.
    pub const ALL: [Self; 9] = [
        Self::FirstRun,
        Self::Ready,
        Self::Rules,
        Self::Connected,
        Self::Flaky,
        Self::CrashLoop,
        Self::StaleStream,
        Self::Kept,
        Self::Hubs,
    ];

    /// The name `--scenario` takes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FirstRun => "first-run",
            Self::Ready => "ready",
            Self::Rules => "rules",
            Self::Connected => "connected",
            Self::Flaky => "flaky",
            Self::CrashLoop => "crash-loop",
            Self::StaleStream => "stale-stream",
            Self::Kept => "kept",
            Self::Hubs => "hubs",
        }
    }

    /// Whether the device starts with the design's sample hubs beside its first.
    pub const fn holds_several_hubs(self) -> bool {
        matches!(self, Self::Hubs)
    }

    /// Whether the status counts the services kept by pin.
    pub const fn counts_services_kept(self) -> bool {
        matches!(self, Self::Kept)
    }

    /// The device imported at the start; `None` for first run.
    pub fn device(self) -> Option<BundleSummary> {
        match self {
            Self::FirstRun => None,
            _ => Some(sample_device()),
        }
    }

    /// The rules at the start.
    pub fn rules(self) -> RuleLists {
        let mut rules = RuleLists::new();
        if !matches!(self, Self::FirstRun | Self::Ready) {
            rules.import(SAMPLE_RULES.as_bytes());
        }
        rules
    }

    /// Whether the tunnel is up at the start.
    pub const fn starts_connected(self) -> bool {
        matches!(
            self,
            Self::Connected | Self::Flaky | Self::CrashLoop | Self::Hubs
        )
    }

    /// The health reported at the start.
    pub const fn health(self) -> HealthMode {
        match self {
            Self::CrashLoop => HealthMode::CrashLoop,
            Self::StaleStream => HealthMode::StaleStream,
            _ => HealthMode::Healthy,
        }
    }

    /// Whether the tunnel keeps dropping and coming back while connected.
    pub const fn is_flaky(self) -> bool {
        matches!(self, Self::Flaky)
    }
}

impl fmt::Display for Scenario {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Scenario {
    type Err = ParseError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|scenario| scenario.as_str() == name)
            .ok_or_else(|| ParseError::new(format!("unknown scenario {name:?}")))
    }
}

/// The laptop-07 node at 10.66.0.21 with the REALITY exit route.
pub fn sample_device() -> BundleSummary {
    // The fixture is checked in and read by this crate's tests, so it always parses.
    bundle::read(SAMPLE_BUNDLE).expect("the laptop-07 fixture is a node bundle")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scenario_names_round_trip() {
        for scenario in Scenario::ALL {
            assert_eq!(scenario.as_str().parse::<Scenario>(), Ok(scenario));
        }
        assert!("offline".parse::<Scenario>().is_err());
    }

    #[test]
    fn test_scenario_first_run_has_no_device() {
        assert_eq!(Scenario::FirstRun.device(), None);
        assert_eq!(
            Scenario::Ready.device().unwrap().peer.name().as_str(),
            "laptop-07"
        );
    }
}

//! Where each kind of traffic goes in a state, as the status stream reports it.

use shared::{ConnectionState, RouteState, Routes, RuleCounts, Selection};

/// The route lines for `connection`. `selection` is the one the next connect uses while off;
/// `exit_up` says whether every exit the *always* rules use carries traffic, which matters while
/// off with *always* rules, since [`ConnectionState::Off`] has no down state of its own.
///
/// Internet traffic in `internet` and `full` waits while REALITY is down (Locked Decisions,
/// 2026-12-02), and *always* entries fail open (decision 9).
pub fn routes(
    connection: ConnectionState,
    selection: Option<Selection>,
    rules: RuleCounts,
    exit_up: bool,
) -> Routes {
    use RouteState::{Bypassed, Direct, Through, Unreachable, Waiting};

    let Some(profile) = connection.selection().or(selection).map(|s| s.profile) else {
        return Routes::default();
    };
    let overlay = profile.uses_overlay();
    let internet = profile.uses_internet();
    let (lan, internet, always) = match connection {
        ConnectionState::Off => (None, Direct, if exit_up { Through } else { Bypassed }),
        ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => (
            overlay.then_some(Waiting),
            if internet { Waiting } else { Direct },
            Waiting,
        ),
        ConnectionState::Connected { .. } => (
            overlay.then_some(Through),
            if internet { Through } else { Direct },
            Through,
        ),
        ConnectionState::Down { .. } => (
            overlay.then_some(Unreachable),
            if internet { Waiting } else { Direct },
            Bypassed,
        ),
    };
    let connected = !matches!(connection, ConnectionState::Off);
    Routes {
        lan,
        internet: Some(internet),
        always: (rules.always > 0).then_some(always),
        never: (rules.never > 0 && connected).then_some(Direct),
    }
}

#[cfg(test)]
mod tests {
    use shared::{Exit, Profile, Timestamp};

    use super::*;

    const RULES: RuleCounts = RuleCounts {
        always: 2,
        never: 1,
    };

    fn selection(profile: Profile) -> Selection {
        Selection {
            profile,
            exit: Exit::Reality,
        }
    }

    #[test]
    fn test_routes_off_with_rules_shows_always_through_or_bypassed() {
        let off = ConnectionState::Off;
        let up = routes(off, Some(selection(Profile::Full)), RULES, true);
        assert_eq!(up.always, Some(RouteState::Through));
        assert_eq!(up.internet, Some(RouteState::Direct));
        assert_eq!(up.never, None);
        assert_eq!(up.lan, None);
        let down = routes(off, Some(selection(Profile::Full)), RULES, false);
        assert_eq!(down.always, Some(RouteState::Bypassed));
    }

    #[test]
    fn test_routes_down_waits_for_the_internet_and_bypasses_always() {
        let down = ConnectionState::Down {
            selection: selection(Profile::Full),
            since: Timestamp::from_unix_seconds(1),
        };
        let lines = routes(down, None, RULES, false);
        assert_eq!(lines.internet, Some(RouteState::Waiting));
        assert_eq!(lines.always, Some(RouteState::Bypassed));
        assert_eq!(lines.lan, Some(RouteState::Unreachable));
        assert_eq!(lines.never, Some(RouteState::Direct));
    }

    #[test]
    fn test_routes_lan_keeps_the_internet_direct() {
        let connected = ConnectionState::Connected {
            selection: selection(Profile::Lan),
            since: Timestamp::from_unix_seconds(1),
        };
        let lines = routes(connected, None, RuleCounts::default(), true);
        assert_eq!(lines.lan, Some(RouteState::Through));
        assert_eq!(lines.internet, Some(RouteState::Direct));
        assert_eq!(lines.always, None);
        assert_eq!(lines.never, None);
    }

    #[test]
    fn test_routes_without_a_profile_are_empty() {
        assert_eq!(
            routes(ConnectionState::Off, None, RULES, false),
            Routes::default()
        );
    }
}

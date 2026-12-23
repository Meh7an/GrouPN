//! The wording of a service's access level, as the Windows and macOS apps' `LevelText`. A level
//! is never named by a profile's name alone, which already means something else on Status.

use contract::ServiceView;
use shared::AccessLevel;

use crate::strings;

/// The levels in order: the dialog's choices and the menu's after the default.
pub const LEVELS: [AccessLevel; 3] = [AccessLevel::Lan, AccessLevel::Internet, AccessLevel::Full];

/// A service row's level menu: the announced default, or one of this device's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelChoice {
    Default,
    Level(AccessLevel),
}

impl LevelChoice {
    /// The menu's choices, the default first.
    pub const ALL: [Self; 4] = [
        Self::Default,
        Self::Level(AccessLevel::Lan),
        Self::Level(AccessLevel::Internet),
        Self::Level(AccessLevel::Full),
    ];

    /// The level a choice sets; `None` clears this device's own.
    pub fn level(self) -> Option<AccessLevel> {
        match self {
            Self::Default => None,
            Self::Level(level) => Some(level),
        }
    }

    /// The choice's name in the row menu's radio action.
    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Level(level) => level.as_str(),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }
}

/// "Follows the Profile", as a menu item.
pub fn choice(level: AccessLevel) -> String {
    match level {
        AccessLevel::Lan => strings::LEVEL_LAN.to_owned(),
        AccessLevel::Internet => strings::LEVEL_INTERNET.to_owned(),
        AccessLevel::Full => strings::level_full(),
    }
}

/// The announcing device's choice, for its own dialog: "Follows their profile".
pub fn peer_choice(level: AccessLevel) -> String {
    match level {
        AccessLevel::Lan => strings::LEVEL_PEER_LAN.to_owned(),
        AccessLevel::Internet => strings::LEVEL_PEER_INTERNET.to_owned(),
        AccessLevel::Full => strings::level_peer_full(),
    }
}

/// The level mid-sentence: "follows the profile".
pub fn word(level: AccessLevel) -> String {
    match level {
        AccessLevel::Lan => strings::LEVEL_WORD_LAN.to_owned(),
        AccessLevel::Internet => strings::LEVEL_WORD_INTERNET.to_owned(),
        AccessLevel::Full => strings::level_word_full(),
    }
}

/// "Access: follows the profile", with "· set by you" for this device's own level, or the hub it
/// counts for where there are several: `hub` is the selected one then.
pub fn access_line(view: &ServiceView, hub: Option<&str>) -> String {
    let line = strings::access_line(&word(view.effective_level()));
    match (view.local_level, hub) {
        (None, _) => line,
        (Some(_), Some(hub)) if view.local_level_for_profile => {
            strings::access_only_while_selected(&line, hub)
        }
        (Some(_), _) => strings::access_line_set_by_you(&line),
    }
}

/// The menu's first choice: "desk-01's Choice: Follows the Profile".
pub fn default_choice(view: &ServiceView) -> String {
    strings::level_default_choice(view.entry.peer.as_str(), &choice(view.announced_level()))
}

/// The menu's checked choice: the default unless this device set its own.
pub fn choice_of(view: &ServiceView) -> LevelChoice {
    view.local_level
        .map_or(LevelChoice::Default, LevelChoice::Level)
}

/// Whether a service at `level` is reachable now from the saved list: in the Internet profile
/// from Internet up, while off only at Full.
pub fn reaches(level: AccessLevel, off: bool) -> bool {
    if off {
        level == AccessLevel::Full
    } else {
        level != AccessLevel::Lan
    }
}

#[cfg(test)]
mod tests {
    use shared::{Reachability, ServiceEntry, ServiceSpec};

    use super::*;

    fn view(level: AccessLevel, local: Option<AccessLevel>) -> ServiceView {
        ServiceView {
            entry: ServiceEntry {
                peer: "desk-01".parse().unwrap(),
                service: ServiceSpec {
                    name: "Remote desktop".parse().unwrap(),
                    protocol: shared::Protocol::Tcp,
                    port: 3389.try_into().unwrap(),
                    level,
                },
                reachability: Reachability::NotChecked,
            },
            local_level: local,
            local_level_for_profile: false,
        }
    }

    #[test]
    fn test_access_line_names_the_effective_level_and_an_override() {
        assert_eq!(
            access_line(&view(AccessLevel::Lan, None), None),
            "Access: follows the profile"
        );
        assert_eq!(
            access_line(&view(AccessLevel::Lan, Some(AccessLevel::Full)), None),
            "Access: always, even while GrouPN is off · set by you"
        );
    }

    #[test]
    fn test_access_line_names_the_hub_a_level_is_for() {
        let mut service = view(AccessLevel::Lan, Some(AccessLevel::Internet));
        assert!(access_line(&service, Some("home")).ends_with(" · set by you"));

        service.local_level_for_profile = true;
        assert!(access_line(&service, Some("home")).ends_with(" · only while home is selected"));
        assert!(
            access_line(&service, None).ends_with(" · set by you"),
            "with one hub there is no other to tell it from"
        );
    }

    #[test]
    fn test_the_default_choice_names_the_peer_and_its_level() {
        let service = view(AccessLevel::Internet, Some(AccessLevel::Lan));

        assert_eq!(
            default_choice(&service),
            "desk-01's Choice: Also in the Internet Profile"
        );
        assert_eq!(choice_of(&service), LevelChoice::Level(AccessLevel::Lan));
        assert_eq!(
            choice_of(&view(AccessLevel::Full, None)),
            LevelChoice::Default
        );
    }

    #[test]
    fn test_choices_round_trip_through_their_keys() {
        for choice in LevelChoice::ALL {
            assert_eq!(LevelChoice::from_key(choice.key()), Some(choice));
        }
        assert_eq!(LevelChoice::Default.level(), None);
    }

    #[test]
    fn test_reach_from_the_saved_list() {
        assert!(!reaches(AccessLevel::Lan, false));
        assert!(reaches(AccessLevel::Internet, false));
        assert!(reaches(AccessLevel::Full, false));
        assert!(!reaches(AccessLevel::Internet, true));
        assert!(reaches(AccessLevel::Full, true));
    }
}

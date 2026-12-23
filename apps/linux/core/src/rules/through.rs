//! The Through field of the rule forms: the hub an *always* rule goes through.

use shared::{ProfileId, ProfileStatus};

use crate::{
    hubs::{RuleHub, rule_hub},
    strings,
};

/// One hub the field offers; the first is whichever hub is selected.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ThroughOption {
    hub: Option<ProfileId>,
    label: String,
    note: Option<String>,
}

/// The field's options and the one picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    options: Vec<ThroughOption>,
    first: usize,
    chosen: usize,
}

impl Through {
    /// The field for a rule that names `via`, on a device with `hubs`; `None` where there is
    /// nothing to pick: one hub, and a rule that names none. A hub the rule names that is gone
    /// stays an option, so that opening the form changes nothing.
    pub(super) fn new(hubs: &[ProfileStatus], via: Option<ProfileId>) -> Option<Self> {
        if hubs.len() < 2 && via.is_none() {
            return None;
        }
        let selected = hubs.iter().find(|hub| hub.selected);
        let mut options = vec![ThroughOption {
            hub: None,
            label: selected
                .map(|hub| strings::through_selected(hub.name.as_str()))
                .unwrap_or_default(),
            note: None,
        }];
        options.extend(hubs.iter().map(|hub| {
            let name = hub.name.as_str();
            let is_off = hub.connection == shared::ConnectionState::Off;
            ThroughOption {
                hub: Some(hub.id),
                label: if is_off {
                    strings::through_off(name)
                } else {
                    name.to_owned()
                },
                note: Some(if is_off {
                    strings::through_note_off(name)
                } else {
                    strings::through_note(name)
                }),
            }
        }));
        if let Some(gone) = via.filter(|via| rule_hub(hubs, *via) == RuleHub::Removed) {
            options.push(ThroughOption {
                hub: Some(gone),
                label: strings::RULE_REMOVED_HUB.to_owned(),
                note: Some(strings::RULE_REMOVED_HUB_NOTE.to_owned()),
            });
        }
        let first = options
            .iter()
            .position(|option| option.hub == via)
            .unwrap_or_default();
        Some(Self {
            options,
            first,
            chosen: first,
        })
    }

    /// The options, in order: "Selected hub (home now)", "home", "office", "lab (off)".
    pub fn labels(&self) -> Vec<&str> {
        self.options
            .iter()
            .map(|option| option.label.as_str())
            .collect()
    }

    pub fn chosen(&self) -> usize {
        self.chosen
    }

    pub fn choose(&mut self, index: usize) {
        if index < self.options.len() {
            self.chosen = index;
        }
    }

    /// What the pick means when its hub is off or stops answering.
    pub fn note(&self) -> Option<&str> {
        self.options
            .get(self.chosen)
            .and_then(|option| option.note.as_deref())
    }

    /// What the change sends: the hub's id, an empty text for the selected hub, or `None` to
    /// leave the rule's hub as it is.
    pub(crate) fn value(&self) -> Option<String> {
        if self.chosen == self.first {
            return None;
        }
        let option = self.options.get(self.chosen)?;
        Some(option.hub.map(|hub| hub.to_text()).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hubs::tests::{id, three};

    #[test]
    fn test_field_offers_the_selected_hub_then_each_hub() {
        let mut through = Through::new(&three(), None).unwrap();

        assert_eq!(
            through.labels(),
            ["Selected hub (home now)", "home", "office", "lab (off)"]
        );
        assert_eq!(through.note(), None);
        assert_eq!(through.value(), None);

        through.choose(2);
        assert_eq!(
            through.note(),
            Some("If office can't be reached, GrouPN skips this rule.")
        );
        assert_eq!(through.value(), Some(id(1).to_text()));
        through.choose(3);
        assert_eq!(
            through.note(),
            Some("lab is off. GrouPN still uses it for this rule, without joining its LAN.")
        );
    }

    #[test]
    fn test_field_is_left_out_with_one_hub() {
        assert_eq!(Through::new(&three()[..1], None), None);
        assert_eq!(Through::new(&[], None), None);
    }

    #[test]
    fn test_field_keeps_a_removed_hub_until_another_is_picked() {
        let mut through = Through::new(&three()[..1], Some(id(5))).unwrap();

        assert_eq!(
            through.labels(),
            ["Selected hub (home now)", "home", "A removed hub"]
        );
        assert_eq!(through.chosen(), 2);
        assert_eq!(through.value(), None, "saving changes nothing");

        through.choose(0);
        assert_eq!(through.value(), Some(String::new()));
        through.choose(9);
        assert_eq!(through.chosen(), 0);
    }
}

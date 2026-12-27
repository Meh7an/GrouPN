//! Windows' DNS suffix search list with the zone of the peers' names first, so that a bare name is
//! looked up there before the suffix of the network the device is on.
//!
//! No setting of the TUN's adapter does that (measured on Windows 11): its own suffix counts only
//! when it has a DNS server, and Windows then asks the physical network as well. The list is for
//! all of Windows and takes the place of the adapters' suffixes, so those go into it too. What was
//! there before is kept in a [`Record`], to be put back.

/// What Windows takes a list to be at most, in characters.
const MAX_LIST: usize = 1024;

/// The list this agent set, and the user's own that was there before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Empty for none: Windows then goes by the adapters' suffixes.
    pub users: String,
    pub set: String,
}

impl Record {
    /// Reads what [`Record::to_text`] wrote.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        Some(Self {
            users: lines.next()?.to_owned(),
            set: lines.next()?.to_owned(),
        })
    }

    /// The record as its file holds it: the user's list and the one set, a line each.
    pub fn to_text(&self) -> String {
        format!("{}\n{}\n", self.users, self.set)
    }
}

/// The list with `zone` first, then the user's own list, or without one the `suffixes` Windows
/// goes by.
pub fn with_zone(zone: &str, users: &str, suffixes: &[String]) -> String {
    let own: Vec<&str> = entries(users).collect();
    let rest = if own.is_empty() {
        suffixes.iter().map(String::as_str).collect()
    } else {
        own
    };
    let mut list = zone.to_owned();
    let mut taken = vec![zone];
    for suffix in rest {
        let is_new = !taken.iter().any(|known| known.eq_ignore_ascii_case(suffix));
        if is_new && !suffix.is_empty() && list.len() + 1 + suffix.len() <= MAX_LIST {
            list.push(',');
            list.push_str(suffix);
            taken.push(suffix);
        }
    }
    list
}

/// The user's list, when the list is `current` and this agent left `record`. One that was changed
/// since is the user's, but for `zone`.
pub fn users_list(zone: &str, current: &str, record: Option<&Record>) -> String {
    match record {
        Some(record) if record.set == current => record.users.clone(),
        _ => entries(current)
            .filter(|entry| !entry.eq_ignore_ascii_case(zone))
            .collect::<Vec<_>>()
            .join(","),
    }
}

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split([',', ' '])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZONE: &str = "groupn.internal";

    fn suffixes(texts: &[&str]) -> Vec<String> {
        texts.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn test_with_zone_keeps_the_adapters_suffixes_behind_it_once_each() {
        let adapters = suffixes(&["corp.example", "lan", "", "LAN"]);

        assert_eq!(
            with_zone(ZONE, "", &adapters),
            "groupn.internal,corp.example,lan"
        );
        assert_eq!(with_zone(ZONE, "", &[]), "groupn.internal");
    }

    #[test]
    fn test_with_zone_goes_by_the_users_own_list_when_there_is_one() {
        let list = with_zone(ZONE, "a.example, b.example", &suffixes(&["lan"]));

        assert_eq!(list, "groupn.internal,a.example,b.example");
    }

    #[test]
    fn test_with_zone_stays_within_what_windows_takes() {
        let long = suffixes(&[&"a".repeat(600), &"b".repeat(600), "lan"]);

        let list = with_zone(ZONE, "", &long);

        assert!(list.len() <= MAX_LIST);
        assert!(!list.contains('b') && list.ends_with(",lan"));
    }

    #[test]
    fn test_users_list_is_what_was_there_before() {
        for users in ["", "a.example,b.example"] {
            let record = Record {
                users: users.to_owned(),
                set: with_zone(ZONE, users, &suffixes(&["lan"])),
            };
            let read = Record::parse(&record.to_text()).unwrap();

            assert_eq!(read, record);
            assert_eq!(users_list(ZONE, &record.set, Some(&read)), users);
        }
        assert_eq!(Record::parse(""), None);
    }

    #[test]
    fn test_users_list_changed_meanwhile_loses_only_the_zone() {
        let record = Record {
            users: String::new(),
            set: "groupn.internal,lan".to_owned(),
        };

        let changed = "groupn.internal,lan,new.example";
        assert_eq!(users_list(ZONE, changed, Some(&record)), "lan,new.example");
        assert_eq!(
            users_list(ZONE, "own.example", Some(&record)),
            "own.example"
        );
        assert_eq!(users_list(ZONE, "own.example", None), "own.example");
        assert_eq!(users_list(ZONE, "", None), "");
    }
}

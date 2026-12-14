//! The nftables ruleset that marks a cgroup's packets, as text for `nft -f -`.

use shared::RuleListKind;

use super::{LISTS, cgroup_name, mark};

/// The table that holds every rule of the agent's.
pub const TABLE: &str = "groupn_apps";

/// The ruleset that leaves the table holding the marks of `lists` and nothing else.
///
/// It is one transaction: the table is declared (made when missing), deleted and made anew, so
/// no packet ever sees a moment without its rule. M0.3 measured that deleting the table in one
/// call and adding it in another reset a live stream of a *never* application, which this does
/// not. The cgroups must exist when it loads, since a rule holds its cgroup's id from then on:
/// load it again after a cgroup is made again.
///
/// A *never* packet that leaves another link than the TUN takes that link's address, since its
/// socket picked the TUN's by the routes that had no mark. An *always* packet that enters the TUN
/// takes the TUN's address for the same reason the other way round: the socket picked the
/// physical one, which the router does not serve and the reply could not reach under strict
/// reverse-path filtering.
pub fn ruleset(lists: &[RuleListKind], tun: &str) -> String {
    let mut text = format!("table inet {TABLE}\ndelete table inet {TABLE}\n");
    let wanted: Vec<RuleListKind> = LISTS
        .into_iter()
        .filter(|list| lists.contains(list))
        .collect();
    if wanted.is_empty() {
        return text;
    }
    text.push_str(&format!("table inet {TABLE} {{\n"));
    text.push_str("    chain out {\n");
    text.push_str("        type route hook output priority mangle; policy accept;\n");
    for &list in &wanted {
        text.push_str(&format!(
            "        socket cgroupv2 level 1 \"{}\" meta mark set 0x{:08x}\n",
            cgroup_name(list),
            mark(list)
        ));
    }
    text.push_str("    }\n");
    text.push_str("    chain post {\n");
    text.push_str("        type nat hook postrouting priority srcnat; policy accept;\n");
    for &list in &wanted {
        let interface = match list {
            RuleListKind::Never => format!("!= \"{tun}\""),
            RuleListKind::Always => format!("\"{tun}\""),
        };
        text.push_str(&format!(
            "        meta mark 0x{:08x} oifname {interface} masquerade\n",
            mark(list)
        ));
    }
    text.push_str("    }\n}\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: &str = "\
table inet groupn_apps
delete table inet groupn_apps
table inet groupn_apps {
    chain out {
        type route hook output priority mangle; policy accept;
        socket cgroupv2 level 1 \"groupn-never\" meta mark set 0x0067726e
        socket cgroupv2 level 1 \"groupn-always\" meta mark set 0x0067726f
    }
    chain post {
        type nat hook postrouting priority srcnat; policy accept;
        meta mark 0x0067726e oifname != \"groupn-router\" masquerade
        meta mark 0x0067726f oifname \"groupn-router\" masquerade
    }
}
";

    #[test]
    fn test_ruleset_marks_both_lists_and_masquerades_each_one_by_its_link() {
        let lists = [RuleListKind::Always, RuleListKind::Never];

        assert_eq!(ruleset(&lists, "groupn-router"), BOTH);
    }

    #[test]
    fn test_ruleset_of_one_list_names_only_that_cgroup() {
        let never = ruleset(&[RuleListKind::Never], "groupn-router");
        let always = ruleset(&[RuleListKind::Always], "groupn-router");

        assert!(never.contains("\"groupn-never\"") && !never.contains("groupn-always"));
        assert!(never.contains("oifname != \"groupn-router\" masquerade"));
        assert!(always.contains("\"groupn-always\"") && !always.contains("groupn-never"));
        assert!(always.contains("oifname \"groupn-router\" masquerade"));
        assert_eq!(never.matches("masquerade").count(), 1);
    }

    #[test]
    fn test_ruleset_is_one_transaction_that_declares_then_deletes_then_makes_the_table() {
        let text = ruleset(&[RuleListKind::Never], "groupn-router");
        let lines: Vec<&str> = text.lines().collect();

        assert_eq!(lines[0], "table inet groupn_apps");
        assert_eq!(lines[1], "delete table inet groupn_apps");
        assert_eq!(lines[2], "table inet groupn_apps {");
        assert_eq!(text.matches("delete table").count(), 1);
    }

    #[test]
    fn test_ruleset_of_no_list_only_removes_the_table_and_is_safe_when_it_is_missing() {
        assert_eq!(
            ruleset(&[], "groupn-router"),
            "table inet groupn_apps\ndelete table inet groupn_apps\n"
        );
    }

    #[test]
    fn test_ruleset_names_the_tun_it_is_given() {
        let text = ruleset(&[RuleListKind::Always], "tun7");

        assert!(text.contains("oifname \"tun7\" masquerade"));
        assert!(!text.contains("groupn-router"));
    }

    #[test]
    fn test_ruleset_repeated_lists_are_marked_once() {
        let lists = [RuleListKind::Never, RuleListKind::Never];

        assert_eq!(ruleset(&lists, "t").matches("meta mark set").count(), 1);
    }
}

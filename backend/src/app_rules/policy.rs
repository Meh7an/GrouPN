//! The `ip rule` and `ip route` commands that send a mark where its list's applications go.

use std::net::IpAddr;

use shared::RuleListKind;

use super::{mark, table};

/// Rule priorities: before the main table's (32766), after the local table's (0), so a marked
/// packet to this host's own address is still delivered locally.
const NEVER_SUPPRESS_PRIORITY: u32 = 4750;
const NEVER_PRIORITY: u32 = 4751;
const ALWAYS_PRIORITY: u32 = 4752;
/// The *always* table's default routes: the TUN's, and below it a blackhole that holds while the
/// TUN is not there.
const TUN_METRIC: u32 = 1024;
const BLACKHOLE_METRIC: u32 = 4096;

/// A way out of the machine for one address family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    pub link: String,
    pub gateway: Option<IpAddr>,
}

/// The address families an `ip` command can take.
const FAMILIES: [&str; 2] = ["-4", "-6"];

/// The `ip` commands that make a list's mark take effect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    /// The routes of the list's table; `route replace`, so they can be run again when the
    /// physical path moves.
    pub routes: Vec<Vec<String>>,
    /// The rules, which are added once.
    pub rules: Vec<Vec<String>>,
}

/// The commands for `list`.
///
/// A *never* mark first looks in the main table past its default routes (those of prefix length
/// 1 or less: the TUN's halves and the physical one), so the routes that are more specific still
/// apply: the local network, the pinned services and the FakeIP range, whose flows reach the
/// router. What that finds nothing for goes to the second table, whose default is the physical
/// way out. An *always* mark goes to a table whose default is the TUN, with a blackhole default
/// behind it that fails closed: when the TUN is gone (the agent died, or its TUN was closed) the
/// group's packets are dropped, never sent past the VPN. The IPv6 half is added for both, so no
/// IPv6 flow bypasses the mark: the router rejects what enters the TUN.
pub fn commands(list: RuleListKind, tun: &str, v4: Option<&Via>, v6: Option<&Via>) -> Policy {
    let mut policy = Policy::default();
    let table_number = table(list).to_string();
    let mark_text = format!("0x{:08x}", mark(list));
    for (family, via) in FAMILIES.into_iter().zip([v4, v6]) {
        match list {
            RuleListKind::Never => {
                if let Some(via) = via {
                    policy
                        .routes
                        .push(default_route(family, via, &table_number));
                }
                policy.rules.push(rule(
                    family,
                    &mark_text,
                    &["main", "suppress_prefixlength", "1"],
                    NEVER_SUPPRESS_PRIORITY,
                ));
                policy.rules.push(rule(
                    family,
                    &mark_text,
                    &[table_number.as_str()],
                    NEVER_PRIORITY,
                ));
            }
            RuleListKind::Always => {
                // The blackhole comes first, and the kernel takes the TUN's route out with the
                // link, so a dead agent leaves the blackhole and no flow of the group leaks.
                policy.routes.push(words(&[
                    family,
                    "route",
                    "replace",
                    "blackhole",
                    "default",
                    "metric",
                    &BLACKHOLE_METRIC.to_string(),
                    "table",
                    &table_number,
                ]));
                policy.routes.push(words(&[
                    family,
                    "route",
                    "replace",
                    "default",
                    "dev",
                    tun,
                    "metric",
                    &TUN_METRIC.to_string(),
                    "table",
                    &table_number,
                ]));
                policy.rules.push(rule(
                    family,
                    &mark_text,
                    &[table_number.as_str()],
                    ALWAYS_PRIORITY,
                ));
            }
        }
    }
    policy
}

/// The commands that remove what [`commands`] made for `list`, each of which fails harmlessly
/// when its target is already gone.
pub fn removal(list: RuleListKind) -> Vec<Vec<String>> {
    let priorities: &[u32] = match list {
        RuleListKind::Never => &[NEVER_SUPPRESS_PRIORITY, NEVER_PRIORITY],
        RuleListKind::Always => &[ALWAYS_PRIORITY],
    };
    let table_number = table(list).to_string();
    let mut commands = Vec::new();
    for family in FAMILIES {
        for priority in priorities {
            commands.push(words(&[
                family,
                "rule",
                "del",
                "priority",
                &priority.to_string(),
            ]));
        }
        commands.push(words(&[family, "route", "flush", "table", &table_number]));
    }
    commands
}

fn default_route(family: &str, via: &Via, table_number: &str) -> Vec<String> {
    let mut route = words(&[family, "route", "replace", "default"]);
    if let Some(gateway) = via.gateway {
        route.extend(words(&["via", &gateway.to_string()]));
    }
    route.extend(words(&["dev", &via.link, "table", table_number]));
    route
}

fn rule(family: &str, mark_text: &str, lookup: &[&str], priority: u32) -> Vec<String> {
    let mut rule = words(&[family, "rule", "add", "fwmark", mark_text, "lookup"]);
    rule.extend(words(lookup));
    rule.extend(words(&["priority", &priority.to_string()]));
    rule
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|&word| word.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    fn text(commands: &[Vec<String>]) -> Vec<String> {
        commands.iter().map(|command| command.join(" ")).collect()
    }

    fn eth0() -> Via {
        Via {
            link: "eth0".to_owned(),
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1).into()),
        }
    }

    #[test]
    fn test_never_goes_past_the_default_routes_then_to_the_physical_way_out() {
        let policy = commands(RuleListKind::Never, "groupn-router", Some(&eth0()), None);

        assert_eq!(
            text(&policy.routes),
            ["-4 route replace default via 192.168.1.1 dev eth0 table 4752"]
        );
        assert_eq!(
            text(&policy.rules),
            [
                "-4 rule add fwmark 0x0067726e lookup main suppress_prefixlength 1 priority 4750",
                "-4 rule add fwmark 0x0067726e lookup 4752 priority 4751",
                "-6 rule add fwmark 0x0067726e lookup main suppress_prefixlength 1 priority 4750",
                "-6 rule add fwmark 0x0067726e lookup 4752 priority 4751",
            ]
        );
    }

    #[test]
    fn test_never_has_a_route_for_each_family_that_has_a_physical_path() {
        let v6 = Via {
            link: "eth0".to_owned(),
            gateway: Some(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1).into()),
        };

        let policy = commands(RuleListKind::Never, "t", Some(&eth0()), Some(&v6));

        assert_eq!(
            text(&policy.routes),
            [
                "-4 route replace default via 192.168.1.1 dev eth0 table 4752",
                "-6 route replace default via fe80::1 dev eth0 table 4752",
            ]
        );
    }

    #[test]
    fn test_never_without_a_gateway_routes_straight_onto_the_link() {
        let via = Via {
            link: "ppp0".to_owned(),
            gateway: None,
        };

        let policy = commands(RuleListKind::Never, "t", Some(&via), None);

        assert_eq!(
            text(&policy.routes),
            ["-4 route replace default dev ppp0 table 4752"]
        );
    }

    #[test]
    fn test_never_without_any_physical_path_adds_the_rules_and_no_route() {
        let policy = commands(RuleListKind::Never, "t", None, None);

        assert!(policy.routes.is_empty());
        assert_eq!(policy.rules.len(), 4);
    }

    #[test]
    fn test_always_goes_into_the_tun_for_both_families_whatever_the_physical_path() {
        let policy = commands(RuleListKind::Always, "groupn-router", None, None);

        assert_eq!(
            text(&policy.routes),
            [
                "-4 route replace blackhole default metric 4096 table 4753",
                "-4 route replace default dev groupn-router metric 1024 table 4753",
                "-6 route replace blackhole default metric 4096 table 4753",
                "-6 route replace default dev groupn-router metric 1024 table 4753",
            ]
        );
        assert_eq!(
            text(&policy.rules),
            [
                "-4 rule add fwmark 0x0067726f lookup 4753 priority 4752",
                "-6 rule add fwmark 0x0067726f lookup 4753 priority 4752",
            ]
        );
    }

    #[test]
    fn test_always_has_a_blackhole_below_the_tuns_route_in_each_family_and_never_has_none() {
        let always = commands(RuleListKind::Always, "groupn-router", Some(&eth0()), None);
        let never = commands(RuleListKind::Never, "groupn-router", Some(&eth0()), None);

        for family in ["-4", "-6"] {
            let in_family: Vec<&Vec<String>> = always
                .routes
                .iter()
                .filter(|route| route[0] == family)
                .collect();
            assert_eq!(in_family.len(), 2, "{family}");
            assert!(
                in_family[0].contains(&"blackhole".to_owned()),
                "{family} first"
            );
            assert!(
                in_family[1].contains(&"dev".to_owned()),
                "{family} then the TUN"
            );
            let metric = |route: &Vec<String>| -> u32 {
                let at = route.iter().position(|word| word == "metric").unwrap();
                route[at + 1].parse().unwrap()
            };
            assert!(
                metric(in_family[0]) > metric(in_family[1]),
                "the TUN wins while it is up"
            );
        }
        assert!(
            never
                .routes
                .iter()
                .all(|route| !route.contains(&"blackhole".to_owned()))
        );
    }

    #[test]
    fn test_removal_deletes_each_rule_and_flushes_the_table_for_both_families() {
        assert_eq!(
            text(&removal(RuleListKind::Never)),
            [
                "-4 rule del priority 4750",
                "-4 rule del priority 4751",
                "-4 route flush table 4752",
                "-6 rule del priority 4750",
                "-6 rule del priority 4751",
                "-6 route flush table 4752",
            ]
        );
        assert_eq!(
            text(&removal(RuleListKind::Always)),
            [
                "-4 rule del priority 4752",
                "-4 route flush table 4753",
                "-6 rule del priority 4752",
                "-6 route flush table 4753",
            ]
        );
    }

    #[test]
    fn test_the_rules_sit_between_the_local_and_the_main_table() {
        for list in [RuleListKind::Never, RuleListKind::Always] {
            for command in commands(list, "t", Some(&eth0()), None).rules {
                let priority: u32 = command.last().unwrap().parse().unwrap();
                assert!((1..32766).contains(&priority), "{command:?}");
            }
        }
    }
}

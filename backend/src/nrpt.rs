//! The Name Resolution Policy Table rules that send names to the router's resolver.

use router::DnsCapture;

/// Every rule's key starts with this, so a sweep finds them after a crash. The last four hex
/// digits count the rules.
const KEY_PREFIX: &str = "{7c41d0a6-93be-4f52-8d1e-5a08c7e2";
/// Names per rule: Windows documents no limit, so the rules stay small.
const NAMES_PER_RULE: usize = 50;

/// One NRPT rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The registry key's name.
    pub key: String,
    /// The namespaces it answers for. A leading dot covers the name itself and its subdomains.
    pub names: Vec<String>,
}

/// The rules `dns` needs.
pub fn rules(dns: &DnsCapture) -> Vec<Rule> {
    let namespaces: Vec<String> = match dns {
        DnsCapture::None => Vec::new(),
        DnsCapture::Names(names) => names.iter().map(|name| format!(".{name}")).collect(),
        DnsCapture::All => vec![".".to_owned()],
    };
    namespaces
        .chunks(NAMES_PER_RULE)
        .enumerate()
        .map(|(index, names)| Rule {
            key: format!("{KEY_PREFIX}{index:04x}}}"),
            names: names.to_vec(),
        })
        .collect()
}

/// Whether a rule of this name is ours. Windows may change the case of registry key names.
pub fn is_ours(key: &str) -> bool {
    key.get(..KEY_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(KEY_PREFIX))
        && key.len() == KEY_PREFIX.len() + 5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rules_none_is_empty_and_all_is_the_root() {
        assert!(rules(&DnsCapture::None).is_empty());
        let all = rules(&DnsCapture::All);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].names, ["."]);
    }

    #[test]
    fn test_rules_split_names_and_stay_recognizable() {
        let names: Vec<String> = (0..51).map(|n| format!("n{n}.example")).collect();

        let rules = rules(&DnsCapture::Names(names));

        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].names.len(), 50);
        assert_eq!(rules[1].names, [".n50.example"]);
        assert_ne!(rules[0].key, rules[1].key);
        assert!(rules.iter().all(|rule| is_ours(&rule.key)));
        assert!(is_ours(&rules[0].key.to_uppercase()));
    }

    #[test]
    fn test_is_ours_refuses_other_rules() {
        assert!(!is_ours("{5abe529b-675b-4486-8459-25a634dacc23}"));
        assert!(!is_ours(""));
        assert!(!is_ours(KEY_PREFIX));
    }
}

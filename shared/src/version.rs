/// Whether release `version` is older than `than`, both as "0.3.1". Text in any other shape, such
/// as a development build's, is older than nothing.
pub fn is_older_version(version: &str, than: &str) -> bool {
    matches!((parts(version), parts(than)), (Some(version), Some(than)) if version < than)
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_versions_compare_by_number() {
        assert!(is_older_version("0.3.0", "0.3.1"));
        assert!(is_older_version("0.3.9", "0.3.10"));
        assert!(!is_older_version("0.3.1", "0.3.1"));
        assert!(!is_older_version("0.4.0", "0.3.1"));
        for other in ["", "dev", "0.3", "0.3.0.0", "0.3.x"] {
            assert!(!is_older_version(other, "0.3.1"), "{other}");
            assert!(!is_older_version("0.3.0", other), "{other}");
        }
    }
}

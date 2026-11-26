//! Types and constants shared by every crate in the workspace.

/// The product's display name.
///
/// "GrouPN" is a working name and may change, so Rust code reads it from here and nowhere else.
pub const PRODUCT_NAME: &str = "GrouPN";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_product_name_when_trimmed_is_unchanged_and_not_empty() {
        assert!(!PRODUCT_NAME.is_empty());
        assert_eq!(PRODUCT_NAME.trim(), PRODUCT_NAME);
    }
}

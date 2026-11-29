use crate::hello::{ClientHello, EXT_ALPN, EXT_SERVER_NAME};

/// GREASE values (RFC 8701) are random per connection, so fingerprints skip them.
pub fn is_grease(value: u16) -> bool {
    value & 0x0f0f == 0x0a0a && value >> 8 == value & 0xff
}

fn without_grease(values: &[u16]) -> Vec<u16> {
    values
        .iter()
        .copied()
        .filter(|value| !is_grease(*value))
        .collect()
}

fn hex_list(values: &[u16]) -> String {
    values
        .iter()
        .map(|value| format!("{value:04x}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn version_code(hello: &ClientHello) -> &'static str {
    let highest = without_grease(&hello.supported_versions())
        .into_iter()
        .max()
        .unwrap_or(hello.legacy_version);
    match highest {
        0x0304 => "13",
        0x0303 => "12",
        0x0302 => "11",
        0x0301 => "10",
        _ => "00",
    }
}

fn alpn_code(hello: &ClientHello) -> String {
    let Some(first) = hello.alpn().into_iter().next() else {
        return "00".to_owned();
    };
    let bytes = first.as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(head), Some(tail))
            if head.is_ascii_alphanumeric() && tail.is_ascii_alphanumeric() =>
        {
            format!("{}{}", char::from(*head), char::from(*tail))
        }
        (Some(head), Some(tail)) => {
            let head_hex = format!("{head:02x}");
            let tail_hex = format!("{tail:02x}");
            format!("{}{}", &head_hex[..1], &tail_hex[1..])
        }
        _ => "00".to_owned(),
    }
}

/// The readable first part of JA4: transport, version, SNI, counts and ALPN.
pub fn ja4_a(hello: &ClientHello) -> String {
    let sni = if hello.server_name().is_some() {
        'd'
    } else {
        'i'
    };
    let ciphers = without_grease(&hello.cipher_suites).len().min(99);
    let extensions = hello
        .extensions
        .iter()
        .filter(|ext| !is_grease(ext.kind))
        .count()
        .min(99);
    format!(
        "t{}{sni}{ciphers:02}{extensions:02}{}",
        version_code(hello),
        alpn_code(hello)
    )
}

/// JA4_r: the unhashed JA4, with sorted ciphers, sorted extensions (no SNI or ALPN) and the
/// signature algorithms in order. Two clients match when these strings are equal.
pub fn ja4_r(hello: &ClientHello) -> String {
    let mut ciphers = without_grease(&hello.cipher_suites);
    ciphers.sort_unstable();
    let mut extensions: Vec<u16> = hello
        .extensions
        .iter()
        .map(|ext| ext.kind)
        .filter(|kind| !is_grease(*kind) && *kind != EXT_SERVER_NAME && *kind != EXT_ALPN)
        .collect();
    extensions.sort_unstable();
    let signatures = without_grease(&hello.signature_algorithms());
    format!(
        "{}_{}_{}_{}",
        ja4_a(hello),
        hex_list(&ciphers),
        hex_list(&extensions),
        hex_list(&signatures)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hello::{parse_record, tests::sample_record};

    #[test]
    fn test_is_grease_reserved_values_match() {
        assert!(is_grease(0x0a0a));
        assert!(is_grease(0xfafa));
        assert!(!is_grease(0x0a1a));
        assert!(!is_grease(0x1301));
    }

    #[test]
    fn test_ja4_r_browser_shape_skips_grease_sni_and_alpn() {
        let hello = parse_record(&sample_record()).unwrap();

        assert_eq!(ja4_a(&hello), "t13d0306h2");
        assert_eq!(
            ja4_r(&hello),
            "t13d0306h2_1301,1302,c02b_000a,000d,002b,0033_0403,0804"
        );
    }
}

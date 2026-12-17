//! Takes secrets out of text bound for the diagnostics export. Two passes: the profile's own
//! values wherever they appear, then patterns for what the profile does not hold (other peers'
//! keys, SSH keys and signatures, tokens, long hex, public addresses, Windows account SIDs).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use shared::{ClientProfile, Host};

const SERVER: &str = "[server]";
const KEY: &str = "[key]";
const UUID: &str = "[uuid]";
const SECRET: &str = "[secret]";
const NAME: &str = "[server-name]";
const PUBLIC_IP: &str = "[public-ip]";
const HEX: &str = "[hex]";
const SID: &str = "[sid]";
const BLOCK: &str = "[redacted block]";
const DESTINATION: &str = "[name]";
/// What follows a destination's name in the router's flow lines.
const DESTINATION_MARKERS: [&str; 2] = [" (sniffed)", " (fakeip)"];
/// A Windows account SID starts so; the numbers after it identify the machine and the user.
const ACCOUNT_SID_PREFIX: &str = "S-1-5-21-";
/// Field names whose value is taken out whatever it looks like.
const SENSITIVE_KEYS: [&str; 11] = [
    "token",
    "secret",
    "password",
    "passwd",
    "key",
    "uuid",
    "auth",
    "signature",
    "nonce",
    "private",
    "short_id",
];
/// A WireGuard or REALITY key: 32 bytes as base64 (44 with its padding) or base64url (43).
const KEY_TEXT_LENGTHS: [usize; 2] = [43, 44];
/// Base64 at least this long is taken out as a secret: SSH keys, signatures, tokens.
const LONG_BASE64: usize = 60;
const LONG_HEX: usize = 32;

/// Removes this device's secrets and anything that looks like a secret from text.
#[derive(Debug, Default)]
pub struct Redactor {
    /// Exact values and what replaces them, longest first.
    exact: Vec<(String, &'static str)>,
}

impl Redactor {
    /// A redactor that knows `profile`'s secret values, as text in every form the logs may show.
    pub fn new(profile: Option<&ClientProfile>) -> Self {
        let mut exact: Vec<(String, &'static str)> = Vec::new();
        if let Some(profile) = profile {
            let server = &profile.server;
            let uuid = profile.vless_uuid.expose_text().to_string();
            exact.extend([
                (server.address.to_string(), SERVER),
                (server.reality_sni.as_str().to_owned(), NAME),
                (server.reality_public_key.to_text(), KEY),
                (server.short_id.expose_text().to_string(), SECRET),
                (server.wg_public_key.to_text(), KEY),
                (profile.wg_private_key.expose_text().to_string(), KEY),
                (uuid.replace('-', ""), UUID),
                (uuid, UUID),
            ]);
            if let Some(cdn) = &profile.cdn {
                exact.push((cdn.domain.as_str().to_owned(), NAME));
                exact.push((cdn.path.as_str().to_owned(), SECRET));
                match &cdn.edge {
                    Some(Host::Ip(address)) => exact.push((address.to_string(), SERVER)),
                    Some(Host::Domain(name)) => exact.push((name.as_str().to_owned(), NAME)),
                    None => {}
                }
            }
        }
        exact.retain(|(value, _)| value.len() >= 4);
        exact.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
        Self { exact }
    }

    /// Redacts each line of `text`. Lines inside a `-----BEGIN` ... `-----END` block are dropped
    /// whole.
    pub fn text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut in_block = false;
        for line in text.lines() {
            if line.contains("-----BEGIN ") {
                in_block = true;
                out.push_str(line.trim());
            } else if line.contains("-----END ") {
                in_block = false;
                out.push_str(line.trim());
            } else if in_block {
                out.push_str(BLOCK);
            } else {
                out.push_str(&self.line(line));
            }
            out.push('\n');
        }
        out
    }

    /// Redacts one line.
    pub fn line(&self, line: &str) -> String {
        let mut text = line.to_owned();
        for (value, label) in &self.exact {
            if text.contains(value.as_str()) {
                text = text.replace(value.as_str(), label);
            }
        }
        patterns(&destination_names(&text))
    }
}

/// Takes out the names of the sites a flow went to, as the router's flow lines give them
/// ("example.com (sniffed)", "example.com (fakeip)"): browsing history, not a fault.
fn destination_names(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some((at, marker)) = DESTINATION_MARKERS
        .iter()
        .filter_map(|marker| rest.find(marker).map(|at| (at, *marker)))
        .min()
    {
        let before = &rest[..at];
        let name_start = before.rfind(' ').map_or(0, |space| space + 1);
        out.push_str(&before[..name_start]);
        out.push_str(if name_start < at { DESTINATION } else { "" });
        out.push_str(marker);
        rest = &rest[at + marker.len()..];
    }
    out.push_str(rest);
    out
}

/// Whether `c` can be part of a token the patterns look at.
fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '_' | '.' | ':' | '-' | '=')
}

/// The pattern pass: each run of token characters is judged alone, with the run before it for
/// "Bearer x" and "token: x".
fn patterns(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut pending = false;
    let mut start = None;
    for (index, c) in line.char_indices().chain([(line.len(), ' ')]) {
        match (token_char(c) && index < line.len(), start) {
            (true, None) => start = Some(index),
            (false, Some(from)) => {
                let token = &line[from..index];
                out.push_str(&token_text(token, &mut pending));
                start = None;
                if index < line.len() {
                    out.push(c);
                }
            }
            (false, None) if index < line.len() => out.push(c),
            _ => {}
        }
    }
    out
}

/// One token, redacted. `pending` says the token before named a secret ("Bearer", "token:").
fn token_text(token: &str, pending: &mut bool) -> String {
    let word = token.trim_end_matches(':');
    if is_sensitive(word) || word.eq_ignore_ascii_case("bearer") {
        *pending = true;
        return token.to_owned();
    }
    if token.chars().all(|c| matches!(c, ':' | '=')) {
        return token.to_owned();
    }
    if std::mem::take(pending) {
        return SECRET.to_owned();
    }
    if let Some((key, value)) = token.split_once('=')
        && is_field_name(key)
        && !value.trim_start_matches('=').is_empty()
    {
        let value = if is_sensitive(key) {
            SECRET.to_owned()
        } else {
            value_text(value)
        };
        return format!("{key}={value}");
    }
    value_text(token)
}

fn is_field_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn is_sensitive(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    is_field_name(&word) && SENSITIVE_KEYS.iter().any(|key| word.contains(key))
}

/// A value, redacted by what it looks like. Trailing dots (the end of a sentence) are kept.
fn value_text(token: &str) -> String {
    let core = token.trim_end_matches('.');
    let tail = &token[core.len()..];
    let replaced = if is_uuid(core) {
        Some(UUID.to_owned())
    } else if is_account_sid(core) {
        Some(SID.to_owned())
    } else if core.len() >= LONG_HEX && core.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(HEX.to_owned())
    } else if is_key_text(core) {
        Some(KEY.to_owned())
    } else if is_long_base64(core) {
        Some(SECRET.to_owned())
    } else {
        address_text(core)
    };
    match replaced {
        Some(text) => format!("{text}{tail}"),
        None => token.to_owned(),
    }
}

fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
}

fn is_account_sid(text: &str) -> bool {
    text.strip_prefix(ACCOUNT_SID_PREFIX).is_some_and(|rest| {
        rest.split('-')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
    })
}

fn is_base64_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '-' | '_')
}

/// Mixed case and a digit: base64 of random bytes has them, words and paths seldom all three.
fn looks_random(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_uppercase())
        && text.chars().any(|c| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_digit())
}

fn is_key_text(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    KEY_TEXT_LENGTHS.contains(&text.len())
        && body.len() == 43
        && body.chars().all(is_base64_char)
        && looks_random(body)
}

fn is_long_base64(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    body.len() >= LONG_BASE64 && body.chars().all(is_base64_char) && looks_random(body)
}

/// A public IPv4 or IPv6 address, with or without a port or a prefix length.
fn address_text(token: &str) -> Option<String> {
    if let Ok(address) = token.parse::<IpAddr>() {
        return is_public(address).then(|| PUBLIC_IP.to_owned());
    }
    let split = token.rfind([':', '/'])?;
    let (address, suffix) = token.split_at(split);
    let address = address.parse::<Ipv4Addr>().ok()?;
    is_public(IpAddr::V4(address)).then(|| format!("{PUBLIC_IP}{suffix}"))
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => !is_local_v4(address),
        IpAddr::V6(address) => !is_local_v6(address),
    }
}

fn is_local_v4(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || address.is_multicast()
        // Shared address space (carrier NAT, Tailscale), the method's benchmark range (the
        // agent's TUN and FakeIP), and the reserved block.
        || (a == 100 && (64..128).contains(&b))
        || (a == 198 && (18..20).contains(&b))
        || a >= 240
}

fn is_local_v6(address: Ipv6Addr) -> bool {
    let first = address.segments()[0];
    address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || (first & 0xffc0) == 0xfe80
        || (first & 0xfe00) == 0xfc00
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::sample_profile;

    fn redact(line: &str) -> String {
        Redactor::new(Some(&sample_profile())).line(line)
    }

    #[test]
    fn test_redactor_removes_every_profile_value() {
        let profile = sample_profile();
        let secrets = [
            profile.server.address.to_string(),
            profile.server.reality_sni.as_str().to_owned(),
            profile.server.reality_public_key.to_text(),
            profile.server.short_id.expose_text().to_string(),
            profile.server.wg_public_key.to_text(),
            profile.wg_private_key.expose_text().to_string(),
            profile.vless_uuid.expose_text().to_string(),
            profile.vless_uuid.expose_text().replace('-', ""),
            "cdn.example.com".to_owned(),
            "/fedcba9876543210".to_owned(),
            "104.16.1.1".to_owned(),
        ];
        let line = secrets.join(" and ");

        let redacted = redact(&line);

        for secret in &secrets {
            assert!(
                !redacted.contains(secret.as_str()),
                "{secret} left in {redacted}"
            );
        }
    }

    #[test]
    fn test_redactor_removes_keys_uuids_and_hex_it_was_not_told_of() {
        let line = "peer kL3fQx9zT0bWm2YvR8nA4cE6gH1jP5sU7wX0yZ2aB4c= \
                    reality Zm9vYmFyYmF6cXV4cXV1eGNvcmdlZ3JhdWx0Z2FycGx \
                    user 3f2504e0-4f89-41d3-9a0c-0305e82c3301 \
                    digest 9b74c9897bac770ffc029102a200c5de9b74c9897bac770f";

        let redacted = redact(line);

        assert_eq!(
            redacted,
            "peer [key] reality [key] user [uuid] digest [hex]"
        );
    }

    #[test]
    fn test_redactor_removes_ssh_keys_signatures_and_tokens() {
        let ssh = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl \
                   admin@desk";
        let armored = "-----BEGIN SSH SIGNATURE-----\n\
                       U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAg4yqqeRXOubRJ0bpQ6ioouxpu\n\
                       -----END SSH SIGNATURE-----";
        let redactor = Redactor::new(None);

        let key = redactor.line(ssh);
        let signature = redactor.text(armored);
        let bearer = redactor.line("Authorization: Bearer abc.def.ghi");
        let field = redactor.line("token=opensesame nonce: 1234abcd path=/v1/peers");

        assert_eq!(key, "ssh-ed25519 [secret] admin@desk");
        assert!(!signature.contains("U1NIU0lH"), "{signature}");
        assert!(signature.contains(BLOCK));
        assert_eq!(bearer, "Authorization: Bearer [secret]");
        assert_eq!(field, "token=[secret] nonce: [secret] path=/v1/peers");
    }

    #[test]
    fn test_redactor_removes_public_addresses_and_keeps_local_ones() {
        let line = "dial 203.0.113.10:443 from 192.168.1.20 overlay 10.66.0.22 tun 198.19.0.1 \
                    v6 2001:db8::1 ula fd5e:9a3c:71d4::1 net 8.8.8.0/24 to 1.1.1.1.";

        let redacted = redact(line);

        assert_eq!(
            redacted,
            "dial [public-ip]:443 from 192.168.1.20 overlay 10.66.0.22 tun 198.19.0.1 \
             v6 [public-ip] ula fd5e:9a3c:71d4::1 net [public-ip]/24 to [public-ip]."
        );
    }

    #[test]
    fn test_redactor_removes_windows_account_sids_and_keeps_well_known_ones() {
        let line = "caller connected: user S-1-5-21-4227396005-3595233207-3135102077-1000, \
                    pid 4264; service S-1-5-18";

        let redacted = redact(line);

        assert_eq!(
            redacted,
            "caller connected: user [sid], pid 4264; service S-1-5-18"
        );
    }

    #[test]
    fn test_redactor_leaves_ordinary_log_lines_alone() {
        let line = "2026-12-07T09:14:22.123456Z  INFO agent::agent: connected (full via REALITY) \
                    path=/Library/Logs/GrouPN/wireguard-go.log mtu=1420";

        assert_eq!(redact(line), line);
    }

    #[test]
    fn test_redactor_removes_sniffed_and_fakeip_destination_names() {
        let sniffed = "WARN router::core: a dial through the exit failed error=timed out \
                       flow=10.1.2.3:443 chat.example.org (sniffed) -> Exit";
        let fakeip = "WARN router::core: a dial through the exit failed error=timed out \
                      flow=198.18.0.7:443 video.example.net (fakeip) -> Exit";
        let unnamed =
            "WARN router::core: a dial through the exit failed flow=10.1.2.3:443 - -> Exit";

        assert_eq!(
            redact(sniffed),
            "WARN router::core: a dial through the exit failed error=timed out \
             flow=10.1.2.3:443 [name] (sniffed) -> Exit"
        );
        let fakeip = redact(fakeip);
        assert!(fakeip.ends_with(" [name] (fakeip) -> Exit"), "{fakeip}");
        assert!(!fakeip.contains("example"), "{fakeip}");
        assert_eq!(redact(unnamed), unnamed);
    }
}

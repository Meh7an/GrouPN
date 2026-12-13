//! What the target's last live answers looked like: its ServerHello and the record sizes of its
//! first flight, per cipher suite and key-share group. While the target does not answer, an
//! authenticated client's handshake is built from the newest entry its hello fits.

use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use rustls::{CipherSuite, NamedGroup, crypto::CryptoProvider, reality::PreparedServerHello};

use crate::hello::{self, RANDOM_LEN, SESSION_ID_LEN, SESSION_ID_OFFSET};

/// An older answer may no longer be what the target sends.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Where a ServerHello's random starts: after its 4-byte header and 2-byte version. The session
/// id after it sits where a ClientHello's does.
const RANDOM_OFFSET: usize = 4 + 2;

#[derive(Debug)]
struct Entry {
    suite: CipherSuite,
    group: NamedGroup,
    server_hello: Vec<u8>,
    lengths: Option<Vec<usize>>,
    stored: Instant,
}

impl Entry {
    /// The cached ServerHello answering the client whose session id is `session_id`, with a new
    /// random, so no two handshakes show the same one. `None` when the message is not laid out as
    /// a ServerHello echoing a 32-byte session id, or the provider has no random bytes.
    fn rewritten(
        &self,
        session_id: &[u8; SESSION_ID_LEN],
        provider: &CryptoProvider,
    ) -> Option<Vec<u8>> {
        let mut message = self.server_hello.clone();
        if *message.get(SESSION_ID_OFFSET - 1)? != SESSION_ID_LEN as u8 {
            return None;
        }
        message
            .get_mut(SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN)?
            .copy_from_slice(session_id);
        let random = message.get_mut(RANDOM_OFFSET..RANDOM_OFFSET + RANDOM_LEN)?;
        provider.secure_random.fill(random).ok()?;
        Some(message)
    }
}

/// A ServerHello ready for a client, and the record lengths of the flight it came with.
pub(crate) type Prepared = (PreparedServerHello, Option<Vec<usize>>);

/// The target's recent live answers, kept for the days `max_age` allows.
#[derive(Debug)]
pub(crate) struct HelloCache {
    entries: Mutex<Vec<Entry>>,
    max_age: Duration,
}

impl HelloCache {
    pub(crate) fn new(max_age: Duration) -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            max_age,
        }
    }

    /// Keeps `server_hello`, a ServerHello the fork accepted for a live client, and the record
    /// lengths of the flight after it, in place of the entry of the same suite and group.
    pub(crate) fn store(
        &self,
        suite: CipherSuite,
        group: NamedGroup,
        server_hello: &[u8],
        lengths: Option<&[usize]>,
    ) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|entry| {
            entry.stored.elapsed() <= self.max_age && (entry.suite, entry.group) != (suite, group)
        });
        entries.push(Entry {
            suite,
            group,
            server_hello: server_hello.to_vec(),
            lengths: lengths.map(<[usize]>::to_vec),
            stored: Instant::now(),
        });
    }

    /// Builds the ServerHello for `client`, an authenticated ClientHello message, from the newest
    /// entry the fork accepts for it: one whose suite the client offers and whose group the
    /// client shares a key for. `None` when there is none.
    pub(crate) fn prepare(&self, client: &[u8], provider: &CryptoProvider) -> Option<Prepared> {
        let session_id = hello::parse(client)?.session_id;
        let mut fresh: Vec<(Instant, Vec<u8>, Option<Vec<usize>>)> = {
            let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
            entries
                .iter()
                .filter(|entry| entry.stored.elapsed() <= self.max_age)
                .filter_map(|entry| {
                    let message = entry.rewritten(session_id, provider)?;
                    Some((entry.stored, message, entry.lengths.clone()))
                })
                .collect()
        };
        fresh.sort_by_key(|(stored, ..)| std::cmp::Reverse(*stored));
        fresh.into_iter().find_map(|(_, message, lengths)| {
            let prepared = PreparedServerHello::new(client, &message, provider).ok()?;
            Some((prepared, lengths))
        })
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

#[cfg(test)]
mod tests {
    use rustls::crypto::aws_lc_rs::default_provider;

    use super::*;

    const GROUP_X25519: u16 = 0x001d;

    fn extension(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_be_bytes().to_vec();
        out.extend((body.len() as u16).to_be_bytes());
        out.extend(body);
        out
    }

    fn handshake(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut message = vec![kind];
        message.extend(&(body.len() as u32).to_be_bytes()[1..]);
        message.extend(body);
        message
    }

    /// A TLS 1.3 ClientHello offering `suites` and an X25519 share when `x25519` is set.
    fn client_hello(session_id: u8, suites: &[u16], x25519: bool) -> Vec<u8> {
        let share = [&GROUP_X25519.to_be_bytes()[..], &[0, 32], &[0x44; 32]].concat();
        let shares = [&(share.len() as u16).to_be_bytes()[..], &share].concat();
        let mut extensions = vec![
            extension(0x002b, &[2, 3, 4]),
            extension(0x000a, &[0, 2, 0x00, 0x1d]),
        ];
        if x25519 {
            extensions.push(extension(0x0033, &shares));
        }
        let extensions = extensions.concat();
        let mut body = vec![3, 3];
        body.extend([0x11; RANDOM_LEN]);
        body.push(SESSION_ID_LEN as u8);
        body.extend([session_id; SESSION_ID_LEN]);
        body.extend(((suites.len() * 2) as u16).to_be_bytes());
        for suite in suites {
            body.extend(suite.to_be_bytes());
        }
        body.extend([1, 0]);
        body.extend((extensions.len() as u16).to_be_bytes());
        body.extend(extensions);
        handshake(1, &body)
    }

    fn server_hello(session_id: u8, suite: u16, random: u8) -> Vec<u8> {
        let mut share = vec![0, 0x1d, 0, 32];
        share.extend([0x77; 32]);
        let extensions = [extension(0x002b, &[3, 4]), extension(0x0033, &share)].concat();
        let mut body = vec![3, 3];
        body.extend([random; RANDOM_LEN]);
        body.push(SESSION_ID_LEN as u8);
        body.extend([session_id; SESSION_ID_LEN]);
        body.extend(suite.to_be_bytes());
        body.push(0);
        body.extend((extensions.len() as u16).to_be_bytes());
        body.extend(extensions);
        handshake(2, &body)
    }

    fn stored(max_age: Duration) -> HelloCache {
        let cache = HelloCache::new(max_age);
        let cached = server_hello(0xaa, 0x1301, 0xbb);
        cache.store(
            CipherSuite::TLS13_AES_128_GCM_SHA256,
            NamedGroup::X25519,
            &cached,
            Some(&[28, 3_000, 286, 58]),
        );
        cache
    }

    #[test]
    fn test_prepare_patches_the_session_id_and_draws_a_new_random_each_time() {
        let provider = default_provider();
        let cache = stored(MAX_AGE);
        let client = client_hello(0x05, &[0x1301, 0x1302], true);
        let mut randoms = Vec::new();
        for _ in 0..2 {
            let (prepared, lengths) = cache.prepare(&client, &provider).unwrap();
            assert_eq!(lengths, Some(vec![28, 3_000, 286, 58]));
            assert_eq!(
                prepared.cipher_suite(),
                CipherSuite::TLS13_AES_128_GCM_SHA256
            );
            let message = prepared.server_hello();
            assert_eq!(message[SESSION_ID_OFFSET - 1], SESSION_ID_LEN as u8);
            assert_eq!(
                message[SESSION_ID_OFFSET..SESSION_ID_OFFSET + SESSION_ID_LEN],
                [0x05; SESSION_ID_LEN]
            );
            randoms.push(message[RANDOM_OFFSET..RANDOM_OFFSET + RANDOM_LEN].to_vec());
        }
        assert_ne!(randoms[0], randoms[1]);
        assert!(randoms.iter().all(|random| *random != [0xbb; RANDOM_LEN]));
    }

    #[test]
    fn test_prepare_skips_entries_the_client_does_not_fit() {
        let provider = default_provider();
        let cache = stored(MAX_AGE);
        let other_suite = client_hello(0x05, &[0x1302, 0x1303], true);
        assert!(cache.prepare(&other_suite, &provider).is_none());
        let no_share = client_hello(0x05, &[0x1301], false);
        assert!(cache.prepare(&no_share, &provider).is_none());
        assert!(cache.prepare(&[1, 0, 0, 0], &provider).is_none());
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn test_prepare_ignores_entries_older_than_the_limit() {
        let provider = default_provider();
        let cache = stored(Duration::from_millis(50));
        let client = client_hello(0x05, &[0x1301], true);
        assert!(cache.prepare(&client, &provider).is_some());
        std::thread::sleep(Duration::from_millis(100));
        assert!(cache.prepare(&client, &provider).is_none());
    }

    #[test]
    fn test_store_replaces_the_entry_of_the_same_suite_and_group() {
        let provider = default_provider();
        let cache = stored(MAX_AGE);
        let cached = server_hello(0xcc, 0x1301, 0xdd);
        cache.store(
            CipherSuite::TLS13_AES_128_GCM_SHA256,
            NamedGroup::X25519,
            &cached,
            None,
        );
        assert_eq!(cache.len(), 1);
        let client = client_hello(0x05, &[0x1301], true);
        let (_, lengths) = cache.prepare(&client, &provider).unwrap();
        assert_eq!(lengths, None);
    }
}

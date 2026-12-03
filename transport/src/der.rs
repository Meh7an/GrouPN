//! The two values REALITY needs from its server's temporary certificate. Parsing is minimal and
//! only ever makes a check stricter: what it returns is compared against an HMAC.

const SEQUENCE: u8 = 0x30;
const INTEGER: u8 = 0x02;
const BIT_STRING: u8 = 0x03;
const VERSION: u8 = 0xa0;
/// `id-Ed25519`, 1.3.101.112, as an encoded OID.
const ED25519_OID: &[u8] = &[0x06, 0x03, 0x2b, 0x65, 0x70];

pub(crate) const ED25519_KEY_LEN: usize = 32;
pub(crate) const SIGNATURE_LEN: usize = 64;

/// The Ed25519 key of a REALITY certificate and the bytes in its signature field.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RealityCertificate<'a> {
    pub(crate) public_key: &'a [u8; ED25519_KEY_LEN],
    pub(crate) signature: &'a [u8; SIGNATURE_LEN],
}

/// Reads a REALITY certificate; `None` when it is not one Ed25519 certificate of that shape.
pub(crate) fn reality_certificate(der: &[u8]) -> Option<RealityCertificate<'_>> {
    let mut outer = Reader(der);
    let certificate = outer.sequence()?;
    if !outer.0.is_empty() {
        return None;
    }
    let mut certificate = Reader(certificate);
    let tbs = certificate.sequence()?;
    certificate.sequence()?;
    let signature = certificate.bit_string()?.try_into().ok()?;
    let mut tbs = Reader(tbs);
    if tbs.peek() == Some(VERSION) {
        tbs.any()?;
    }
    tbs.expect(INTEGER)?;
    for _ in 0..4 {
        tbs.sequence()?;
    }
    let mut key = Reader(tbs.sequence()?);
    let algorithm = key.sequence()?;
    if algorithm != ED25519_OID {
        return None;
    }
    Some(RealityCertificate {
        public_key: key.bit_string()?.try_into().ok()?,
        signature,
    })
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.0.first().copied()
    }

    fn any(&mut self) -> Option<(u8, &'a [u8])> {
        let (&tag, rest) = self.0.split_first()?;
        let (&first, rest) = rest.split_first()?;
        let (len, rest) = match usize::from(first) {
            len @ 0..=0x7f => (len, rest),
            0x81..=0x84 => {
                let count = usize::from(first & 0x7f);
                let (bytes, rest) = rest.split_at_checked(count)?;
                let len = bytes
                    .iter()
                    .fold(0_usize, |len, byte| len << 8 | usize::from(*byte));
                (len, rest)
            }
            _ => return None,
        };
        let (content, rest) = rest.split_at_checked(len)?;
        self.0 = rest;
        Some((tag, content))
    }

    fn expect(&mut self, tag: u8) -> Option<&'a [u8]> {
        if self.peek() != Some(tag) {
            return None;
        }
        self.any().map(|(_, content)| content)
    }

    fn sequence(&mut self) -> Option<&'a [u8]> {
        self.expect(SEQUENCE)
    }

    /// A bit string with no unused bits.
    fn bit_string(&mut self) -> Option<&'a [u8]> {
        match self.expect(BIT_STRING)?.split_first()? {
            (0, bits) => Some(bits),
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn wrap(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if content.len() < 0x80 {
            out.push(content.len() as u8);
        } else {
            out.push(0x82);
            out.extend_from_slice(&(content.len() as u16).to_be_bytes());
        }
        out.extend_from_slice(content);
        out
    }

    fn bits(content: &[u8]) -> Vec<u8> {
        wrap(BIT_STRING, &[&[0], content].concat())
    }

    /// A certificate shaped like the ones REALITY servers make.
    pub(crate) fn certificate(public_key: &[u8; 32], signature: &[u8; 64]) -> Vec<u8> {
        let algorithm = wrap(SEQUENCE, ED25519_OID);
        let name = wrap(SEQUENCE, &[]);
        let key = wrap(SEQUENCE, &[algorithm.clone(), bits(public_key)].concat());
        let tbs = [
            wrap(VERSION, &wrap(INTEGER, &[2])),
            wrap(INTEGER, &[7]),
            algorithm.clone(),
            name.clone(),
            name.clone(),
            name,
            key,
        ]
        .concat();
        let body = [wrap(SEQUENCE, &tbs), algorithm, bits(signature)].concat();
        wrap(SEQUENCE, &body)
    }

    #[test]
    fn test_reality_certificate_reads_key_and_signature() {
        let (key, signature) = ([9; 32], [5; 64]);
        let der = certificate(&key, &signature);
        let parsed = reality_certificate(&der).unwrap();
        assert_eq!(parsed.public_key, &key);
        assert_eq!(parsed.signature, &signature);
    }

    #[test]
    fn test_reality_certificate_refuses_other_keys_and_trailing_bytes() {
        let mut der = certificate(&[9; 32], &[5; 64]);
        der.push(0);
        assert_eq!(reality_certificate(&der), None);
        let mut rsa = certificate(&[9; 32], &[5; 64]);
        for at in 0..rsa.len() - ED25519_OID.len() {
            if rsa[at..at + ED25519_OID.len()] == *ED25519_OID {
                rsa[at + 4] = 0x71;
            }
        }
        assert_eq!(reality_certificate(&rsa), None);
        assert_eq!(reality_certificate(&rsa[..20]), None);
    }
}

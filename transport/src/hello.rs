//! Chrome 158's ClientHello, moved from the M0.9 and M0.11 spike: a page's hello for REALITY's
//! connections and a `wss://` hello for the CDN exit. Chrome ships a new shape with a new
//! version, so decision 1 recaptures it and checks JA4_r.

pub(crate) mod chrome158;
pub(crate) mod session_id;

pub(crate) use chrome158::Shape;
use chrome158::{KeyShares, Params, client_hello};
use rustls::Error;

use crate::{kx::Shares, random};

/// Encodes Chrome's hello over rustls's own encoding `hello`, keeping its random and our key
/// shares. The session id is left zeroed for REALITY to seal or rustls to fill.
pub(crate) fn encode(
    shape: Shape,
    server_name: &str,
    hello: &[u8],
    shares: &Shares,
) -> Result<Vec<u8>, Error> {
    let random = session_id::client_random(hello)
        .map_err(|_| Error::General("rustls encoded no ClientHello".into()))?;
    let hybrid = shares
        .hybrid
        .as_slice()
        .try_into()
        .map_err(|_| Error::General("Chrome's hello needs X25519MLKEM768".into()))?;
    let params = Params {
        shape,
        random: &random,
        server_name,
        key_shares: KeyShares {
            x25519_mlkem768: hybrid,
            x25519: &shares.x25519,
        },
    };
    Ok(client_hello(&params, &mut random::fill))
}

#[cfg(test)]
mod tests {
    use clienthello_dump::{hello::parse_record, ja4::ja4_r};

    use super::*;
    use crate::{kx::ChromeExchange, tls};

    const CHROME: &[u8] = include_bytes!("../fixtures/chrome158.bin");
    const CHROME_WSS: &[u8] = include_bytes!("../fixtures/chrome158-wss.bin");

    /// An encoded ClientHello as rustls hands it to the hooks, with a zeroed session id.
    fn rustls_hello() -> Vec<u8> {
        let mut hello = vec![1, 0, 0, 0x60, 3, 3];
        hello.extend([0x42; 32]);
        hello.push(32);
        hello.extend([0; 32]);
        hello.extend([0, 2, 0x13, 0x01, 1, 0, 0, 0]);
        hello
    }

    fn ours(shape: Shape) -> Vec<u8> {
        let provider = tls::provider();
        let exchange = ChromeExchange::start(provider.kx_groups[0]).unwrap();
        let hello = encode(
            shape,
            "cdn.groupn.test",
            &rustls_hello(),
            &exchange.shares(),
        )
        .unwrap();
        let mut record = vec![0x16, 0x03, 0x01];
        record.extend((hello.len() as u16).to_be_bytes());
        record.extend(hello);
        record
    }

    fn ja4(record: &[u8]) -> String {
        ja4_r(&parse_record(record).unwrap())
    }

    #[test]
    fn test_page_hello_has_chrome_158s_ja4() {
        let expected = ja4(CHROME);
        for _ in 0..3 {
            assert_eq!(ja4(&ours(Shape::Page)), expected);
        }
    }

    #[test]
    fn test_websocket_hello_has_chrome_158s_ja4() {
        let expected = ja4(CHROME_WSS);
        for _ in 0..3 {
            assert_eq!(ja4(&ours(Shape::WebSocket)), expected);
        }
    }
}

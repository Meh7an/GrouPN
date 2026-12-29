//! TLS on the vendored rustls fork: the crypto provider, the CDN's connection with Chrome's
//! `wss://` hello, and an async stream that keeps records apart so Vision can hand a connection
//! over to raw TCP at a record boundary. The stream serves the client and the hub's server alike.

use std::{
    io::{self, Read, Write},
    ops::{Deref, DerefMut},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, ready},
};

use rustls::{
    ClientConfig, ClientConnection, ConnectionCommon, Error as TlsError, RootCertStore, SideData,
    client::{EchGreaseConfig, EchMode},
    crypto::{
        ActiveKeyExchange, CryptoProvider, SupportedKxGroup,
        aws_lc_rs::{self, hpke, kx_group},
        hpke::HpkePublicKey,
    },
    reality::HelloHook,
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::{
    error::Error,
    hello::{self, Shape},
    kx::{ChromeExchange, Shares},
    random,
    reality::server_name,
};

/// How much is read at once. A connection keeps a buffer of this size and more, also an idle one, and
/// an iPhone ends the VPN extension at 50 MiB.
const READ_CHUNK: usize = if cfg!(target_os = "ios") {
    12 * 1024
} else {
    64 * 1024
};
/// Once this much of the buffer has been consumed, the rest moves to its front.
const COMPACT_AT: usize = READ_CHUNK / 2;
const RECORD_HEADER_LEN: usize = 5;

/// rustls's provider with Chrome's key-exchange groups: X25519MLKEM768 first, so rustls offers
/// the two shares the Chrome hello carries.
pub(crate) fn provider() -> CryptoProvider {
    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![kx_group::X25519MLKEM768, kx_group::X25519];
    provider
}

/// Builds one CDN connection: Chrome's `wss://` hello, the edge's certificate checked against
/// `roots` as any client would, HTTP/1.1 only.
pub(crate) fn cdn_connection(
    name: &str,
    roots: Arc<RootCertStore>,
) -> Result<ClientConnection, TlsError> {
    let mut grease_key = vec![0; 32];
    random::fill(&mut grease_key);
    let grease = EchMode::Grease(EchGreaseConfig::new(
        hpke::DH_KEM_X25519_HKDF_SHA256_AES_128,
        HpkePublicKey(grease_key),
    ));
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_ech(grease)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let server = server_name(name)?;
    let hook = WssHook {
        server_name: name.to_owned(),
        shares: None,
    };
    ClientConnection::new_with_hello(Arc::new(config), server, Box::new(hook))
}

/// Builds a connection for the agent's own HTTPS fetches: rustls's own hello with its usual
/// key-exchange groups (P-256 and P-384 too, which some servers need), the certificate checked
/// against `roots`, HTTP/1.1 only. Nothing here has to look like Chrome.
pub(crate) fn web_connection(
    name: &str,
    roots: Arc<RootCertStore>,
) -> Result<ClientConnection, TlsError> {
    let mut config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    ClientConnection::new(Arc::new(config), server_name(name)?)
}

/// Builds a connection with rustls' own hello, for TLS inside a stream through the exit: the
/// certificate checked against `roots`, HTTP/1.1 only.
pub(crate) fn plain_connection(
    name: &str,
    roots: Arc<RootCertStore>,
) -> Result<ClientConnection, TlsError> {
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    ClientConnection::new(Arc::new(config), server_name(name)?)
}

/// Sends Chrome's `wss://` hello on an ordinary TLS connection; rustls checks the certificate.
#[derive(Debug)]
struct WssHook {
    server_name: String,
    shares: Option<Shares>,
}

impl std::fmt::Debug for Shares {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shares").finish_non_exhaustive()
    }
}

impl HelloHook for WssHook {
    fn start_key_exchange(
        &mut self,
        group: &'static dyn SupportedKxGroup,
    ) -> Result<Box<dyn ActiveKeyExchange>, TlsError> {
        let exchange = ChromeExchange::start(group)?;
        self.shares = Some(exchange.shares());
        Ok(Box::new(exchange))
    }

    fn client_hello(&mut self, hello: Vec<u8>) -> Result<Vec<u8>, TlsError> {
        let shares = self
            .shares
            .as_ref()
            .ok_or_else(|| TlsError::General("no key exchange".into()))?;
        hello::encode(Shape::WebSocket, &self.server_name, &hello, shares)
    }
}

/// A TLS connection over `io`, a client's by default. In framed mode rustls is fed one whole
/// record at a time, so nothing past a record is decrypted before its plaintext is taken; Vision
/// needs that to switch to raw bytes at a record boundary.
pub(crate) struct TlsStream<IO, C = ClientConnection> {
    io: IO,
    conn: C,
    /// Ciphertext read from `io` and not yet given to rustls, from `consumed` on.
    incoming: Vec<u8>,
    consumed: usize,
    framed: bool,
    eof: bool,
    raw_read: bool,
    raw_write: bool,
    sent_close: bool,
    /// Whether a failed handshake still sends rustls's alert, as a server does.
    alert_on_failure: bool,
}

impl<IO, C, S> TlsStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    /// Runs the handshake on `io`.
    pub(crate) async fn handshake(io: IO, conn: C, framed: bool) -> Result<Self, Error> {
        Self::handshake_after(io, conn, framed, Vec::new(), false).await
    }

    /// Runs the handshake on `io`, starting with `pending`, bytes already read from it. With
    /// `alert_on_failure`, rustls's alert goes out before a handshake error is returned.
    pub(crate) async fn handshake_after(
        io: IO,
        conn: C,
        framed: bool,
        pending: Vec<u8>,
        alert_on_failure: bool,
    ) -> Result<Self, Error> {
        let mut stream = Self {
            io,
            conn,
            incoming: pending,
            consumed: 0,
            framed,
            eof: false,
            raw_read: false,
            raw_write: false,
            sent_close: false,
            alert_on_failure,
        };
        std::future::poll_fn(|cx| stream.poll_handshake(cx)).await?;
        Ok(stream)
    }

    fn poll_handshake(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        loop {
            if self.conn.wants_write() {
                ready!(self.poll_write_tls(cx)).map_err(Error::Io)?;
                continue;
            }
            if !self.conn.is_handshaking() {
                return Poll::Ready(Ok(()));
            }
            match self.feed() {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    if self.alert_on_failure {
                        // The alert is a courtesy: the error stands whether it goes out or not.
                        let _ = self.poll_write_tls(cx);
                    }
                    return Poll::Ready(Err(error));
                }
            }
            if self.eof {
                let error = io::Error::new(io::ErrorKind::UnexpectedEof, "closed in the handshake");
                return Poll::Ready(Err(Error::Io(error)));
            }
            ready!(self.poll_fill(cx)).map_err(Error::Io)?;
        }
    }

    /// Gives rustls the next record, or every available byte when not framed. `false` when there
    /// is nothing to give.
    fn feed(&mut self) -> Result<bool, Error> {
        if !self.conn.wants_read() {
            return Ok(false);
        }
        let available = &self.incoming[self.consumed..];
        let len = if self.framed {
            match record_len(available) {
                Some(len) => len,
                None => return Ok(false),
            }
        } else if available.is_empty() {
            return Ok(false);
        } else {
            available.len()
        };
        let mut rest = &available[..len];
        while !rest.is_empty() {
            let read = self.conn.read_tls(&mut rest).map_err(Error::Io)?;
            // rustls buffers about one message, so each read is processed before the next.
            self.conn.process_new_packets().map_err(Error::Tls)?;
            // A framed connection takes the whole record, whatever plaintext is ready.
            if read == 0 || (!self.framed && !self.conn.wants_read()) {
                break;
            }
        }
        self.consumed += len - rest.len();
        if self.consumed >= COMPACT_AT {
            self.incoming.drain(..self.consumed);
            self.consumed = 0;
        }
        Ok(true)
    }

    fn poll_fill(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let len = self.incoming.len();
        self.incoming.reserve_exact(READ_CHUNK);
        self.incoming.resize(len + READ_CHUNK, 0);
        let mut buf = ReadBuf::new(&mut self.incoming[len..]);
        let polled = Pin::new(&mut self.io).poll_read(cx, &mut buf);
        let read = buf.filled().len();
        self.incoming.truncate(len + read);
        match polled {
            Poll::Ready(Ok(())) => {
                self.eof = read == 0;
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_write_tls(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.conn.wants_write() {
            let mut writer = PollWriter {
                io: &mut self.io,
                cx,
            };
            match self.conn.write_tls(&mut writer) {
                Ok(0) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Poll::Pending,
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
        Poll::Ready(Ok(()))
    }

    /// Writes out what rustls has encrypted so far.
    pub(crate) fn poll_drain_tls(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        ready!(self.poll_write_tls(cx))?;
        Pin::new(&mut self.io).poll_flush(cx)
    }

    /// Lets rustls decrypt ahead from now on.
    pub(crate) fn allow_streaming_reads(&mut self) {
        self.framed = false;
    }

    /// Reads raw bytes from here on, starting with what was read past the last record.
    ///
    /// # Errors
    /// When decrypted plaintext was left unread, which a Direct command never leaves behind.
    pub(crate) fn start_raw_read(&mut self) -> io::Result<()> {
        let state = self.conn.process_new_packets().map_err(io::Error::other)?;
        if state.plaintext_bytes_to_read() != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "plaintext was left unread at a raw switch",
            ));
        }
        self.raw_read = true;
        Ok(())
    }

    /// Writes go to the socket as they are from here on; the caller has drained the TLS side.
    pub(crate) fn start_raw_write(&mut self) {
        self.raw_write = true;
    }

    fn poll_read_raw(
        &mut self,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.consumed < self.incoming.len() {
            let available = &self.incoming[self.consumed..];
            let len = available.len().min(buf.remaining());
            buf.put_slice(&available[..len]);
            self.consumed += len;
            if self.consumed == self.incoming.len() {
                self.incoming = Vec::new();
                self.consumed = 0;
            }
            return Poll::Ready(Ok(()));
        }
        if self.eof {
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

/// The length of the next whole record, header included.
fn record_len(bytes: &[u8]) -> Option<usize> {
    let header = bytes.get(..RECORD_HEADER_LEN)?;
    let len = RECORD_HEADER_LEN + usize::from(u16::from_be_bytes([header[3], header[4]]));
    (bytes.len() >= len).then_some(len)
}

impl<IO, C, S> AsyncRead for TlsStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if this.raw_read {
            return this.poll_read_raw(cx, buf);
        }
        loop {
            let unfilled = buf.initialize_unfilled();
            match this.conn.reader().read(unfilled) {
                Ok(read) => {
                    buf.advance(read);
                    return Poll::Ready(Ok(()));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                // A connection closed without close_notify: the streams above it end their own
                // frames, so a cut-off stream is an end like any other.
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    return Poll::Ready(Ok(()));
                }
                Err(error) => return Poll::Ready(Err(error)),
            }
            // Reading never writes: a write from here would take the socket's write wakeup from a
            // blocked writer. An answer rustls owes the peer (a key update's) goes out with the
            // next write.
            if this.feed().map_err(io::Error::from)? {
                continue;
            }
            if this.eof {
                return Poll::Ready(Ok(()));
            }
            ready!(this.poll_fill(cx))?;
        }
    }
}

impl<IO, C, S> AsyncWrite for TlsStream<IO, C>
where
    IO: AsyncRead + AsyncWrite + Unpin,
    C: DerefMut + Deref<Target = ConnectionCommon<S>> + Unpin,
    S: SideData,
{
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.raw_write {
            return Pin::new(&mut this.io).poll_write(cx, buf);
        }
        let mut written = 0;
        while written < buf.len() {
            written += this.conn.writer().write(&buf[written..])?;
            let mut blocked = false;
            while this.conn.wants_write() {
                match this.poll_write_tls(cx) {
                    Poll::Ready(result) => result?,
                    Poll::Pending => {
                        blocked = true;
                        break;
                    }
                }
            }
            match (written, blocked) {
                (0, true) => return Poll::Pending,
                (written, true) => return Poll::Ready(Ok(written)),
                (_, false) => {}
            }
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.raw_write {
            ready!(this.poll_write_tls(cx))?;
        }
        Pin::new(&mut this.io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if !this.raw_write {
            if !this.sent_close {
                this.conn.send_close_notify();
                this.sent_close = true;
            }
            ready!(this.poll_write_tls(cx))?;
        }
        Pin::new(&mut this.io).poll_shutdown(cx)
    }
}

/// Lets rustls's synchronous `write_tls` write to an async stream.
struct PollWriter<'a, 'b, IO> {
    io: &'a mut IO,
    cx: &'a mut Context<'b>,
}

impl<IO: AsyncWrite + Unpin> io::Write for PollWriter<'_, '_, IO> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match Pin::new(&mut *self.io).poll_write(self.cx, buf) {
            Poll::Ready(result) => result,
            Poll::Pending => Err(io::ErrorKind::WouldBlock.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use overlay_core::cdn_certificate;
    use rustls::{
        Connection, ServerConfig, ServerConnection,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    };
    use shared::DomainName;

    use super::*;

    #[test]
    fn test_record_len_waits_for_the_whole_record() {
        assert_eq!(record_len(&[0x17, 3, 3, 0]), None);
        assert_eq!(record_len(&[0x17, 3, 3, 0, 2, 9]), None);
        assert_eq!(record_len(&[0x17, 3, 3, 0, 2, 9, 9, 0x17]), Some(7));
    }

    const NAME: &str = "cdn.groupn.test";

    fn server_config(
        groups: Option<Vec<&'static dyn SupportedKxGroup>>,
    ) -> (ServerConfig, RootCertStore) {
        let domain: DomainName = NAME.parse().unwrap();
        let (key, certificate) = cdn_certificate(&domain).unwrap();
        let certificate = CertificateDer::from_pem_slice(certificate.as_str().as_bytes()).unwrap();
        let key = PrivateKeyDer::from_pem_slice(key.expose_text().as_bytes()).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(certificate.clone()).unwrap();
        let mut provider = provider();
        if let Some(groups) = groups {
            provider.kx_groups = groups;
        }
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        (config, roots)
    }

    /// Moves every pending TLS byte from one side to the other.
    fn step(from: &mut Connection, to: &mut Connection) -> Result<(), rustls::Error> {
        let mut wire = Vec::new();
        while from.wants_write() {
            from.write_tls(&mut wire).unwrap();
        }
        let mut rest = wire.as_slice();
        while !rest.is_empty() {
            to.read_tls(&mut rest).unwrap();
            to.process_new_packets()?;
        }
        Ok(())
    }

    #[test]
    fn test_cdn_connection_completes_with_a_compressed_certificate() {
        let (server, roots) = server_config(None);
        assert!(!server.cert_compressors.is_empty());
        let client = cdn_connection(NAME, Arc::new(roots)).unwrap();
        let mut client = Connection::Client(client);
        let mut server = Connection::Server(ServerConnection::new(Arc::new(server)).unwrap());
        for _ in 0..4 {
            step(&mut client, &mut server).unwrap();
            step(&mut server, &mut client).unwrap();
        }
        assert!(!client.is_handshaking() && !server.is_handshaking());
        assert_eq!(client.alpn_protocol(), Some(&b"http/1.1"[..]));
        assert_eq!(
            client
                .negotiated_key_exchange_group()
                .map(|group| group.name()),
            Some(rustls::NamedGroup::X25519MLKEM768)
        );
        let Connection::Server(server) = &server else {
            unreachable!()
        };
        assert_eq!(server.server_name(), Some(NAME));
    }

    #[test]
    fn test_plain_connection_checks_the_certificate_for_its_name() {
        for (name, accepted) in [(NAME, true), ("other.groupn.test", false)] {
            let (server, roots) = server_config(None);
            let client = plain_connection(name, Arc::new(roots)).unwrap();
            let mut client = Connection::Client(client);
            let mut server = Connection::Server(ServerConnection::new(Arc::new(server)).unwrap());
            let mut result = Ok(());
            for _ in 0..4 {
                result = result
                    .and_then(|()| step(&mut client, &mut server))
                    .and_then(|()| step(&mut server, &mut client));
            }
            assert_eq!(
                result.is_ok() && !client.is_handshaking(),
                accepted,
                "{name}"
            );
        }
        let roots = Arc::new(RootCertStore::empty());
        assert!(plain_connection("1.1.1.1", roots).is_ok());
    }

    #[test]
    fn test_cdn_connection_refuses_a_hello_retry_request() {
        let groups: Vec<&'static dyn SupportedKxGroup> = vec![kx_group::SECP256R1];
        let (server, roots) = server_config(Some(groups));
        let client = cdn_connection(NAME, Arc::new(roots)).unwrap();
        let mut client = Connection::Client(client);
        let mut server = Connection::Server(ServerConnection::new(Arc::new(server)).unwrap());
        let mut failed = None;
        for _ in 0..4 {
            if let Err(error) = step(&mut client, &mut server).and(step(&mut server, &mut client)) {
                failed = Some(error);
                break;
            }
        }
        assert!(failed.is_some(), "the client accepted a retry");
    }

    #[test]
    fn test_provider_offers_chromes_groups_in_order() {
        let groups: Vec<_> = provider()
            .kx_groups
            .iter()
            .map(|group| group.name())
            .collect();
        assert_eq!(
            groups,
            [
                rustls::NamedGroup::X25519MLKEM768,
                rustls::NamedGroup::X25519
            ]
        );
    }
}

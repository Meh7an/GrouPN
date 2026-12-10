//! One REALITY connection: dial the target, read the ClientHello, then either finish the
//! handshake with the target's own ServerHello, our key share and the target's record sizes, or
//! relay the client to the target unchanged. Authenticated clients then speak VLESS + Vision.

use std::{
    fmt, io,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime},
};

use rustls::{
    CipherSuite, ServerConfig, ServerConnection,
    crypto::{CryptoProvider, aws_lc_rs},
    reality::{FlightPlan, PreparedServerHello},
    version::TLS13,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional, copy_bidirectional_with_sizes},
    net::{TcpStream, lookup_host},
    time::timeout,
};

use crate::{
    auth::{Keys, Rejection},
    cert::Identity,
    record::{read_flight, read_handshake_message},
    target::{DIAL_TIMEOUT, Target},
    tls::{HandshakeError, TlsStream},
    vision::VisionServer,
    vless::{self, Command, Destination},
};

const VISION: &str = "xtls-rprx-vision";
/// Where the hub's wgframe listens; requests for it can be served in-process.
pub const FRAME_ADDRESS: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 7001);
/// The target sends its whole first flight at once; a layout it has not finished by then is
/// not copied.
const FLIGHT_TIMEOUT: Duration = Duration::from_millis(500);
const COPY_BUFFER: usize = 64 * 1024;
const MAX_REQUEST: usize = 512;
/// Record overhead the fork's flight plan counts: header, content type and AEAD tag.
const RECORD_OVERHEAD: usize = 22;
const ENCRYPTED_EXTENSIONS_LEN: usize = 6;
const CERTIFICATE_VERIFY_LEN: usize = 4 + 2 + 2 + 64;

/// Why a connection went to the target instead of the REALITY handshake.
#[derive(Debug, Clone, PartialEq)]
pub enum Fallback {
    NotTls,
    TargetSpokeFirst,
    Rejected(Rejection),
    TargetHello,
    TargetUnsupported(rustls::Error),
}

/// The result of one accepted connection.
#[derive(Debug)]
pub enum Accepted {
    /// An authenticated client whose handshake is complete; `flight` is the target's record
    /// layout our first flight copied, when it fitted.
    Reality {
        stream: Box<TlsStream<TcpStream>>,
        flight: Option<Vec<usize>>,
    },
    /// The relay to the target has ended.
    Relayed(Fallback),
}

/// Why a connection failed before it could be relayed or completed.
#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    TargetDial(io::Error),
    Tls(rustls::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "i/o: {error}"),
            Self::TargetDial(error) => write!(f, "the target: {error}"),
            Self::Tls(error) => write!(f, "tls: {error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rustls::Error> for Error {
    fn from(error: rustls::Error) -> Self {
        Self::Tls(error)
    }
}

impl From<HandshakeError> for Error {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Io(error) => Self::Io(error),
            HandshakeError::Tls(error) => Self::Tls(error),
        }
    }
}

/// Where wgframe streams go.
#[derive(Debug, Clone)]
pub enum Frame {
    /// Over TCP to wgframe on [`FRAME_ADDRESS`], as sing-box does today.
    Loopback,
    /// Into wgframe's stream handling in this process.
    InProcess(wgframe::ServerConfig),
}

/// The server's settings.
#[derive(Debug)]
pub struct Config {
    pub keys: Keys,
    pub target: Target,
    pub users: Vec<[u8; 16]>,
    pub frame: Frame,
}

/// A REALITY server's shared state.
#[derive(Debug)]
pub struct Server {
    keys: Keys,
    target: Target,
    users: Vec<[u8; 16]>,
    frame: Frame,
    identity: Identity,
    provider: Arc<CryptoProvider>,
    tls: ServerConfig,
}

impl Server {
    /// A server with a fresh Ed25519 identity.
    ///
    /// # Errors
    /// When the key cannot be generated or rustls refuses the configuration.
    pub fn new(config: Config) -> Result<Self, Error> {
        let identity =
            Identity::generate().map_err(|_| Error::Tls(rustls::Error::FailedToGetRandomBytes))?;
        let provider = Arc::new(aws_lc_rs::default_provider());
        let tls = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])?
            .with_no_client_auth()
            .with_cert_resolver(identity.resolver(&[0; 32]));
        Ok(Self {
            keys: config.keys,
            target: config.target,
            users: config.users,
            frame: config.frame,
            identity,
            provider,
            tls,
        })
    }

    /// Runs the handshake or the relay for one client connection.
    ///
    /// # Errors
    /// When the target cannot be dialled, a socket fails, or an authenticated client's
    /// handshake fails.
    pub async fn accept(&self, mut client: TcpStream) -> Result<Accepted, Error> {
        let _ = client.set_nodelay(true);
        let mut target = self.target.dial().await.map_err(Error::TargetDial)?;
        let mut raw = Vec::new();
        let hello = tokio::select! {
            hello = read_handshake_message(&mut client, &mut raw) => hello?,
            _ = target.readable() => {
                return relay(client, target, &raw, &[], Fallback::TargetSpokeFirst).await;
            }
        };
        let Some(hello) = hello else {
            return relay(client, target, &raw, &[], Fallback::NotTls).await;
        };
        let authenticated = match self.keys.authenticate(&hello, SystemTime::now()) {
            Ok(authenticated) => authenticated,
            Err(rejection) => {
                return relay(client, target, &raw, &[], Fallback::Rejected(rejection)).await;
            }
        };
        target.write_all(&raw).await?;
        let mut target_raw = Vec::new();
        let server_hello = timeout(
            DIAL_TIMEOUT,
            read_handshake_message(&mut target, &mut target_raw),
        )
        .await
        .map_err(|_| Error::TargetDial(io::ErrorKind::TimedOut.into()))??;
        let Some(server_hello) = server_hello else {
            return relay(client, target, &[], &target_raw, Fallback::TargetHello).await;
        };
        let prepared = match PreparedServerHello::new(&hello, &server_hello, &self.provider) {
            Ok(prepared) => prepared,
            Err(error) => {
                let fallback = Fallback::TargetUnsupported(error);
                return relay(client, target, &[], &target_raw, fallback).await;
            }
        };
        let lengths = match timeout(FLIGHT_TIMEOUT, read_flight(&mut target, &mut target_raw)).await
        {
            Ok(Ok(lengths)) => lengths,
            Ok(Err(_)) | Err(_) => None,
        };
        drop(target);
        let flight = lengths.filter(|lengths| self.fits(lengths, prepared.cipher_suite()));
        let prepared = match flight
            .as_deref()
            .map(|lengths| FlightPlan::new(lengths, None))
        {
            Some(Ok(plan)) => prepared.with_flight_plan(plan),
            Some(Err(_)) | None => prepared,
        };
        let mut tls = self.tls.clone();
        tls.cert_resolver = self.identity.resolver(&authenticated.auth_key);
        let connection = ServerConnection::new_reality(Arc::new(tls), prepared)?;
        let stream = TlsStream::handshake(client, connection, raw).await?;
        Ok(Accepted::Reality {
            stream: Box::new(stream),
            flight,
        })
    }

    /// Whether our first flight fits the target's record layout: EncryptedExtensions with no
    /// extensions, our certificate, an Ed25519 CertificateVerify and Finished.
    fn fits(&self, lengths: &[usize], suite: CipherSuite) -> bool {
        let finished = 4 + match suite {
            CipherSuite::TLS13_AES_256_GCM_SHA384 => 48,
            _ => 32,
        };
        let ours = [
            ENCRYPTED_EXTENSIONS_LEN,
            self.identity.certificate_message_len(),
            CERTIFICATE_VERIFY_LEN,
            finished,
        ];
        match lengths {
            [combined] => ours.iter().sum::<usize>() + RECORD_OVERHEAD <= *combined,
            [_, _, _, _] => lengths
                .iter()
                .zip(ours)
                .all(|(wire, content)| content + RECORD_OVERHEAD <= *wire),
            _ => false,
        }
    }

    /// Serves an authenticated client's VLESS request until either side ends.
    ///
    /// # Errors
    /// When the request is not one this spike serves, or a socket fails.
    pub async fn serve(
        &self,
        mut stream: TlsStream<TcpStream>,
        from: SocketAddr,
    ) -> io::Result<()> {
        let (request, leftover) = read_request(&mut stream).await?;
        if !self.users.contains(&request.uuid) || request.flow.as_deref() != Some(VISION) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "an unknown user or flow",
            ));
        }
        let Command::Tcp(destination) = request.command else {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "XUDP is M2.2's"));
        };
        let mut vision = VisionServer::new(stream, request.uuid, &leftover)?;
        if let Frame::InProcess(config) = &self.frame
            && destination == Destination::Address(FRAME_ADDRESS)
        {
            wgframe::serve_stream(vision, from, config).await;
            return Ok(());
        }
        let mut upstream = dial(&destination).await?;
        copy_bidirectional_with_sizes(&mut vision, &mut upstream, COPY_BUFFER, COPY_BUFFER).await?;
        Ok(())
    }
}

async fn read_request(stream: &mut TlsStream<TcpStream>) -> io::Result<(vless::Request, Vec<u8>)> {
    let mut buffer = Vec::new();
    loop {
        match vless::parse(&buffer) {
            Ok(Some((request, used))) => return Ok((request, buffer.split_off(used))),
            Ok(None) if buffer.len() < MAX_REQUEST => {}
            Ok(None) | Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a VLESS request",
                ));
            }
        }
        buffer.reserve(COPY_BUFFER);
        if stream.read_buf(&mut buffer).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
}

async fn dial(destination: &Destination) -> io::Result<TcpStream> {
    let address = match destination {
        Destination::Address(address) => *address,
        Destination::Domain(name, port) => lookup_host((name.as_str(), *port))
            .await?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address"))?,
    };
    let stream = timeout(DIAL_TIMEOUT, TcpStream::connect(address))
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

async fn relay(
    mut client: TcpStream,
    mut target: TcpStream,
    to_target: &[u8],
    to_client: &[u8],
    fallback: Fallback,
) -> Result<Accepted, Error> {
    target.write_all(to_target).await?;
    client.write_all(to_client).await?;
    copy_bidirectional(&mut client, &mut target).await?;
    Ok(Accepted::Relayed(fallback))
}

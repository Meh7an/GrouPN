//! One hub connection: dial the target, read the ClientHello while handing it to the target, then
//! either finish the REALITY handshake with the target's own ServerHello, our key share and the
//! target's record sizes, or relay the client to the target unchanged. Authenticated clients then
//! speak VLESS + Vision, to wgframe in this process or out to their destination.
//!
//! The CDN origin is a second listener: TLS with the origin certificate, a WebSocket on the secret
//! path, then the same VLESS request without Vision, served by the same code.

use std::{
    collections::HashMap,
    error::Error as _,
    future, io,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, SystemTime},
};

use rustls::{
    CipherSuite, ServerConfig, ServerConnection,
    crypto::{CryptoProvider, aws_lc_rs},
    reality::{FlightPlan, PreparedServerHello},
    version::TLS13,
};
use shared::{PeerName, hub::HubConfig};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, copy_bidirectional, copy_bidirectional_with_sizes},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::{sleep, timeout},
};
use tracing::{debug, info, warn};
use transport::server::{
    Command, Request, ServerTls, VISION, VlessStream, WebSocket, accept_websocket, read_request,
};

use crate::{
    auth::{Keys, Rejection, SHORT_ID_LEN},
    cdn::Origin,
    cert::Identity,
    outbound::{self, FRAME_DESTINATION, Refused, Route},
    record::{Hello, read_flight, read_handshake_message, read_hello_forwarding},
    target::{DIAL_TIMEOUT, Target},
    udp,
};

/// The target sends its whole first flight at once; a layout it has not finished by then is
/// not copied.
const FLIGHT_TIMEOUT: Duration = Duration::from_millis(500);
/// How long an authenticated client has for its handshake, and then for its VLESS request. Xray
/// sets no limit; here a client that stops holds nothing for long.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(15);
const COPY_BUFFER: usize = 64 * 1024;
/// After a failed accept (out of descriptors, say), so the loop does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
/// Record overhead the fork's flight plan counts: header, content type and AEAD tag.
const RECORD_OVERHEAD: usize = 22;
const ENCRYPTED_EXTENSIONS_LEN: usize = 6;
const CERTIFICATE_VERIFY_LEN: usize = 4 + 2 + 2 + 64;

/// Why the server could not start, or one connection ended badly. No variant carries a key, a
/// short id or a UUID.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("the config: {0}")]
    Config(&'static str),
    #[error("the target: {0}")]
    Target(#[source] io::Error),
    #[error("i/o: {0}")]
    Io(#[from] io::Error),
    #[error("tls: {0}")]
    Tls(#[from] rustls::Error),
    #[error("the handshake: {}", with_source(.0))]
    Handshake(#[from] transport::Error),
    #[error("the handshake or the request took too long")]
    Timeout,
    #[error("an unknown user")]
    UnknownUser,
    #[error("a flow this listener does not take")]
    Flow,
    #[error("reading the CDN {what} file")]
    CdnFile {
        what: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("the CDN {0} file holds no usable PEM")]
    CdnPem(&'static str),
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error("the user was removed")]
    Removed,
}

/// `transport`'s error and the rustls or socket error under it.
fn with_source(error: &transport::Error) -> String {
    match error.source() {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    }
}

/// Why a connection went to the target instead of the REALITY handshake.
#[derive(Debug, Clone, PartialEq)]
pub enum Fallback {
    NotTls,
    TargetSpokeFirst,
    Rejected(Rejection),
    TargetHello,
    TargetUnsupported(rustls::Error),
}

/// What one config gives the server: the keys, the users, the target, wgframe's settings and the
/// CDN origin when there is one.
pub struct Settings {
    listen: SocketAddr,
    keys: Keys,
    users: HashMap<[u8; 16], PeerName>,
    target: Target,
    frame: wgframe::ServerConfig,
    /// The hub's WireGuard, the one loopback destination XUDP may reach.
    wireguard: SocketAddr,
    cdn: Option<Origin>,
    /// On, except in tests and `hub/bench/bench.sh`'s build (feature `bench`), whose peers
    /// all listen on loopback.
    pub(crate) refuse_local: bool,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("listen", &self.listen)
            .field("keys", &self.keys)
            .field("users", &self.users.values().collect::<Vec<_>>())
            .field("target", &self.target)
            .field("frame", &self.frame)
            .field("cdn", &self.cdn)
            .finish()
    }
}

impl Settings {
    /// Builds the settings, reading the CDN origin's certificate and key files, and resolves the
    /// target.
    ///
    /// # Errors
    /// [`Error::Config`] for a config that cannot serve (see [`check`]); [`Error::Target`] when
    /// the target's name has no IPv4 address; the CDN errors of [`check`].
    pub async fn new(config: &HubConfig) -> Result<Self, Error> {
        let (keys, users) = keys_and_users(config)?;
        let cdn = config.cdn.as_ref().map(Origin::load).transpose()?;
        let target = Target::new(&config.target.host, config.target.port)
            .await
            .map_err(Error::Target)?;
        Ok(Self {
            listen: config.listen,
            keys,
            users,
            target,
            frame: wgframe::ServerConfig::new(FRAME_DESTINATION, config.wireguard),
            wireguard: config.wireguard,
            cdn,
            refuse_local: !cfg!(feature = "bench"),
        })
    }

    /// The address the REALITY listener binds.
    pub fn listen(&self) -> SocketAddr {
        self.listen
    }

    /// The address the CDN origin's listener binds; none when the config has no CDN section.
    pub fn cdn_listen(&self) -> Option<SocketAddr> {
        self.cdn.as_ref().map(|origin| origin.listen)
    }

    /// How many users the settings accept.
    pub fn user_count(&self) -> usize {
        self.users.len()
    }
}

/// Checks a config as the server would load it, without resolving the target or binding.
///
/// # Errors
/// [`Error::Config`] when the private key is not an X25519 key, there is no short id, two users
/// share a name or a UUID, or the CDN section's port is 0; [`Error::CdnFile`] when the CDN's
/// certificate or key file cannot be read, [`Error::CdnPem`] when one holds no usable PEM, and
/// [`Error::Tls`] when rustls refuses the pair.
pub fn check(config: &HubConfig) -> Result<(), Error> {
    keys_and_users(config)?;
    config.cdn.as_ref().map(Origin::load).transpose()?;
    Ok(())
}

fn keys_and_users(config: &HubConfig) -> Result<(Keys, HashMap<[u8; 16], PeerName>), Error> {
    if config.short_ids.is_empty() {
        return Err(Error::Config("no short id"));
    }
    let short_ids: Vec<[u8; SHORT_ID_LEN]> = config
        .short_ids
        .iter()
        .map(|id| *id.expose_bytes())
        .collect();
    let keys = Keys::new(
        config.private_key.expose_bytes(),
        short_ids,
        config.server_name.to_string(),
        config.max_time_difference_secs.map(Duration::from_secs),
    )
    .map_err(|_| Error::Config("the private key is not an X25519 key"))?;
    let mut users = HashMap::new();
    for user in &config.users {
        if users.values().any(|name| name == &user.name) {
            return Err(Error::Config("two users share a name"));
        }
        if users
            .insert(*user.uuid.expose_bytes(), user.name.clone())
            .is_some()
        {
            return Err(Error::Config("two users share a UUID"));
        }
    }
    Ok((keys, users))
}

/// The result of one accepted connection.
#[derive(Debug)]
pub(crate) enum Accepted {
    /// An authenticated client whose handshake is complete; `flight` is the target's record
    /// layout our first flight copied, when it fitted.
    Reality {
        stream: Box<ServerTls<TcpStream>>,
        flight: Option<Vec<usize>>,
    },
    /// The relay to the target has ended.
    Relayed(Fallback),
}

/// The hub's REALITY server: its settings, which a reload replaces, and its Ed25519 identity.
#[derive(Debug)]
pub struct Server {
    settings: watch::Sender<Arc<Settings>>,
    identity: Identity,
    provider: Arc<CryptoProvider>,
    tls: ServerConfig,
}

impl Server {
    /// A server with a fresh Ed25519 identity.
    ///
    /// # Errors
    /// When the key cannot be generated or rustls refuses the configuration.
    pub fn new(settings: Settings) -> Result<Self, Error> {
        let identity =
            Identity::generate().map_err(|_| Error::Tls(rustls::Error::FailedToGetRandomBytes))?;
        let provider = Arc::new(aws_lc_rs::default_provider());
        let tls = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])?
            .with_no_client_auth()
            .with_cert_resolver(identity.resolver(&[0; 32]));
        Ok(Self {
            settings: watch::Sender::new(Arc::new(settings)),
            identity,
            provider,
            tls,
        })
    }

    /// Serves new connections with `settings` from now on. Live connections keep going, except
    /// those of users `settings` no longer has, which close.
    pub fn reload(&self, settings: Settings) {
        self.settings.send_replace(Arc::new(settings));
    }

    /// Accepts REALITY connections on `listener` until the task is dropped.
    pub async fn run(self: Arc<Self>, listener: TcpListener) {
        accept_loop(listener, |stream, from| {
            Arc::clone(&self).handle(stream, from)
        })
        .await;
    }

    /// Accepts CDN connections on `listener` until the task is dropped. Settings with no CDN
    /// section close every connection at once.
    pub async fn run_cdn(self: Arc<Self>, listener: TcpListener) {
        accept_loop(listener, |stream, from| {
            Arc::clone(&self).handle_cdn(stream, from)
        })
        .await;
    }

    /// Runs one connection to its end and logs how it went.
    pub async fn handle(self: Arc<Self>, client: TcpStream, from: SocketAddr) {
        match self.accept(client).await {
            Ok(Accepted::Reality { stream, flight }) => {
                debug!(%from, ?flight, "REALITY handshake done");
                self.serve(*stream, from).await;
            }
            // A REALITY client's seal opened: its short id or clock is wrong.
            Ok(Accepted::Relayed(Fallback::Rejected(
                rejection @ (Rejection::ShortId | Rejection::Time),
            ))) => info!(%from, reason = %rejection, "a REALITY client was relayed"),
            Ok(Accepted::Relayed(Fallback::TargetUnsupported(error))) => {
                warn!(%from, %error, "the target's ServerHello cannot carry REALITY; relayed");
            }
            Ok(Accepted::Relayed(fallback)) => debug!(%from, ?fallback, "relayed to the target"),
            Err(error @ Error::Target(_)) => warn!(%from, %error, "the target failed"),
            Err(error) => debug!(%from, %error, "the connection failed"),
        }
    }

    /// Runs one CDN connection to its end and logs how it went. Failures before the VLESS request
    /// are what any scanner of the origin port causes, so they are logged for debugging only.
    pub async fn handle_cdn(self: Arc<Self>, client: TcpStream, from: SocketAddr) {
        match self.accept_cdn(client).await {
            Ok(socket) => self.serve_cdn(socket, from).await,
            Err(error) => debug!(%from, %error, "a CDN connection failed"),
        }
    }

    /// Runs TLS and the WebSocket upgrade for one CDN connection, with the settings of now.
    pub(crate) async fn accept_cdn(
        &self,
        client: TcpStream,
    ) -> Result<WebSocket<ServerTls<TcpStream>>, Error> {
        let settings = Arc::clone(&self.settings.borrow());
        let Some(origin) = &settings.cdn else {
            return Err(Error::Config("the CDN origin is off"));
        };
        let _ = client.set_nodelay(true);
        let connection = ServerConnection::new(Arc::clone(&origin.tls))?;
        let upgraded = async {
            let tls = ServerTls::accept(client, connection).await?;
            Ok::<_, Error>(accept_websocket(tls, &origin.path).await?)
        };
        timeout(CLIENT_TIMEOUT, upgraded)
            .await
            .map_err(|_| Error::Timeout)?
    }

    /// Runs the handshake or the relay for one client connection, with the settings of now.
    pub(crate) async fn accept(&self, client: TcpStream) -> Result<Accepted, Error> {
        let settings = Arc::clone(&self.settings.borrow());
        let mut client = client;
        let _ = client.set_nodelay(true);
        let mut target = settings.target.dial().await.map_err(Error::Target)?;
        let mut raw = Vec::new();
        let hello = match read_hello_forwarding(&mut client, &mut target, &mut raw).await? {
            Hello::Message(hello) => hello,
            Hello::NotTls => return relay(client, target, &[], Fallback::NotTls).await,
            Hello::TargetSpoke => {
                return relay(client, target, &[], Fallback::TargetSpokeFirst).await;
            }
        };
        let authenticated = match settings.keys.authenticate(&hello, SystemTime::now()) {
            Ok(authenticated) => authenticated,
            Err(rejection) => {
                return relay(client, target, &[], Fallback::Rejected(rejection)).await;
            }
        };
        let mut target_raw = Vec::new();
        let server_hello = timeout(
            DIAL_TIMEOUT,
            read_handshake_message(&mut target, &mut target_raw),
        )
        .await
        .map_err(|_| Error::Target(io::ErrorKind::TimedOut.into()))??;
        let Some(server_hello) = server_hello else {
            return relay(client, target, &target_raw, Fallback::TargetHello).await;
        };
        let prepared = match PreparedServerHello::new(&hello, &server_hello, &self.provider) {
            Ok(prepared) => prepared,
            Err(error) => {
                let fallback = Fallback::TargetUnsupported(error);
                return relay(client, target, &target_raw, fallback).await;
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
        let stream = timeout(
            CLIENT_TIMEOUT,
            ServerTls::handshake(client, connection, raw),
        )
        .await
        .map_err(|_| Error::Timeout)??;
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

    /// Serves an authenticated REALITY client's VLESS request, which must carry the Vision flow,
    /// until either side ends, and logs it.
    async fn serve(&self, mut stream: ServerTls<TcpStream>, from: SocketAddr) {
        let Some((request, leftover)) = read_vless(stream.read_request(), from).await else {
            return;
        };
        let Some((settings, peer)) = self.user(&request, from) else {
            return;
        };
        let result = async {
            if request.flow.as_deref() != Some(VISION) {
                return Err(Error::Flow);
            }
            let vision = stream.into_vision(request.uuid, &leftover)?;
            self.carry(vision, &request, &peer, from, &settings).await
        }
        .await;
        log_outcome(result, &peer, from);
    }

    /// Serves a CDN client's VLESS request, which carries no flow, until either side ends, and
    /// logs it. What the WebSocket carries is the stream itself, with no Vision on it.
    async fn serve_cdn(&self, mut socket: WebSocket<ServerTls<TcpStream>>, from: SocketAddr) {
        let Some((request, leftover)) = read_vless(read_request(&mut socket), from).await else {
            return;
        };
        let Some((settings, peer)) = self.user(&request, from) else {
            return;
        };
        let result = async {
            if request.flow.is_some() {
                return Err(Error::Flow);
            }
            let stream = VlessStream::new(socket, leftover);
            self.carry(stream, &request, &peer, from, &settings).await
        }
        .await;
        log_outcome(result, &peer, from);
    }

    /// The user a request names, with the settings that knew them; logs a refusal.
    fn user(&self, request: &Request, from: SocketAddr) -> Option<(Arc<Settings>, PeerName)> {
        let settings = Arc::clone(&self.settings.borrow());
        let peer = settings.users.get(&request.uuid).cloned();
        if peer.is_none() {
            info!(%from, error = %Error::UnknownUser, "a client was refused");
        }
        peer.map(|peer| (settings, peer))
    }

    /// Carries one user's request over `stream`, whatever listener it came in on: the TCP
    /// stream to its destination, or XUDP's.
    async fn carry<S>(
        &self,
        stream: S,
        request: &Request,
        peer: &PeerName,
        from: SocketAddr,
        settings: &Settings,
    ) -> Result<(), Error>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        match (request.command, &request.target) {
            (Command::Tcp, Some(destination)) => {
                self.carry_tcp(stream, request.uuid, destination, peer, from, settings)
                    .await
            }
            _ => self.carry_mux(stream, request.uuid, settings).await,
        }
    }

    /// Carries a TCP request: wgframe in this process, or out to its destination.
    async fn carry_tcp<S>(
        &self,
        stream: S,
        uuid: [u8; 16],
        destination: &transport::Target,
        peer: &PeerName,
        from: SocketAddr,
        settings: &Settings,
    ) -> Result<(), Error>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        match outbound::route(destination, settings.refuse_local).await? {
            Route::Frame => {
                info!(%peer, %from, "frame stream opened");
                let frame = settings.frame.clone();
                let work = async move {
                    wgframe::serve_stream(stream, from, &frame).await;
                    Ok(())
                };
                self.until_removed(uuid, work).await?;
                info!(%peer, %from, "frame stream closed");
            }
            Route::Dial(addresses) => {
                debug!(%peer, %destination, "exit stream");
                let work = async move {
                    let mut stream = stream;
                    let mut upstream = outbound::dial(&addresses).await?;
                    copy_bidirectional_with_sizes(
                        &mut stream,
                        &mut upstream,
                        COPY_BUFFER,
                        COPY_BUFFER,
                    )
                    .await?;
                    Ok(())
                };
                self.until_removed(uuid, work).await?;
            }
        }
        Ok(())
    }

    /// Carries XUDP, the Mux command, under [`Server::until_removed`] like the TCP streams.
    async fn carry_mux<S>(
        &self,
        stream: S,
        uuid: [u8; 16],
        settings: &Settings,
    ) -> Result<(), Error>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let work = async {
            udp::serve(stream, settings.refuse_local, settings.wireguard)
                .await
                .map_err(Error::from)
        };
        self.until_removed(uuid, work).await
    }

    /// Runs `work` until it ends or the user `uuid` is removed by a reload.
    async fn until_removed<F>(&self, uuid: [u8; 16], work: F) -> Result<(), Error>
    where
        F: Future<Output = Result<(), Error>>,
    {
        let mut settings = self.settings.subscribe();
        // The current settings are checked first: a reload between the user's lookup and this
        // subscription is not a change the subscriber would ever see.
        let removed = async move {
            loop {
                if !settings.borrow_and_update().users.contains_key(&uuid) {
                    return;
                }
                if settings.changed().await.is_err() {
                    future::pending::<()>().await;
                }
            }
        };
        tokio::select! {
            result = work => result,
            () = removed => Err(Error::Removed),
        }
    }
}

/// Spawns `handle` for every connection `listener` accepts.
async fn accept_loop<F, H>(listener: TcpListener, handle: F)
where
    F: Fn(TcpStream, SocketAddr) -> H,
    H: Future<Output = ()> + Send + 'static,
{
    loop {
        match listener.accept().await {
            Ok((stream, from)) => {
                tokio::spawn(handle(stream, from));
            }
            Err(error) => {
                warn!(%error, "accept failed");
                sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

/// Reads a client's VLESS request within [`CLIENT_TIMEOUT`]; logs why there is none.
async fn read_vless<F>(read: F, from: SocketAddr) -> Option<(Request, Vec<u8>)>
where
    F: Future<Output = io::Result<(Request, Vec<u8>)>>,
{
    match timeout(CLIENT_TIMEOUT, read).await {
        Ok(Ok(request)) => Some(request),
        Ok(Err(error)) => {
            info!(%from, %error, "an authenticated client sent no request");
            None
        }
        Err(_) => {
            info!(%from, error = %Error::Timeout, "an authenticated client sent no request");
            None
        }
    }
}

/// Logs how one user's stream ended: refusals and removals plainly, the rest for debugging.
fn log_outcome(result: Result<(), Error>, peer: &PeerName, from: SocketAddr) {
    match result {
        Ok(()) => {}
        Err(error @ (Error::Refused(_) | Error::Flow | Error::Removed)) => {
            info!(%peer, %from, %error, "a request was refused or closed");
        }
        Err(error) => debug!(%peer, %from, %error, "a stream ended with an error"),
    }
}

async fn relay(
    mut client: TcpStream,
    mut target: TcpStream,
    to_client: &[u8],
    fallback: Fallback,
) -> Result<Accepted, Error> {
    client.write_all(to_client).await?;
    copy_bidirectional(&mut client, &mut target).await?;
    Ok(Accepted::Relayed(fallback))
}

#[cfg(test)]
mod tests {
    use shared::hub::{HubTarget, HubUser};

    use super::*;

    fn config() -> HubConfig {
        HubConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            server_name: "www.example.com".parse().unwrap(),
            target: HubTarget {
                host: "127.0.0.1".parse().unwrap(),
                port: 443,
            },
            private_key: shared::RealityPrivateKey::from_bytes([3; 32]),
            short_ids: vec!["0123456789abcdef".parse().unwrap()],
            max_time_difference_secs: None,
            wireguard: "127.0.0.1:51820".parse().unwrap(),
            users: vec![
                HubUser {
                    name: "desk-01".parse().unwrap(),
                    uuid: "6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b".parse().unwrap(),
                },
                HubUser {
                    name: "phone-03".parse().unwrap(),
                    uuid: "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9".parse().unwrap(),
                },
            ],
            cdn: None,
        }
    }

    #[test]
    fn test_check_accepts_a_config_and_refuses_duplicates_and_no_short_id() {
        assert!(check(&config()).is_ok());
        let mut same_uuid = config();
        same_uuid.users[1].uuid = same_uuid.users[0].uuid.clone();
        assert!(matches!(check(&same_uuid), Err(Error::Config(_))));
        let mut same_name = config();
        same_name.users[1].name = same_name.users[0].name.clone();
        assert!(matches!(check(&same_name), Err(Error::Config(_))));
        let mut no_id = config();
        no_id.short_ids.clear();
        assert!(matches!(check(&no_id), Err(Error::Config(_))));
    }

    #[tokio::test]
    async fn test_settings_hold_the_users_and_listener() {
        let settings = Settings::new(&config()).await.unwrap();
        assert_eq!(settings.user_count(), 2);
        assert_eq!(settings.listen(), "127.0.0.1:0".parse().unwrap());
        let debug = format!("{settings:?}");
        assert!(debug.contains("desk-01"), "{debug}");
        assert!(!debug.contains("111, 28, 42"), "{debug}");
    }
}

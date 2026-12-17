//! The hub against our own `transport` client, plain probes and (with `SING_BOX_BIN`) sing-box's
//! client, with local targets: a rustls TLS 1.3 server, and scripted targets for the handshake
//! edge cases. No network. Every peer listens on loopback, so loopback destinations are allowed
//! here except where a test checks the refusal.

use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use aws_lc_rs::{
    agreement::{PrivateKey, X25519},
    encoding::{AsDer, Pkcs8V1Der},
    rand,
    rsa::{KeyPair as RsaKeyPair, KeySize},
};
use overlay_core::{CdnExit, RealityExit, TransportConfig, cdn_certificate};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, ServerConfig,
    ServerConnection, SignatureScheme, StreamOwned,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::aws_lc_rs::default_provider,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
    version::TLS13,
};
use shared::{
    DomainName, Exit, Host, RealityPrivateKey, RealityPublicKey, ShortId, VlessUuid,
    hub::{HubCdn, HubConfig, HubTarget, HubUser},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinHandle,
    time::{sleep, timeout},
};
use transport::Client;

use crate::{
    auth::Rejection,
    cdn::Origin,
    hello,
    server::{Accepted, Error, Fallback, Legs, Server, Settings},
    target::{HUNG, Health, Target, Tuning},
};

const SERVER_NAME: &str = "www.example.com";
const TLS_NAME: &str = "tls.groupn.test";
const SHORT_ID: [u8; 8] = [0x5a, 1, 2, 3, 4, 5, 6, 7];
const USER: [u8; 16] = [7; 16];
const ECHO_SIZE: usize = 4 * 1024 * 1024;
const HRR_RANDOM: [u8; 32] = [
    0xcf, 0x21, 0xad, 0x74, 0xe5, 0x9a, 0x61, 0x11, 0xbe, 0x1d, 0x8c, 0x02, 0x1e, 0x65, 0xb8, 0x91,
    0xc2, 0xa2, 0x11, 0x16, 0x7a, 0xbb, 0x8c, 0x5e, 0x07, 0x9e, 0x09, 0xe2, 0xc8, 0xa8, 0x33, 0x9c,
];

#[derive(Debug)]
struct Fixed(Arc<CertifiedKey>);

impl ResolvesServerCert for Fixed {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

/// A placeholder of a real certificate's size; no client here checks it.
fn target_certificate() -> Vec<u8> {
    let mut der = vec![0x30, 0x82, 0x04, 0x00];
    der.resize(4 + 0x400, 0x5c);
    der
}

/// A blocking TLS server on loopback with `config`, echoing or only reading; its address.
fn serve_tls(config: Arc<ServerConfig>, echo: bool) -> SocketAddr {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        while let Ok((socket, _)) = listener.accept() {
            let config = Arc::clone(&config);
            thread::spawn(move || {
                let connection = ServerConnection::new(config).unwrap();
                let mut stream = StreamOwned::new(connection, socket);
                let mut buffer = vec![0; 64 * 1024];
                while let Ok(read) = stream.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    if echo
                        && (stream.write_all(&buffer[..read]).is_err() || stream.flush().is_err())
                    {
                        break;
                    }
                }
            });
        }
    });
    address
}

/// A TLS 1.3 server with an RSA key, whose signatures all have one length, and
/// [`target_certificate`]: the REALITY target.
fn rustls_target() -> SocketAddr {
    let provider = Arc::new(default_provider());
    let pkcs8: Pkcs8V1Der<'_> = RsaKeyPair::generate(KeySize::Rsa2048)
        .unwrap()
        .as_der()
        .unwrap();
    let key = provider
        .key_provider
        .load_private_key(PrivateKeyDer::Pkcs8(pkcs8.as_ref().to_vec().into()))
        .unwrap();
    let certified = CertifiedKey::new(vec![CertificateDer::from(target_certificate())], key);
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Fixed(Arc::new(certified))));
    serve_tls(Arc::new(config), false)
}

/// A TLS 1.3 echo server for `TLS_NAME`, and the roots that trust it.
fn tls_echo() -> (SocketAddr, RootCertStore) {
    let (key, certificate) = cdn_certificate(&TLS_NAME.parse().unwrap()).unwrap();
    let certificate = CertificateDer::from_pem_slice(certificate.as_str().as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.expose_text().as_bytes()).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone()).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    (serve_tls(Arc::new(config), true), roots)
}

/// A TCP echo server, and how many connections it has taken.
async fn echo_tcp() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    (address, accepted)
}

/// Sends `ECHO_SIZE` patterned bytes through `stream`, ends the upload, and expects them back.
async fn echoes<S: AsyncRead + AsyncWrite + Send + Unpin + 'static>(stream: S) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let sent: Vec<u8> = (0..ECHO_SIZE).map(|i| (i * 31 + i / 7) as u8).collect();
    let expected = sent.clone();
    let writing = tokio::spawn(async move {
        writer.write_all(&sent).await.unwrap();
        writer.shutdown().await.unwrap();
        writer
    });
    let mut got = vec![0; ECHO_SIZE];
    tokio::time::timeout(Duration::from_secs(60), reader.read_exact(&mut got))
        .await
        .expect("the echo came back in time")
        .unwrap();
    assert!(got == expected, "the echo differed");
    let _writer = writing.await.unwrap();
}

/// What a scripted target answers a ClientHello with.
#[derive(Debug, Clone, Copy)]
enum Script {
    /// A TLS 1.3 X25519 ServerHello, a ChangeCipherSpec and encrypted records of these lengths.
    Tls13(&'static [usize]),
    HelloRetryRequest,
    Tls12,
}

fn record(kind: u8, fragment: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 3, 3];
    out.extend((fragment.len() as u16).to_be_bytes());
    out.extend(fragment);
    out
}

fn extension(kind: u16, body: &[u8]) -> Vec<u8> {
    let mut out = kind.to_be_bytes().to_vec();
    out.extend((body.len() as u16).to_be_bytes());
    out.extend(body);
    out
}

fn server_hello(session_id: &[u8], script: Script) -> Vec<u8> {
    let mut random = [0; 32];
    rand::fill(&mut random).unwrap();
    let mut share = vec![0, 0x1d, 0, 32];
    share.extend(random);
    let tls13 = extension(0x002b, &[3, 4]);
    let (random, suite, extensions) = match script {
        Script::Tls13(_) => (
            random,
            0x1301_u16,
            [tls13, extension(0x0033, &share)].concat(),
        ),
        Script::HelloRetryRequest => (
            HRR_RANDOM,
            0x1301,
            [tls13, extension(0x0033, &[0, 0x1d])].concat(),
        ),
        Script::Tls12 => (random, 0xc02f, extension(0xff01, &[0])),
    };
    let mut body = vec![3, 3];
    body.extend(random);
    body.push(session_id.len() as u8);
    body.extend(session_id);
    body.extend(suite.to_be_bytes());
    body.push(0);
    body.extend((extensions.len() as u16).to_be_bytes());
    body.extend(extensions);
    let mut message = vec![2];
    message.extend(&(body.len() as u32).to_be_bytes()[1..]);
    message.extend(body);
    message
}

async fn scripted_target(script: Script) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut wire = Vec::new();
                let message = loop {
                    if wire.len() >= 5 {
                        let len = 5 + usize::from(u16::from_be_bytes([wire[3], wire[4]]));
                        if wire.len() >= len {
                            break wire[5..len].to_vec();
                        }
                    }
                    let mut chunk = [0; 4096];
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => wire.extend(&chunk[..read]),
                    }
                };
                let Some(hello) = hello::parse(&message) else {
                    return;
                };
                let mut answer = record(22, &server_hello(hello.session_id, script));
                if let Script::Tls13(lengths) = script {
                    answer.extend(record(20, &[1]));
                    for len in lengths {
                        let mut fragment = vec![0; len - 5];
                        rand::fill(&mut fragment).unwrap();
                        answer.extend(record(23, &fragment));
                    }
                }
                let _ = stream.write_all(&answer).await;
                let mut sink = [0; 1024];
                while stream.read(&mut sink).await.is_ok_and(|read| read > 0) {}
            });
        }
    });
    address
}

struct Lab {
    address: SocketAddr,
    target: SocketAddr,
    public_key: [u8; 32],
    config: HubConfig,
    server: Arc<Server>,
    outcomes: mpsc::UnboundedReceiver<Result<Accepted, Error>>,
}

/// How a lab's server takes its connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Reports what each connection's accept came to, and serves nothing.
    Report,
    /// Serves every connection as `groupn-hub` does; loopback destinations allowed.
    Serve,
    /// As `Serve`, refusing loopback destinations as the hub does.
    ServeRefusingLocal,
}

fn hub_config(target: SocketAddr, private_key: [u8; 32], wireguard: SocketAddr) -> HubConfig {
    HubConfig {
        listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        server_name: SERVER_NAME.parse().unwrap(),
        target: HubTarget {
            host: target.ip().to_string().parse().unwrap(),
            port: target.port(),
        },
        private_key: RealityPrivateKey::from_bytes(private_key),
        short_ids: vec![ShortId::from_bytes(SHORT_ID)],
        max_time_difference_secs: None,
        wireguard,
        cdn: None,
        users: vec![HubUser {
            name: "desk-01".parse().unwrap(),
            uuid: VlessUuid::from_bytes(USER),
        }],
    }
}

async fn settings(config: &HubConfig, refuse_local: bool) -> Settings {
    let mut settings = Settings::new(config).await.unwrap();
    settings.refuse_local = refuse_local;
    settings
}

async fn lab_with(target: SocketAddr, wireguard: SocketAddr, mode: Mode) -> Lab {
    lab_tuned(target, wireguard, mode, Tuning::default()).await
}

/// A lab whose target runs by `tuning`.
async fn lab_tuned(target: SocketAddr, wireguard: SocketAddr, mode: Mode, tuning: Tuning) -> Lab {
    let mut private_key = [0; 32];
    rand::fill(&mut private_key).unwrap();
    let public = PrivateKey::from_private_key(&X25519, &private_key)
        .unwrap()
        .compute_public_key()
        .unwrap();
    let config = hub_config(target, private_key, wireguard);
    let mut settings = settings(&config, mode == Mode::ServeRefusingLocal).await;
    settings.target = Arc::new(
        Target::with_tuning(&config.target.host, config.target.port, tuning)
            .await
            .unwrap(),
    );
    let server = Arc::new(Server::new(settings).unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, outcomes) = mpsc::unbounded_channel();
    let serving = Arc::clone(&server);
    tokio::spawn(async move {
        while let Ok((stream, from)) = listener.accept().await {
            let server = Arc::clone(&serving);
            let sender = sender.clone();
            tokio::spawn(async move {
                if mode == Mode::Report {
                    let _ = sender.send(server.accept(stream, &mut Legs::default()).await);
                } else {
                    server.handle(stream, from).await;
                }
            });
        }
    });
    Lab {
        address,
        target,
        public_key: public.as_ref().try_into().unwrap(),
        config,
        server,
        outcomes,
    }
}

async fn lab(target: SocketAddr, mode: Mode) -> Lab {
    lab_with(target, SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), mode).await
}

fn client_config(lab: &Lab, short_id: [u8; 8]) -> TransportConfig {
    let SocketAddr::V4(address) = lab.address else {
        unreachable!("the lab listens on IPv4");
    };
    TransportConfig {
        reality: RealityExit {
            server: *address.ip(),
            server_port: address.port(),
            server_name: SERVER_NAME.parse().unwrap(),
            public_key: RealityPublicKey::from_bytes(lab.public_key),
            short_id: ShortId::from_bytes(short_id),
            uuid: VlessUuid::from_bytes(USER),
            flow: "xtls-rprx-vision",
        },
        cdn: None,
    }
}

async fn connected(lab: &Lab, client: Client) -> Client {
    client
        .connect(&client_config(lab, SHORT_ID), Exit::Reality)
        .await
        .unwrap();
    client
}

#[tokio::test(flavor = "multi_thread")]
async fn test_transport_client_completes_the_reality_handshake_with_a_copied_flight() {
    let mut lab = lab(rustls_target(), Mode::Report).await;
    let client = Client::new(None);
    let connected = client
        .connect(&client_config(&lab, SHORT_ID), Exit::Reality)
        .await;
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        connected.is_ok(),
        "client: {connected:?}, server: {outcome:?}"
    );
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Reality {
                flight: Some(_),
                ..
            })
        ),
        "server: {outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unknown_short_id_is_relayed_to_the_target() {
    let mut lab = lab(rustls_target(), Mode::Report).await;
    let mut other = SHORT_ID;
    other[0] ^= 1;
    let connected = Client::new(None)
        .connect(&client_config(&lab, other), Exit::Reality)
        .await;
    assert!(connected.is_err());
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Relayed(Fallback::Rejected(Rejection::ShortId)))
        ),
        "server: {outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_vless_vision_carries_a_tcp_stream_both_ways() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let client = connected(&lab, Client::new(None)).await;
    let (echo, _) = echo_tcp().await;
    let stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    echoes(stream).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_check_answers_and_leaves_the_connected_exits_streams_running() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let client = connected(&lab, Client::new(None)).await;
    let (echo, _) = echo_tcp().await;
    let open = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();

    client
        .check(&client_config(&lab, SHORT_ID), Exit::Reality)
        .await
        .unwrap();

    echoes(open).await;
    let after = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    echoes(after).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_check_that_fails_leaves_the_connected_exit_in_place() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let client = connected(&lab, Client::new(None)).await;
    let mut other = SHORT_ID;
    other[0] ^= 1;

    let checked = client
        .check(&client_config(&lab, other), Exit::Reality)
        .await;

    assert!(checked.is_err());
    let (echo, _) = echo_tcp().await;
    let stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    echoes(stream).await;
}

/// TLS 1.3 inside the stream: both ends hand the stream over to raw TCP after the inner
/// handshake (Vision's Direct), which M0.2's spike refused.
#[tokio::test(flavor = "multi_thread")]
async fn test_vision_raw_switch_carries_inner_tls13_both_ways() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let (echo, roots) = tls_echo();
    let client = connected(&lab, Client::with_cdn_roots(None, roots)).await;
    let stream = client
        .connect_tls(&transport::Target::from(echo), TLS_NAME)
        .await
        .unwrap();
    echoes(stream).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_wgframe_in_process_carries_datagrams() {
    let wireguard = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let udp_target = wireguard.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = [0; 2048];
        while let Ok((len, from)) = wireguard.recv_from(&mut buffer).await {
            let _ = wireguard.send_to(&buffer[..len], from).await;
        }
    });
    let lab = lab_with(rustls_target(), udp_target, Mode::ServeRefusingLocal).await;
    let client = connected(&lab, Client::new(None)).await;
    let mut stream = client.open_frame().await.unwrap();
    for size in [1_usize, 148, 1420] {
        let datagram = vec![size as u8; size];
        let mut framed = (size as u16).to_be_bytes().to_vec();
        framed.extend(&datagram);
        stream.write_all(&framed).await.unwrap();
        stream.flush().await.unwrap();
        let mut back = vec![0; framed.len()];
        stream.read_exact(&mut back).await.unwrap();
        assert_eq!(back, framed, "datagram of {size} bytes");
    }
}

/// Reads until the stream ends or fails; `true` when it did within `within`.
async fn ends<S: AsyncRead + Unpin>(stream: &mut S, within: Duration) -> bool {
    let mut sink = [0; 1024];
    tokio::time::timeout(within, async {
        loop {
            match stream.read(&mut sink).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    })
    .await
    .is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_loopback_destinations_are_refused() {
    let lab = lab(rustls_target(), Mode::ServeRefusingLocal).await;
    let client = connected(&lab, Client::new(None)).await;
    let (echo, accepted) = echo_tcp().await;
    let mut stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    let _ = stream.write_all(b"hello").await;
    let _ = stream.flush().await;
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    assert_eq!(accepted.load(Ordering::Relaxed), 0);
}

async fn round_trip(stream: &mut transport::Stream) {
    stream.write_all(b"ping").await.unwrap();
    stream.flush().await.unwrap();
    let mut back = [0; 4];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"ping");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_reload_keeps_live_streams_and_closes_a_removed_users() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let client = connected(&lab, Client::new(None)).await;
    let (echo, accepted) = echo_tcp().await;
    let echo = transport::Target::from(echo);
    let mut stream = client.connect_tcp(&echo).await.unwrap();
    round_trip(&mut stream).await;
    lab.server.reload(settings(&lab.config, false).await);
    round_trip(&mut stream).await;
    let mut removed = lab.config.clone();
    removed.users.clear();
    lab.server.reload(settings(&removed, false).await);
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    if let Ok(mut again) = client.connect_tcp(&echo).await {
        let _ = again.write_all(b"x").await;
        let _ = again.flush().await;
        assert!(ends(&mut again, Duration::from_secs(5)).await);
    }
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
}

#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn browser() -> ClientConnection {
    let provider = Arc::new(default_provider());
    let config = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(&[&TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        .with_no_client_auth();
    ClientConnection::new(Arc::new(config), SERVER_NAME.try_into().unwrap()).unwrap()
}

/// Runs a plain TLS 1.3 client against `address`; the certificate it was shown, or why it
/// failed.
async fn browse(address: SocketAddr) -> Result<Vec<u8>, String> {
    let mut connection = browser();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let mut buffer = vec![0; 32 * 1024];
    while connection.is_handshaking() {
        while connection.wants_write() {
            let mut out = Vec::new();
            connection.write_tls(&mut out).unwrap();
            stream
                .write_all(&out)
                .await
                .map_err(|error| error.to_string())?;
        }
        if !connection.is_handshaking() {
            break;
        }
        let read = stream
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("closed".to_string());
        }
        let mut bytes = &buffer[..read];
        while !bytes.is_empty() {
            connection.read_tls(&mut bytes).unwrap();
            connection
                .process_new_packets()
                .map_err(|error| error.to_string())?;
        }
    }
    let certificates = connection.peer_certificates().unwrap_or_default();
    Ok(certificates
        .first()
        .map(|certificate| certificate.to_vec())
        .unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_plain_tls13_browser_gets_the_target_site() {
    let mut lab = lab(rustls_target(), Mode::Report).await;
    let direct = browse(lab.target).await;
    let relayed = browse(lab.address).await;
    assert_eq!(direct, Ok(target_certificate()));
    assert_eq!(relayed, direct);
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Relayed(Fallback::Rejected(_)))),
        "server: {outcome:?}"
    );
}

/// A TLS 1.2-only ClientHello, as an old client resuming a session sends it: a session id, two
/// ECDHE suites, SNI, groups, point formats and signature algorithms, no supported_versions.
fn tls12_client_hello() -> Vec<u8> {
    let name = [&[0, 18, 0, 0, 15][..], SERVER_NAME.as_bytes()].concat();
    let extensions = [
        extension(0x0000, &name),
        extension(0x000a, &[0, 4, 0, 0x1d, 0, 0x17]),
        extension(0x000b, &[1, 0]),
        extension(0x000d, &[0, 4, 4, 3, 8, 4]),
    ]
    .concat();
    let mut body = vec![3, 3];
    let mut random = [0; 32];
    rand::fill(&mut random).unwrap();
    body.extend(random);
    body.push(32);
    body.extend(random);
    body.extend([0, 4, 0xc0, 0x2f, 0xc0, 0x2b, 1, 0]);
    body.extend((extensions.len() as u16).to_be_bytes());
    body.extend(extensions);
    let mut message = vec![1];
    message.extend(&(body.len() as u32).to_be_bytes()[1..]);
    message.extend(body);
    let mut wire = record(22, &message);
    wire[2] = 1;
    wire
}

/// Sends `bytes` to `address` and reads until the peer closes.
async fn exchange(address: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_tls12_client_and_plain_http_get_the_target_answer() {
    let mut lab = lab(rustls_target(), Mode::Report).await;
    let hello = tls12_client_hello();
    let direct = exchange(lab.target, &hello).await;
    let relayed = exchange(lab.address, &hello).await;
    assert!(!direct.is_empty());
    assert_eq!(relayed, direct);
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Relayed(Fallback::Rejected(Rejection::NoTls13)))
        ),
        "server: {outcome:?}"
    );

    let request = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
    let direct = exchange(lab.target, request).await;
    let relayed = exchange(lab.address, request).await;
    assert!(!direct.is_empty());
    assert_eq!(relayed, direct);
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Relayed(Fallback::NotTls))),
        "server: {outcome:?}"
    );
}

/// The probe check: the same ClientHello sent direct and through the server gets records of the
/// same types and lengths back, and the relay adds little to the time to the first byte.
#[tokio::test(flavor = "multi_thread")]
async fn test_probe_sees_the_same_records_and_little_delay() {
    let mut lab = lab(rustls_target(), Mode::Report).await;
    let mut probe = Vec::new();
    browser().write_tls(&mut probe).unwrap();
    let mut shapes = Vec::new();
    let mut delays = Vec::new();
    for address in [lab.target, lab.address, lab.target, lab.address] {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let started = Instant::now();
        stream.write_all(&probe).await.unwrap();
        let mut answer = Vec::new();
        let mut first = None;
        let mut chunk = [0; 16 * 1024];
        loop {
            let read = tokio::time::timeout(Duration::from_millis(300), stream.read(&mut chunk))
                .await
                .map_or(0, Result::unwrap);
            if read == 0 {
                break;
            }
            first.get_or_insert(started.elapsed());
            answer.extend(&chunk[..read]);
        }
        let mut shape = Vec::new();
        let mut rest = &answer[..];
        while rest.len() >= 5 {
            let len = 5 + usize::from(u16::from_be_bytes([rest[3], rest[4]]));
            shape.push((rest[0], len));
            rest = &rest[len.min(rest.len())..];
        }
        shapes.push(shape);
        delays.push(first.unwrap());
    }
    assert!(!shapes[0].is_empty());
    assert_eq!(shapes[0], shapes[1]);
    assert_eq!(shapes[2], shapes[3]);
    let added = delays[3].saturating_sub(delays[2]);
    println!(
        "time to first byte: direct {:?}, relayed {:?}",
        delays[2], delays[3]
    );
    assert!(
        added < Duration::from_millis(250),
        "the relay added {added:?}"
    );
    for _ in 0..2 {
        let outcome = lab.outcomes.recv().await.unwrap();
        assert!(
            matches!(outcome, Ok(Accepted::Relayed(Fallback::Rejected(_)))),
            "server: {outcome:?}"
        );
    }
}

/// The M2.1 lab's finding: a hello cut short reaches the target as it arrives, so the target's
/// own timer (not ours) decides when the connection closes.
#[tokio::test(flavor = "multi_thread")]
async fn test_a_partial_hello_reaches_the_target_before_it_is_whole() {
    let target = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = target.local_addr().unwrap();
    let lab = lab(address, Mode::Report).await;
    let mut probe = Vec::new();
    browser().write_tls(&mut probe).unwrap();
    let mut client = TcpStream::connect(lab.address).await.unwrap();
    let (mut far, _) = target.accept().await.unwrap();
    client.write_all(&probe[..100]).await.unwrap();
    let mut got = [0; 100];
    tokio::time::timeout(Duration::from_secs(2), far.read_exact(&mut got))
        .await
        .expect("the target saw the partial hello")
        .unwrap();
    assert_eq!(got, probe[..100]);
    drop(far);
    assert!(ends(&mut client, Duration::from_secs(2)).await);
}

async fn edge_case(script: Script) -> (Result<(), transport::Error>, Accepted) {
    let mut lab = lab(scripted_target(script).await, Mode::Report).await;
    let connected = Client::new(None)
        .connect(&client_config(&lab, SHORT_ID), Exit::Reality)
        .await;
    let outcome = lab.outcomes.recv().await.unwrap().unwrap();
    (connected, outcome)
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_28_byte_encrypted_extensions_target_shapes_four_records() {
    let (connected, outcome) = edge_case(Script::Tls13(&[28, 2_000, 286, 58])).await;
    assert!(connected.is_ok(), "client: {connected:?}");
    let Accepted::Reality { flight, .. } = outcome else {
        panic!("server: {outcome:?}");
    };
    assert_eq!(flight, Some(vec![28, 2_000, 286, 58]));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_combined_flight_target_shapes_one_record() {
    let (connected, outcome) = edge_case(Script::Tls13(&[4_096])).await;
    assert!(connected.is_ok(), "client: {connected:?}");
    let Accepted::Reality { flight, .. } = outcome else {
        panic!("server: {outcome:?}");
    };
    assert_eq!(flight, Some(vec![4_096]));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_flight_too_small_for_ours_is_not_copied() {
    let (connected, outcome) = edge_case(Script::Tls13(&[28, 100, 60, 40])).await;
    assert!(connected.is_ok(), "client: {connected:?}");
    let Accepted::Reality { flight, .. } = outcome else {
        panic!("server: {outcome:?}");
    };
    assert_eq!(flight, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_hello_retry_and_tls12_targets_relay_even_authenticated_clients() {
    for script in [Script::HelloRetryRequest, Script::Tls12] {
        let (connected, outcome) = edge_case(script).await;
        assert!(connected.is_err(), "{script:?}");
        assert!(
            matches!(outcome, Accepted::Relayed(Fallback::TargetUnsupported(_))),
            "{script:?}: {outcome:?}"
        );
    }
}

const CDN_NAME: &str = "cdn.groupn.test";
const CDN_PATH: &str = "/fedcba9876543210";

/// A CDN origin's certificate and key files in a directory of their own, removed on drop.
struct CdnFiles {
    dir: PathBuf,
    certificate: PathBuf,
    key: PathBuf,
}

impl CdnFiles {
    /// Writes a new self-signed pair for `name`.
    fn new(name: &str) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "groupn-hub-cdn-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let files = Self {
            certificate: dir.join("cdn.crt"),
            key: dir.join("cdn.key"),
            dir,
        };
        files.write(name);
        files
    }

    /// Replaces the pair with a new one, as the companion does when it renews the certificate.
    fn write(&self, name: &str) {
        let (key, certificate) = cdn_certificate(&name.parse().unwrap()).unwrap();
        fs::write(&self.certificate, certificate.as_str()).unwrap();
        fs::write(&self.key, key.expose_text()).unwrap();
    }

    /// The roots that trust the certificate in the file now.
    fn roots(&self) -> RootCertStore {
        let certificate = fs::read(&self.certificate).unwrap();
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from_pem_slice(&certificate).unwrap())
            .unwrap();
        roots
    }

    fn config(&self, listen: &str) -> HubCdn {
        HubCdn {
            listen: listen.parse().unwrap(),
            path: CDN_PATH.parse().unwrap(),
            certificate: self.certificate.clone(),
            key: self.key.clone(),
        }
    }
}

impl Drop for CdnFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn test_origin_load_builds_a_tls_server_for_http_1_1_from_the_files() {
    let files = CdnFiles::new(CDN_NAME);
    let origin = Origin::load(&files.config("0.0.0.0:2053")).unwrap();
    assert_eq!(origin.listen, "0.0.0.0:2053".parse().unwrap());
    assert_eq!(origin.path, CDN_PATH);
    assert_eq!(origin.tls.alpn_protocols, [b"http/1.1".to_vec()]);
    let debug = format!("{origin:?}");
    assert!(!debug.contains(&CDN_PATH[1..]), "{debug}");
}

#[test]
fn test_origin_load_refuses_missing_files_bad_pem_a_mismatched_pair_and_port_0() {
    let files = CdnFiles::new(CDN_NAME);
    let listen = "0.0.0.0:2053";

    let mut missing = files.config(listen);
    missing.key = files.dir.join("nothing.key");
    assert!(matches!(
        Origin::load(&missing),
        Err(Error::CdnFile { what: "key", .. })
    ));

    let mut swapped = files.config(listen);
    (swapped.certificate, swapped.key) = (files.key.clone(), files.certificate.clone());
    assert!(matches!(
        Origin::load(&swapped),
        Err(Error::CdnPem("certificate"))
    ));

    let garbage = files.dir.join("garbage.pem");
    fs::write(&garbage, "not a certificate").unwrap();
    let mut bad_key = files.config(listen);
    bad_key.key = garbage;
    assert!(matches!(Origin::load(&bad_key), Err(Error::CdnPem("key"))));

    let other = CdnFiles::new("other.groupn.test");
    let mut mismatched = files.config(listen);
    mismatched.key = other.key.clone();
    let error = Origin::load(&mismatched).unwrap_err();
    assert!(matches!(error, Error::Tls(_)), "{error}");

    assert!(matches!(
        Origin::load(&files.config("0.0.0.0:0")),
        Err(Error::Config(_))
    ));
}

#[tokio::test]
async fn test_check_validates_the_cdn_section_without_binding() {
    let files = CdnFiles::new(CDN_NAME);
    let mut config = hub_config(
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        [3; 32],
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
    );
    crate::check(&config).unwrap();
    // A port in use would fail a bind; check never tries one.
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    config.cdn = Some(files.config(&taken.local_addr().unwrap().to_string()));
    crate::check(&config).unwrap();
    let settings = Settings::new(&config).await.unwrap();
    assert_eq!(settings.cdn_listen(), Some(taken.local_addr().unwrap()));
    assert!(format!("{settings:?}").contains("cdn"));
    assert!(!format!("{settings:?}").contains(&CDN_PATH[1..]));

    fs::remove_file(&files.key).unwrap();
    assert!(matches!(
        crate::check(&config),
        Err(Error::CdnFile { what: "key", .. })
    ));
    config.cdn = None;
    crate::check(&config).unwrap();
    let settings = Settings::new(&config).await.unwrap();
    assert_eq!(settings.cdn_listen(), None);
}

/// A CDN origin on loopback with a throwaway certificate, and what a client needs to reach it.
struct CdnLab {
    address: SocketAddr,
    config: HubConfig,
    server: Arc<Server>,
    exit: TransportConfig,
    roots: RootCertStore,
    files: CdnFiles,
}

async fn cdn_lab(wireguard: SocketAddr, refuse_local: bool) -> CdnLab {
    let files = CdnFiles::new(CDN_NAME);
    let mut config = hub_config(
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        [3; 32],
        wireguard,
    );
    // The lab binds its own listener; the section's port only has to be set.
    config.cdn = Some(files.config("127.0.0.1:8443"));
    let server = Arc::new(Server::new(settings(&config, refuse_local).await).unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(Arc::clone(&server).run_cdn(listener));
    let domain: DomainName = CDN_NAME.parse().unwrap();
    let exit = TransportConfig {
        reality: RealityExit {
            server: Ipv4Addr::LOCALHOST,
            server_port: 1,
            server_name: SERVER_NAME.parse().unwrap(),
            public_key: RealityPublicKey::from_bytes([1; 32]),
            short_id: ShortId::from_bytes(SHORT_ID),
            uuid: VlessUuid::from_bytes(USER),
            flow: "xtls-rprx-vision",
        },
        cdn: Some(CdnExit {
            server: Host::Ip(Ipv4Addr::LOCALHOST),
            server_port: address.port(),
            server_name: domain.clone(),
            path: CDN_PATH.parse().unwrap(),
            host: domain,
            uuid: VlessUuid::from_bytes(USER),
        }),
    };
    CdnLab {
        address,
        config,
        server,
        exit,
        roots: files.roots(),
        files,
    }
}

async fn cdn_client(lab: &CdnLab) -> Client {
    let client = Client::with_cdn_roots(None, lab.roots.clone());
    client.connect(&lab.exit, Exit::Cdn).await.unwrap();
    client
}

/// Sends `request` over TLS to the lab's origin and reads the answer to the end.
async fn https(lab: &CdnLab, request: String) -> String {
    let (address, roots) = (lab.address, lab.roots.clone());
    tokio::task::spawn_blocking(move || {
        let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connection =
            ClientConnection::new(Arc::new(config), CDN_NAME.try_into().unwrap()).unwrap();
        let socket = std::net::TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut stream = StreamOwned::new(connection, socket);
        stream.write_all(request.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut answer = Vec::new();
        // An end without close_notify is an error, but the bytes read before it stay.
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8(answer).unwrap()
    })
    .await
    .unwrap()
}

/// A UDP echo server standing in for the hub's WireGuard; its address.
async fn udp_echo() -> SocketAddr {
    let wireguard = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = wireguard.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = [0; 2048];
        while let Ok((len, from)) = wireguard.recv_from(&mut buffer).await {
            let _ = wireguard.send_to(&buffer[..len], from).await;
        }
    });
    address
}

/// Sends one framed datagram of `size` bytes through `stream` and expects it back.
async fn frame_round_trip(stream: &mut transport::Stream, size: usize) {
    let datagram = vec![size as u8; size];
    let mut framed = (size as u16).to_be_bytes().to_vec();
    framed.extend(&datagram);
    stream.write_all(&framed).await.unwrap();
    stream.flush().await.unwrap();
    let mut back = vec![0; framed.len()];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(back, framed, "datagram of {size} bytes");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_carries_wgframe_datagrams_in_process() {
    let lab = cdn_lab(udp_echo().await, true).await;
    let client = cdn_client(&lab).await;
    let mut stream = client.open_frame().await.unwrap();
    for size in [1_usize, 148, 1420] {
        frame_round_trip(&mut stream, size).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_carries_a_tcp_stream_both_ways() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let client = cdn_client(&lab).await;
    let (echo, accepted) = echo_tcp().await;
    let stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    echoes(stream).await;
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_refuses_loopback_destinations_like_reality() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), true).await;
    let client = cdn_client(&lab).await;
    let (echo, accepted) = echo_tcp().await;
    let mut stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    let _ = stream.write_all(b"hello").await;
    let _ = stream.flush().await;
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    assert_eq!(accepted.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_gives_the_wrong_path_a_plain_answer_and_no_stream() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let mut exit = lab.exit.clone();
    if let Some(cdn) = &mut exit.cdn {
        cdn.path = "/0123456789abcdef".parse().unwrap();
    }
    let client = Client::with_cdn_roots(None, lab.roots.clone());
    let error = client.connect(&exit, Exit::Cdn).await.unwrap_err();
    assert!(
        matches!(&error, transport::Error::WebSocket(answer) if answer.contains("404")),
        "{error}"
    );

    let plain = |status: &str| {
        format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    };
    let upgrade = |path: &str| {
        format!(
            "GET {path} HTTP/1.1\r\nHost: {CDN_NAME}\r\nConnection: Upgrade\r\n\
             Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
    };
    assert_eq!(
        https(&lab, upgrade("/0123456789abcdef")).await,
        plain("404 Not Found")
    );
    assert_eq!(https(&lab, upgrade("/")).await, plain("404 Not Found"));
    let post = upgrade(CDN_PATH).replacen("GET", "POST", 1);
    assert_eq!(https(&lab, post).await, plain("405 Method Not Allowed"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_answers_a_browser_get_without_an_upgrade_plainly() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let browser = |path: &str| {
        format!(
            "GET {path} HTTP/1.1\r\nHost: {CDN_NAME}\r\nUser-Agent: Mozilla/5.0\r\n\
             Accept: text/html\r\nAccept-Encoding: gzip\r\nConnection: keep-alive\r\n\r\n"
        )
    };
    let not_found = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    assert_eq!(https(&lab, browser("/")).await, not_found);
    assert_eq!(https(&lab, browser("/favicon.ico")).await, not_found);
    let bad = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    assert_eq!(https(&lab, browser(CDN_PATH)).await, bad);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_drops_plain_tcp_and_garbage_and_keeps_serving() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    for bytes in [
        &b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"[..],
        &[0xff; 64][..],
        &[0x16, 3, 1, 0, 4, 1, 0, 0, 0][..],
    ] {
        let mut stream = TcpStream::connect(lab.address).await.unwrap();
        let _ = stream.write_all(bytes).await;
        assert!(ends(&mut stream, Duration::from_secs(5)).await);
    }
    let mut silent = TcpStream::connect(lab.address).await.unwrap();
    let closed = TcpStream::connect(lab.address).await.unwrap();
    drop(closed);
    let client = cdn_client(&lab).await;
    let (echo, _) = echo_tcp().await;
    let mut stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    round_trip(&mut stream).await;
    assert!(!ends(&mut silent, Duration::from_millis(100)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_origin_refuses_an_unknown_user() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let mut exit = lab.exit.clone();
    if let Some(cdn) = &mut exit.cdn {
        cdn.uuid = VlessUuid::from_bytes([8; 16]);
    }
    let client = Client::with_cdn_roots(None, lab.roots.clone());
    client.connect(&exit, Exit::Cdn).await.unwrap();
    let (echo, accepted) = echo_tcp().await;
    let mut stream = client
        .connect_tcp(&transport::Target::from(echo))
        .await
        .unwrap();
    let _ = stream.write_all(b"hello").await;
    let _ = stream.flush().await;
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    assert_eq!(accepted.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_reload_keeps_live_streams_and_closes_a_removed_users() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let client = cdn_client(&lab).await;
    let (echo, accepted) = echo_tcp().await;
    let echo = transport::Target::from(echo);
    let mut stream = client.connect_tcp(&echo).await.unwrap();
    round_trip(&mut stream).await;
    lab.server.reload(settings(&lab.config, false).await);
    round_trip(&mut stream).await;
    let mut removed = lab.config.clone();
    removed.users.clear();
    lab.server.reload(settings(&removed, false).await);
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    if let Ok(mut again) = client.connect_tcp(&echo).await {
        let _ = again.write_all(b"x").await;
        let _ = again.flush().await;
        assert!(ends(&mut again, Duration::from_secs(5)).await);
    }
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_reload_closes_a_removed_users_frame_stream() {
    let lab = cdn_lab(udp_echo().await, true).await;
    let client = cdn_client(&lab).await;
    let mut stream = client.open_frame().await.unwrap();
    frame_round_trip(&mut stream, 148).await;
    let mut removed = lab.config.clone();
    removed.users.clear();
    lab.server.reload(settings(&removed, true).await);
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_reload_rereads_the_certificate_files_for_new_connections() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let client = cdn_client(&lab).await;
    let (echo, _) = echo_tcp().await;
    let echo = transport::Target::from(echo);
    let mut live = client.connect_tcp(&echo).await.unwrap();
    round_trip(&mut live).await;

    lab.files.write(CDN_NAME);
    let renewed = lab.files.roots();
    // The files changed, but the server has not reread them.
    cdn_client(&lab).await;
    lab.server.reload(settings(&lab.config, false).await);

    let old = Client::with_cdn_roots(None, lab.roots.clone());
    let refused = old.connect(&lab.exit, Exit::Cdn).await.unwrap_err();
    assert!(matches!(refused, transport::Error::Tls(_)), "{refused}");
    let fresh = Client::with_cdn_roots(None, renewed);
    fresh.connect(&lab.exit, Exit::Cdn).await.unwrap();
    let mut stream = fresh.connect_tcp(&echo).await.unwrap();
    round_trip(&mut stream).await;
    round_trip(&mut live).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_cdn_listener_closes_connections_when_the_section_is_gone() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let mut without = lab.config.clone();
    without.cdn = None;
    lab.server.reload(settings(&without, false).await);
    let mut stream = TcpStream::connect(lab.address).await.unwrap();
    assert!(ends(&mut stream, Duration::from_secs(5)).await);
    let client = Client::with_cdn_roots(None, lab.roots.clone());
    assert!(client.connect(&lab.exit, Exit::Cdn).await.is_err());
}

/// A sing-box client process, killed when dropped, and its config and log files, removed then.
/// A failing test prints the log.
struct SingBox {
    child: Child,
    config: std::path::PathBuf,
    log: std::path::PathBuf,
    port: u16,
}

impl Drop for SingBox {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if thread::panicking() {
            eprintln!(
                "sing-box log:\n{}",
                fs::read_to_string(&self.log).unwrap_or_default()
            );
        }
        let _ = fs::remove_file(&self.config);
        let _ = fs::remove_file(&self.log);
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Runs sing-box 1.14.4 with `inbound`, which listens on TCP `port`, and `outbound` as the only
/// outbound, and waits until the port accepts.
fn start_sing_box(port: u16, inbound: serde_json::Value, outbound: serde_json::Value) -> SingBox {
    let bin = env::var("SING_BOX_BIN").expect("SING_BOX_BIN names a sing-box 1.14.4 binary");
    let config = serde_json::json!({
        "log": {"level": "warn"},
        "inbounds": [inbound],
        "outbounds": [outbound],
    });
    let stem = format!("groupn-hub-test-{}-{port}", std::process::id());
    let path = env::temp_dir().join(format!("{stem}.json"));
    let log = env::temp_dir().join(format!("{stem}.log"));
    fs::write(&path, config.to_string()).unwrap();
    let child = Command::new(bin)
        .args(["run", "-c"])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("sing-box starts");
    let started = SingBox {
        child,
        config: path,
        log,
        port,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err() {
        assert!(Instant::now() < deadline, "sing-box did not listen");
        thread::sleep(Duration::from_millis(50));
    }
    started
}

/// The vless outbound of a node's REALITY exit (uTLS chrome, Vision) to the lab's hub.
fn reality_outbound(lab: &Lab) -> serde_json::Value {
    serde_json::json!({
        "type": "vless", "server": lab.address.ip().to_string(),
        "server_port": lab.address.port(),
        "uuid": VlessUuid::from_bytes(USER).expose_text().as_str(),
        "flow": "xtls-rprx-vision",
        "tls": {
            "enabled": true, "server_name": SERVER_NAME,
            "utls": {"enabled": true, "fingerprint": "chrome"},
            "reality": {
                "enabled": true,
                "public_key": RealityPublicKey::from_bytes(lab.public_key).to_text(),
                "short_id": ShortId::from_bytes(SHORT_ID).expose_text().as_str(),
            },
        },
    })
}

/// The vless outbound of a node's CDN exit as the phones' profiles have it (uTLS chrome, no flow,
/// WebSocket with the origin's path and Host), trusting the origin's certificate file.
fn cdn_outbound(lab: &CdnLab) -> serde_json::Value {
    serde_json::json!({
        "type": "vless", "server": lab.address.ip().to_string(),
        "server_port": lab.address.port(),
        "uuid": VlessUuid::from_bytes(USER).expose_text().as_str(),
        "tls": {
            "enabled": true, "server_name": CDN_NAME,
            "certificate_path": lab.files.certificate,
            "utls": {"enabled": true, "fingerprint": "chrome"},
        },
        "transport": {"type": "ws", "path": CDN_PATH, "headers": {"Host": CDN_NAME}},
    })
}

/// sing-box 1.14.4 as a node runs it (uTLS chrome, Vision): a direct inbound on loopback whose
/// connections go to `destination` through the lab's hub. Its Vision stream does not half-close:
/// when the inbound's upload ends, sing-box closes the whole stream, so the exchanges here read
/// everything before they end.
fn sing_box_client(lab: &Lab, destination: SocketAddr) -> SingBox {
    let port = free_port();
    let inbound = serde_json::json!({
        "type": "direct", "listen": "127.0.0.1", "listen_port": port, "network": "tcp",
        "override_address": destination.ip().to_string(),
        "override_port": destination.port(),
    });
    start_sing_box(port, inbound, reality_outbound(lab))
}

/// sing-box with a SOCKS inbound on loopback, whose TCP and UDP (as XUDP, as the phones send it:
/// no `packet_encoding`) go out through `outbound`.
fn sing_box_socks(outbound: serde_json::Value) -> SingBox {
    let port = free_port();
    let inbound = serde_json::json!({
        "type": "socks", "listen": "127.0.0.1", "listen_port": port,
    });
    start_sing_box(port, inbound, outbound)
}

/// A SOCKS5 address: an IPv4 one when `host` is, else a domain.
fn socks_address(host: &str, port: u16) -> Vec<u8> {
    let mut out = match host.parse::<Ipv4Addr>() {
        Ok(ip) => [&[1][..], &ip.octets()].concat(),
        Err(_) => [&[3, host.len() as u8][..], host.as_bytes()].concat(),
    };
    out.extend(port.to_be_bytes());
    out
}

/// The bytes after the type byte of a SOCKS5 address of `kind`, given the byte after the type.
fn socks_address_len(kind: u8, next: u8) -> usize {
    2 + match kind {
        1 => 4,
        4 => 16,
        _ => 1 + usize::from(next),
    }
}

/// Runs a SOCKS5 `command` (1 CONNECT, 3 UDP ASSOCIATE) to `host:port` without authentication;
/// the control connection and the port of the reply's address.
async fn socks_request(sing_box: &SingBox, command: u8, host: &str, port: u16) -> (TcpStream, u16) {
    let mut control = TcpStream::connect((Ipv4Addr::LOCALHOST, sing_box.port))
        .await
        .unwrap();
    control.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0; 2];
    control.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0]);
    let request = [&[5, command, 0][..], &socks_address(host, port)].concat();
    control.write_all(&request).await.unwrap();
    let mut head = [0; 5];
    control.read_exact(&mut head).await.unwrap();
    assert_eq!(head[..2], [5, 0], "the SOCKS request was refused");
    let mut rest = vec![0; socks_address_len(head[3], head[4]) - 1];
    control.read_exact(&mut rest).await.unwrap();
    let bound = u16::from_be_bytes([rest[rest.len() - 2], rest[rest.len() - 1]]);
    (control, bound)
}

/// A SOCKS5 UDP association with a sing-box inbound.
struct SocksUdp {
    _control: TcpStream,
    socket: UdpSocket,
}

impl SocksUdp {
    async fn open(sing_box: &SingBox) -> Self {
        let (control, relay) = socks_request(sing_box, 3, "0.0.0.0", 0).await;
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        socket.connect((Ipv4Addr::LOCALHOST, relay)).await.unwrap();
        Self {
            _control: control,
            socket,
        }
    }

    async fn send(&self, host: &str, port: u16, payload: &[u8]) {
        let datagram = [&[0, 0, 0][..], &socks_address(host, port), payload].concat();
        self.socket.send(&datagram).await.unwrap();
    }

    /// The payload of the next datagram, or `None` when none comes within `within`.
    async fn receive(&self, within: Duration) -> Option<Vec<u8>> {
        let mut buffer = vec![0; 65_535];
        let len = tokio::time::timeout(within, self.socket.recv(&mut buffer))
            .await
            .ok()?
            .unwrap();
        let payload = 4 + socks_address_len(buffer[3], buffer[4]);
        Some(buffer[payload..len].to_vec())
    }
}

/// Sends `count` datagrams of many sizes to `host:port` through the association and expects each
/// one back.
async fn socks_udp_echoes(udp: &SocksUdp, host: &str, port: u16, count: usize) {
    for i in 0..count {
        let len = 1 + i * 23 % 1400;
        let sent: Vec<u8> = (0..len).map(|byte| (byte + i) as u8).collect();
        udp.send(host, port, &sent).await;
        let got = udp.receive(Duration::from_secs(10)).await;
        assert!(
            got.as_deref() == Some(&sent[..]),
            "datagram {i} of {len} bytes to {host}"
        );
    }
}

/// Sends `ECHO_SIZE` patterned bytes through `stream` and reads the same number back, both at
/// once and without ending the upload.
async fn echo_through(stream: &mut TcpStream) {
    let sent: Vec<u8> = (0..ECHO_SIZE).map(|i| (i * 31 + i / 7) as u8).collect();
    let (mut reader, mut writer) = stream.split();
    let mut got = vec![0; ECHO_SIZE];
    let (written, read) = tokio::join!(writer.write_all(&sent), reader.read_exact(&mut got));
    written.unwrap();
    read.unwrap();
    assert!(got == sent, "the echo differed");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SING_BOX_BIN (sing-box 1.14.4)"]
async fn test_sing_box_client_carries_tcp_and_inner_tls_through_the_hub() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let (echo, _) = echo_tcp().await;
    let plain = sing_box_client(&lab, echo);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, plain.port))
        .await
        .unwrap();
    echo_through(&mut stream).await;

    let (tls_echo, roots) = tls_echo();
    let inner = sing_box_client(&lab, tls_echo);
    let port = inner.port;
    let echoed = tokio::task::spawn_blocking(move || {
        let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connection =
            ClientConnection::new(Arc::new(config), TLS_NAME.try_into().unwrap()).unwrap();
        let socket = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let mut stream = StreamOwned::new(connection, socket);
        let sent: Vec<u8> = (0..256 * 1024).map(|i: usize| (i % 253) as u8).collect();
        stream.write_all(&sent).unwrap();
        stream.flush().unwrap();
        let mut got = vec![0; sent.len()];
        stream.read_exact(&mut got).unwrap();
        got == sent
    })
    .await
    .unwrap();
    assert!(echoed, "the inner TLS echo differed");
}

/// A UDP echo server on loopback, and how many datagrams it has taken.
async fn echo_udp() -> (SocketAddr, Arc<AtomicUsize>) {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = socket.local_addr().unwrap();
    let taken = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&taken);
    tokio::spawn(async move {
        let mut buffer = vec![0; 65_535];
        while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
            counter.fetch_add(1, Ordering::Relaxed);
            let _ = socket.send_to(&buffer[..len], from).await;
        }
    });
    (address, taken)
}

/// Sends `count` datagrams of many sizes through the association and expects each one back.
async fn udp_echoes(target: transport::Target, count: usize) {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let client = connected(&lab, Client::new(None)).await;
    let (mut sender, mut receiver) = client.connect_udp(target).await.unwrap();
    let mut buffer = vec![0; transport::MAX_DATAGRAM];
    for i in 0..count {
        let len = 1 + i * 23 % transport::MAX_DATAGRAM;
        let sent: Vec<u8> = (0..len).map(|byte| (byte + i) as u8).collect();
        sender.send(&sent).await.unwrap();
        let received = tokio::time::timeout(Duration::from_secs(10), receiver.recv(&mut buffer))
            .await
            .expect("a datagram came back in time")
            .unwrap();
        assert_eq!(received, Some(len), "datagram {i}");
        assert_eq!(&buffer[..len], &sent[..], "datagram {i}");
    }
    sender.shutdown().await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), receiver.recv(&mut buffer)).await;
    assert!(matches!(ended, Ok(Ok(None))), "{ended:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_xudp_carries_many_datagrams_to_an_address_through_the_hub() {
    let (echo, _) = echo_udp().await;
    udp_echoes(transport::Target::from(echo), 300).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_xudp_carries_datagrams_to_a_domain_through_the_hub() {
    let (echo, _) = echo_udp().await;
    let target = transport::Target {
        host: transport::TargetHost::Domain("localhost".into()),
        port: echo.port(),
    };
    udp_echoes(target, 20).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_xudp_to_a_loopback_destination_is_refused() {
    let lab = lab(rustls_target(), Mode::ServeRefusingLocal).await;
    let client = connected(&lab, Client::new(None)).await;
    let (echo, taken) = echo_udp().await;
    let (mut sender, mut receiver) = client
        .connect_udp(transport::Target::from(echo))
        .await
        .unwrap();
    let _ = sender.send(b"hello").await;
    let mut buffer = [0; 64];
    let ended = tokio::time::timeout(Duration::from_secs(5), receiver.recv(&mut buffer)).await;
    assert!(matches!(ended, Ok(Ok(None) | Err(_))), "{ended:?}");
    assert_eq!(taken.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SING_BOX_BIN (sing-box 1.14.4)"]
async fn test_sing_box_client_carries_xudp_over_reality_through_the_hub() {
    let lab = lab(rustls_target(), Mode::Serve).await;
    let (echo, taken) = echo_udp().await;
    let sing_box = sing_box_socks(reality_outbound(&lab));
    let udp = SocksUdp::open(&sing_box).await;
    socks_udp_echoes(&udp, "127.0.0.1", echo.port(), 300).await;
    socks_udp_echoes(&udp, "localhost", echo.port(), 20).await;
    assert_eq!(taken.load(Ordering::Relaxed), 320);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SING_BOX_BIN (sing-box 1.14.4)"]
async fn test_sing_box_xudp_reaches_the_hubs_wireguard_and_no_other_loopback_port() {
    let wireguard = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let wireguard_address = wireguard.local_addr().unwrap();
    let lab = lab_with(rustls_target(), wireguard_address, Mode::ServeRefusingLocal).await;
    let (other, taken) = echo_udp().await;
    let sing_box = sing_box_socks(reality_outbound(&lab));

    let udp = SocksUdp::open(&sing_box).await;
    udp.send("127.0.0.1", wireguard_address.port(), b"handshake")
        .await;
    let mut buffer = [0; 64];
    let (len, from) =
        tokio::time::timeout(Duration::from_secs(10), wireguard.recv_from(&mut buffer))
            .await
            .expect("the datagram reached the WireGuard socket")
            .unwrap();
    assert_eq!(&buffer[..len], b"handshake");
    wireguard.send_to(b"reply", from).await.unwrap();
    let reply = udp.receive(Duration::from_secs(10)).await;
    assert_eq!(reply.as_deref(), Some(&b"reply"[..]));

    let refused = SocksUdp::open(&sing_box).await;
    refused.send("127.0.0.1", other.port(), b"hello").await;
    assert_eq!(refused.receive(Duration::from_secs(3)).await, None);
    assert_eq!(taken.load(Ordering::Relaxed), 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SING_BOX_BIN (sing-box 1.14.4)"]
async fn test_sing_box_client_carries_tcp_and_xudp_through_the_cdn_origin() {
    let lab = cdn_lab(SocketAddr::from((Ipv4Addr::LOCALHOST, 9)), false).await;
    let (echo, _) = echo_tcp().await;
    let (datagram_echo, taken) = echo_udp().await;
    let sing_box = sing_box_socks(cdn_outbound(&lab));

    let (mut stream, _) = socks_request(&sing_box, 1, "127.0.0.1", echo.port()).await;
    echo_through(&mut stream).await;

    let udp = SocksUdp::open(&sing_box).await;
    socks_udp_echoes(&udp, "127.0.0.1", datagram_echo.port(), 100).await;
    socks_udp_echoes(&udp, "localhost", datagram_echo.port(), 10).await;
    assert_eq!(taken.load(Ordering::Relaxed), 110);
}

/// Probes every 100 ms, so a target that comes back is noticed within a test's patience.
const FAST: Tuning = Tuning {
    probe_interval: Duration::from_millis(100),
    max_age: crate::cache::MAX_AGE,
};
/// What a client may wait once the target is known to be down: far under the 3 s dial timeout.
const PROMPT: Duration = Duration::from_millis(1500);

/// A TCP front for `backend` on loopback that can be stopped, after which its port refuses
/// connections, and started again on the same port.
struct Gate {
    address: SocketAddr,
    backend: SocketAddr,
    task: Option<JoinHandle<()>>,
}

impl Gate {
    async fn new(backend: SocketAddr) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let mut gate = Self {
            address: listener.local_addr().unwrap(),
            backend,
            task: None,
        };
        gate.task = Some(gate.serve(listener));
        gate
    }

    fn serve(&self, listener: TcpListener) -> JoinHandle<()> {
        let backend = self.backend;
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                tokio::spawn(async move {
                    if let Ok(mut upstream) = TcpStream::connect(backend).await {
                        let _ = copy_bidirectional(&mut client, &mut upstream).await;
                    }
                });
            }
        })
    }

    async fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    async fn start(&mut self) {
        let listener = TcpListener::bind(self.address).await.unwrap();
        self.task = Some(self.serve(listener));
    }
}

/// A loopback address the target's dials get no answer from. Its port stays bound, so no other
/// test gets it.
struct Blackhole {
    address: SocketAddr,
    _listener: TcpListener,
}

impl Blackhole {
    async fn new() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        HUNG.lock().unwrap().push(address);
        Self {
            address,
            _listener: listener,
        }
    }
}

impl Drop for Blackhole {
    fn drop(&mut self) {
        HUNG.lock().unwrap().retain(|hung| *hung != self.address);
    }
}

/// Waits until the lab's target is marked up.
async fn becomes_up(server: &Server) {
    timeout(Duration::from_secs(5), async {
        while server.target().health() != Health::Up {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the target was marked up");
}

fn is_down(server: &Server) -> bool {
    matches!(server.target().health(), Health::Down { .. })
}

/// Connects a new authenticated client and reports how long it took.
async fn connect_timed(lab: &Lab) -> (Result<(), transport::Error>, Duration) {
    let started = Instant::now();
    let connected = Client::new(None)
        .connect(&client_config(lab, SHORT_ID), Exit::Reality)
        .await;
    (connected, started.elapsed())
}

/// A lab over a gated target, a live client served and then the target stopped and a second
/// connection's dial failed: the cache holds one entry and the target is down.
async fn primed_down_lab(mode: Mode) -> (Gate, Lab) {
    let mut gate = Gate::new(rustls_target()).await;
    let lab = lab_tuned(
        gate.address,
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        mode,
        FAST,
    )
    .await;
    connected(&lab, Client::new(None)).await;
    assert_eq!(lab.server.target().cache().len(), 1);
    gate.stop().await;
    let (cached, _) = connect_timed(&lab).await;
    cached.unwrap();
    assert!(is_down(&lab.server));
    (gate, lab)
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(windows, ignore = "a refused loopback connect takes 2 s on Windows")]
async fn test_a_dead_target_still_serves_authenticated_clients_from_the_cache() {
    let mut gate = Gate::new(rustls_target()).await;
    let lab = lab_tuned(gate.address, udp_echo().await, Mode::Serve, FAST).await;
    let live = connected(&lab, Client::new(None)).await;
    assert_eq!(lab.server.target().cache().len(), 1);
    drop(live);

    gate.stop().await;
    let (first, waited) = connect_timed(&lab).await;
    first.unwrap();
    assert!(is_down(&lab.server));
    assert!(waited < PROMPT, "the first client waited {waited:?}");

    let client = Client::new(None);
    let started = Instant::now();
    client
        .connect(&client_config(&lab, SHORT_ID), Exit::Reality)
        .await
        .unwrap();
    assert!(started.elapsed() < PROMPT);
    let (echo, _) = echo_tcp().await;
    echoes(
        client
            .connect_tcp(&transport::Target::from(echo))
            .await
            .unwrap(),
    )
    .await;
    let frames = connected(&lab, Client::new(None)).await;
    let mut stream = frames.open_frame().await.unwrap();
    for size in [1_usize, 148, 1420] {
        frame_round_trip(&mut stream, size).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_down_hub_closes_other_clients_at_once_and_relays_again_when_the_target_returns() {
    let mut gate = Gate::new(rustls_target()).await;
    let mut lab = lab_tuned(
        gate.address,
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        Mode::Report,
        FAST,
    )
    .await;
    connected(&lab, Client::new(None)).await;
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Reality { .. })),
        "{outcome:?}"
    );

    gate.stop().await;
    connected(&lab, Client::new(None)).await;
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Reality { .. })),
        "{outcome:?}"
    );
    assert!(is_down(&lab.server));

    let started = Instant::now();
    let mut plain = TcpStream::connect(lab.address).await.unwrap();
    plain
        .write_all(b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n")
        .await
        .unwrap();
    assert!(ends(&mut plain, PROMPT).await);
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Closed(Fallback::NotTls))),
        "{outcome:?}"
    );

    let mut other = SHORT_ID;
    other[0] ^= 1;
    let wrong = Client::new(None)
        .connect(&client_config(&lab, other), Exit::Reality)
        .await;
    assert!(wrong.is_err());
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Closed(Fallback::Rejected(Rejection::ShortId)))
        ),
        "{outcome:?}"
    );
    assert!(browse(lab.address).await.is_err());
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(matches!(outcome, Ok(Accepted::Closed(_))), "{outcome:?}");
    assert!(started.elapsed() < 2 * PROMPT);

    gate.start().await;
    becomes_up(&lab.server).await;
    let direct = browse(lab.target).await;
    assert_eq!(browse(lab.address).await, direct);
    assert_eq!(direct, Ok(target_certificate()));
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(outcome, Ok(Accepted::Relayed(Fallback::Rejected(_)))),
        "{outcome:?}"
    );
    let hello = tls12_client_hello();
    let relayed = exchange(lab.address, &hello).await;
    assert!(!relayed.is_empty());
    assert_eq!(relayed, exchange(lab.target, &hello).await);
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Relayed(Fallback::Rejected(Rejection::NoTls13)))
        ),
        "{outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(windows, ignore = "a refused loopback connect takes 2 s on Windows")]
async fn test_with_no_cache_entry_authenticated_clients_fail_fast_until_a_live_handshake() {
    let mut gate = Gate::new(rustls_target()).await;
    gate.stop().await;
    let mut lab = lab_tuned(
        gate.address,
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        Mode::Report,
        FAST,
    )
    .await;
    for _ in 0..2 {
        let (connected, waited) = connect_timed(&lab).await;
        assert!(connected.is_err());
        assert!(waited < PROMPT, "the client waited {waited:?}");
        let outcome = lab.outcomes.recv().await.unwrap();
        assert!(matches!(outcome, Err(Error::NoCachedHello)), "{outcome:?}");
    }
    assert!(is_down(&lab.server));
    assert_eq!(lab.server.target().cache().len(), 0);

    gate.start().await;
    becomes_up(&lab.server).await;
    let (connected, _) = connect_timed(&lab).await;
    connected.unwrap();
    let outcome = lab.outcomes.recv().await.unwrap();
    assert!(
        matches!(
            outcome,
            Ok(Accepted::Reality {
                flight: Some(_),
                ..
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(lab.server.target().cache().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_target_that_never_answers_costs_one_connection_the_dial_timeout() {
    let hole = Blackhole::new().await;
    let lab = lab_tuned(
        hole.address,
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        Mode::Report,
        FAST,
    )
    .await;
    // What a live handshake would have left: a ServerHello of the X25519 script.
    let cached = server_hello(&[0; 32], Script::Tls13(&[]));
    lab.server.target().cache().store(
        rustls::CipherSuite::TLS13_AES_128_GCM_SHA256,
        rustls::NamedGroup::X25519,
        &cached,
        Some(&[28, 2_000, 286, 58]),
    );
    let (first, waited) = connect_timed(&lab).await;
    first.unwrap();
    assert!(is_down(&lab.server));
    assert!(
        waited > Duration::from_secs(2),
        "the dial gave up early: {waited:?}"
    );
    let (second, waited) = connect_timed(&lab).await;
    second.unwrap();
    assert!(waited < PROMPT, "the second client waited {waited:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_dial_does_not_let_a_dead_first_address_spend_the_budget() {
    let hole = Blackhole::new().await;
    let live = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let live_address = live.local_addr().unwrap();
    let target = Target::with_addresses(vec![hole.address, live_address], Tuning::default());
    let started = Instant::now();
    let stream = target.dial().await;
    let waited = started.elapsed();
    assert!(stream.is_some());
    assert!(
        waited >= Duration::from_millis(200) && waited < Duration::from_secs(1),
        "{waited:?}"
    );
    assert_eq!(target.health(), Health::Up);

    // The address that answered goes first now, so the dead one costs nothing.
    let started = Instant::now();
    assert!(target.dial().await.is_some());
    assert!(started.elapsed() < Duration::from_millis(150));
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(windows, ignore = "a refused loopback connect takes 2 s on Windows")]
async fn test_dial_tries_the_next_address_at_once_when_one_is_refused() {
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let closed_address = closed.local_addr().unwrap();
    drop(closed);
    let live = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let target = Target::with_addresses(
        vec![closed_address, live.local_addr().unwrap()],
        Tuning::default(),
    );
    let started = Instant::now();
    assert!(target.dial().await.is_some());
    assert!(started.elapsed() < Duration::from_millis(150));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_failed_dial_marks_the_target_down_and_later_dials_do_not_wait() {
    let hole = Blackhole::new().await;
    let target = Target::with_addresses(vec![hole.address], Tuning::default());
    let started = Instant::now();
    assert!(target.dial().await.is_none());
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(2_500) && waited < Duration::from_secs(4),
        "{waited:?}"
    );
    assert!(matches!(target.health(), Health::Down { .. }));
    let started = Instant::now();
    assert!(target.dial().await.is_none());
    assert!(started.elapsed() < Duration::from_millis(50));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_the_probe_marks_the_target_up_when_it_answers_again() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let target = Target::with_addresses(vec![address], FAST);
    assert!(target.dial().await.is_none());
    assert!(matches!(target.health(), Health::Down { .. }));
    sleep(Duration::from_millis(350)).await;
    assert!(matches!(target.health(), Health::Down { .. }));

    let listener = TcpListener::bind(address).await.unwrap();
    timeout(Duration::from_secs(5), async {
        while target.health() != Health::Up {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the probe saw the target");
    assert!(target.dial().await.is_some());
    drop(listener);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_reload_keeps_the_target_state_when_it_is_the_same_and_drops_it_when_not() {
    let (_gate, lab) = primed_down_lab(Mode::Serve).await;
    let before = lab.server.target();
    lab.server.reload(settings(&lab.config, false).await);
    let same = lab.server.target();
    assert!(Arc::ptr_eq(&before, &same));
    assert_eq!(same.cache().len(), 1);
    assert!(matches!(same.health(), Health::Down { .. }));

    let mut renamed = lab.config.clone();
    renamed.server_name = "other.example.com".parse().unwrap();
    lab.server.reload(settings(&renamed, false).await);
    let reset = lab.server.target();
    assert!(!Arc::ptr_eq(&before, &reset));
    assert_eq!(reset.cache().len(), 0);
    assert_eq!(reset.health(), Health::Up);

    let (_gate, lab) = primed_down_lab(Mode::Serve).await;
    let mut moved = lab.config.clone();
    moved.target.port = rustls_target().port();
    lab.server.reload(settings(&moved, false).await);
    let reset = lab.server.target();
    assert_eq!(reset.cache().len(), 0);
    assert_eq!(reset.health(), Health::Up);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SING_BOX_BIN (sing-box 1.14.4)"]
async fn test_sing_box_client_connects_through_the_cached_hello_when_the_target_is_gone() {
    let mut gate = Gate::new(rustls_target()).await;
    let lab = lab_tuned(
        gate.address,
        SocketAddr::from((Ipv4Addr::LOCALHOST, 9)),
        Mode::Serve,
        FAST,
    )
    .await;
    let (echo, _) = echo_tcp().await;
    let sing_box = sing_box_client(&lab, echo);
    let mut live = TcpStream::connect((Ipv4Addr::LOCALHOST, sing_box.port))
        .await
        .unwrap();
    echo_through(&mut live).await;
    assert_eq!(lab.server.target().health(), Health::Up);

    gate.stop().await;
    for _ in 0..2 {
        let mut cached = TcpStream::connect((Ipv4Addr::LOCALHOST, sing_box.port))
            .await
            .unwrap();
        echo_through(&mut cached).await;
    }
    assert!(is_down(&lab.server));
}

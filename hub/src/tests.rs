//! The hub against our own `transport` client, plain probes and (with `SING_BOX_BIN`) sing-box's
//! client, with local targets: a rustls TLS 1.3 server, and scripted targets for the handshake
//! edge cases. No network. Every peer listens on loopback, so loopback destinations are allowed
//! here except where a test checks the refusal.

use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr},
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
use overlay_core::{RealityExit, TransportConfig, cdn_certificate};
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
    Exit, RealityPrivateKey, RealityPublicKey, ShortId, VlessUuid,
    hub::{HubConfig, HubTarget, HubUser},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
};
use transport::Client;

use crate::{
    auth::Rejection,
    hello,
    server::{Accepted, Error, Fallback, Server, Settings},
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
    let mut private_key = [0; 32];
    rand::fill(&mut private_key).unwrap();
    let public = PrivateKey::from_private_key(&X25519, &private_key)
        .unwrap()
        .compute_public_key()
        .unwrap();
    let config = hub_config(target, private_key, wireguard);
    let settings = settings(&config, mode == Mode::ServeRefusingLocal).await;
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
                    let _ = sender.send(server.accept(stream).await);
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

/// A sing-box client process, killed when dropped, and its config file, removed then.
struct SingBox {
    child: Child,
    config: std::path::PathBuf,
    port: u16,
}

impl Drop for SingBox {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.config);
    }
}

/// sing-box 1.14.4 as a node runs it (uTLS chrome, Vision): a direct inbound on loopback whose
/// connections go to `destination` through the lab's hub. Its Vision stream does not half-close:
/// when the inbound's upload ends, sing-box closes the whole stream, so the exchanges here read
/// everything before they end.
fn sing_box_client(lab: &Lab, destination: SocketAddr) -> SingBox {
    let bin = env::var("SING_BOX_BIN").expect("SING_BOX_BIN names a sing-box 1.14.4 binary");
    let port = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = serde_json::json!({
        "log": {"disabled": true},
        "inbounds": [{
            "type": "direct", "listen": "127.0.0.1", "listen_port": port, "network": "tcp",
            "override_address": destination.ip().to_string(),
            "override_port": destination.port(),
        }],
        "outbounds": [{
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
        }],
    });
    let path = env::temp_dir().join(format!(
        "groupn-hub-test-{}-{port}.json",
        std::process::id()
    ));
    fs::write(&path, config.to_string()).unwrap();
    let child = Command::new(bin)
        .args(["run", "-c"])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sing-box starts");
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err() {
        assert!(Instant::now() < deadline, "sing-box did not listen");
        thread::sleep(Duration::from_millis(50));
    }
    SingBox {
        child,
        config: path,
        port,
    }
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
    let sent: Vec<u8> = (0..ECHO_SIZE).map(|i| (i * 31 + i / 7) as u8).collect();
    let (mut reader, mut writer) = stream.split();
    let mut got = vec![0; ECHO_SIZE];
    let (written, read) = tokio::join!(writer.write_all(&sent), reader.read_exact(&mut got));
    written.unwrap();
    read.unwrap();
    assert!(got == sent, "the echo differed");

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

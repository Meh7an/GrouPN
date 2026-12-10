//! The spike server against our own `transport` client and plain TLS probes, with local targets:
//! a rustls TLS 1.3 server, and scripted targets for the handshake edge cases. No network.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};

use aws_lc_rs::{
    agreement::{PrivateKey, X25519},
    encoding::{AsDer, Pkcs8V1Der},
    rand,
    rsa::{KeyPair as RsaKeyPair, KeySize},
};
use overlay_core::{RealityExit, TransportConfig};
use reality_server::{
    Accepted, Config, Fallback, Frame, Server,
    auth::{Keys, Rejection},
    hello,
    target::Target,
    tls::TlsStream,
};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, ServerConfig, ServerConnection,
    SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::aws_lc_rs::default_provider,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
    version::TLS13,
};
use shared::{Exit, RealityPublicKey, ShortId, VlessUuid};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
};
use transport::Client;

const SERVER_NAME: &str = "www.example.com";
const SHORT_ID: [u8; 8] = [0x5a, 1, 2, 3, 4, 5, 6, 7];
const USER: [u8; 16] = [7; 16];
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

/// A TLS 1.3 server with an RSA key, whose signatures all have one length, and
/// [`target_certificate`].
async fn rustls_target() -> SocketAddr {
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
    let config = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Fixed(Arc::new(certified)))),
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let connection = ServerConnection::new(Arc::clone(&config)).unwrap();
            tokio::spawn(async move {
                if let Ok(mut tls) = TlsStream::handshake(stream, connection, Vec::new()).await {
                    let mut sink = [0; 1024];
                    while tls.read(&mut sink).await.is_ok_and(|read| read > 0) {}
                }
            });
        }
    });
    address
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
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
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
    outcomes: mpsc::UnboundedReceiver<Result<Accepted, reality_server::Error>>,
}

/// A server on `target`; authenticated clients are served when `serve` is set, otherwise their
/// finished handshake is reported.
async fn lab(target: SocketAddr, frame: Frame, serve: bool) -> Lab {
    let mut private_key = [0; 32];
    rand::fill(&mut private_key).unwrap();
    let public = PrivateKey::from_private_key(&X25519, &private_key)
        .unwrap()
        .compute_public_key()
        .unwrap();
    let keys = Keys::new(
        &private_key,
        vec![SHORT_ID],
        vec![SERVER_NAME.to_string()],
        None,
    )
    .unwrap();
    let config = Config {
        keys,
        target: Target::new(&target.ip().to_string(), target.port())
            .await
            .unwrap(),
        users: vec![USER],
        frame,
    };
    let server = Arc::new(Server::new(config).unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, outcomes) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (stream, from) = listener.accept().await.unwrap();
            let server = Arc::clone(&server);
            let sender = sender.clone();
            tokio::spawn(async move {
                match server.accept(stream).await {
                    Ok(Accepted::Reality { stream, .. }) if serve => {
                        let _ = server.serve(*stream, from).await;
                    }
                    outcome => {
                        let _ = sender.send(outcome);
                    }
                }
            });
        }
    });
    Lab {
        address,
        target,
        public_key: public.as_ref().try_into().unwrap(),
        outcomes,
    }
}

fn config(lab: &Lab, short_id: [u8; 8]) -> TransportConfig {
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

async fn echo_tcp() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    address
}

#[tokio::test(flavor = "multi_thread")]
async fn test_transport_client_completes_the_reality_handshake() {
    let mut lab = lab(rustls_target().await, Frame::Loopback, false).await;
    let client = Client::new(None);
    let connected = client.connect(&config(&lab, SHORT_ID), Exit::Reality).await;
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
    let mut lab = lab(rustls_target().await, Frame::Loopback, false).await;
    let client = Client::new(None);
    let mut other = SHORT_ID;
    other[0] ^= 1;
    let connected = client.connect(&config(&lab, other), Exit::Reality).await;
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
    let lab = lab(rustls_target().await, Frame::Loopback, true).await;
    let client = Client::new(None);
    client
        .connect(&config(&lab, SHORT_ID), Exit::Reality)
        .await
        .unwrap();
    let echo = transport::Target::from(echo_tcp().await);
    let mut stream = client.connect_tcp(&echo).await.unwrap();
    let sent: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
    let (mut read, mut write) = tokio::io::split(&mut stream);
    let writer = async {
        write.write_all(&sent).await.unwrap();
        write.flush().await.unwrap();
    };
    let reader = async {
        let mut got = vec![0; sent.len()];
        read.read_exact(&mut got).await.unwrap();
        got
    };
    let ((), got) = tokio::join!(writer, reader);
    assert!(got == sent, "the echo came back changed");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_wgframe_in_process_carries_datagrams() {
    let wireguard = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let udp_target = wireguard.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = [0; 2048];
        loop {
            let (len, from) = wireguard.recv_from(&mut buffer).await.unwrap();
            wireguard.send_to(&buffer[..len], from).await.unwrap();
        }
    });
    let frame = Frame::InProcess(wgframe::ServerConfig::new(
        reality_server::server::FRAME_ADDRESS,
        udp_target,
    ));
    let lab = lab(rustls_target().await, frame, true).await;
    let client = Client::new(None);
    client
        .connect(&config(&lab, SHORT_ID), Exit::Reality)
        .await
        .unwrap();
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
    let mut lab = lab(rustls_target().await, Frame::Loopback, false).await;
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
    let mut lab = lab(rustls_target().await, Frame::Loopback, false).await;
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
    let mut lab = lab(rustls_target().await, Frame::Loopback, false).await;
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

async fn edge_case(script: Script) -> (Result<(), transport::Error>, Accepted) {
    let mut lab = lab(scripted_target(script).await, Frame::Loopback, false).await;
    let client = Client::new(None);
    let connected = client.connect(&config(&lab, SHORT_ID), Exit::Reality).await;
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

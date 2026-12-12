//! Both exits against a local sing-box 1.14.4, whose REALITY server and CDN inbound are gen.py's
//! shape. Run them by hand: `SING_BOX_BIN=/usr/local/bin/sing-box cargo test -p transport --
//! --ignored`. Keys, users, paths and certificates are made for each test; nothing is printed.
//!
//! The REALITY server reaches `www.microsoft.com` for its handshake, as in the M0.8 benches.

use std::{
    env, fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    process::{Child, Command, Stdio},
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use overlay_core::{
    CdnExit, RealityExit, TransportConfig, cdn_certificate, cdn_path, reality_keypair, short_id,
    vless_uuid,
};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject},
};
use shared::{DomainName, Exit, Host};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UdpSocket,
};

use crate::{
    Client, Error, Event, MAX_DATAGRAM, Target,
    tls::{self, TlsStream},
    vision::switches,
};

const SNI: &str = "www.microsoft.com";
const CDN_NAME: &str = "cdn.groupn.test";
const SIZE: usize = 4 * 1024 * 1024;

struct Server {
    child: Child,
    /// The config and certificates sing-box was started with, kept while it runs.
    _dirs: Vec<TempDir>,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts sing-box on `config`, with `@PORT@` replaced, and waits until it listens.
fn sing_box(config: &str) -> Server {
    let bin = env::var("SING_BOX_BIN").expect("SING_BOX_BIN names a sing-box 1.14.4 binary");
    let port = free_port();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("server.json");
    fs::write(&path, config.replace("@PORT@", &port.to_string())).unwrap();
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
    Server {
        child,
        _dirs: vec![dir],
        port,
    }
}

/// A server and the client config that reaches it.
fn reality_server() -> (Server, TransportConfig) {
    let (private, public) = reality_keypair().unwrap();
    let (uuid, sid) = (vless_uuid().unwrap(), short_id().unwrap());
    let config = format!(
        r#"{{"log":{{"disabled":true}},"inbounds":[{{"type":"vless","listen":"127.0.0.1",
        "listen_port":@PORT@,"users":[{{"uuid":"{}","flow":"xtls-rprx-vision"}}],
        "tls":{{"enabled":true,"server_name":"{SNI}","reality":{{"enabled":true,
        "handshake":{{"server":"{SNI}","server_port":443}},"private_key":"{}",
        "short_id":["{}"]}}}}}}],"outbounds":[{{"type":"direct"}}]}}"#,
        uuid.expose_text().as_str(),
        private.expose_text().as_str(),
        sid.expose_text().as_str(),
    );
    let server = sing_box(&config);
    let exit = RealityExit {
        server: Ipv4Addr::LOCALHOST,
        server_port: server.port,
        server_name: SNI.parse().unwrap(),
        public_key: public,
        short_id: sid,
        uuid,
        flow: "xtls-rprx-vision",
    };
    let config = TransportConfig {
        reality: exit,
        cdn: None,
    };
    (server, config)
}

/// A CDN inbound as gen.py renders it, and a client config that trusts its certificate.
fn cdn_server() -> (Server, TransportConfig, RootCertStore) {
    let domain: DomainName = CDN_NAME.parse().unwrap();
    let (key, certificate) = cdn_certificate(&domain).unwrap();
    let (uuid, path) = (vless_uuid().unwrap(), cdn_path().unwrap());
    let dir = TempDir::new().unwrap();
    let (cert_path, key_path) = (dir.path().join("cdn.crt"), dir.path().join("cdn.key"));
    fs::write(&cert_path, certificate.as_str()).unwrap();
    fs::write(&key_path, key.expose_text()).unwrap();
    let config = format!(
        r#"{{"log":{{"disabled":true}},"inbounds":[{{"type":"vless","listen":"127.0.0.1",
        "listen_port":@PORT@,"users":[{{"uuid":"{}"}}],"tls":{{"enabled":true,
        "server_name":"{CDN_NAME}","certificate_path":"{}","key_path":"{}"}},
        "transport":{{"type":"ws","path":"{}"}}}}],"outbounds":[{{"type":"direct"}}]}}"#,
        uuid.expose_text().as_str(),
        cert_path.display(),
        key_path.display(),
        path.as_str(),
    );
    let mut server = sing_box(&config);
    server._dirs.push(dir);
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_slice(certificate.as_str().as_bytes()).unwrap())
        .unwrap();
    let mut transport = placeholder_config();
    transport.cdn = Some(CdnExit {
        server: Host::Ip(Ipv4Addr::LOCALHOST),
        server_port: server.port,
        server_name: domain.clone(),
        path,
        host: domain,
        uuid,
    });
    (server, transport, roots)
}

/// A REALITY exit no test dials, for a CDN-only config.
fn placeholder_config() -> TransportConfig {
    let (_, public) = reality_keypair().unwrap();
    TransportConfig {
        reality: RealityExit {
            server: Ipv4Addr::LOCALHOST,
            server_port: 1,
            server_name: SNI.parse().unwrap(),
            public_key: public,
            short_id: short_id().unwrap(),
            uuid: vless_uuid().unwrap(),
            flow: "xtls-rprx-vision",
        },
        cdn: None,
    }
}

fn target(port: u16) -> Target {
    Target::from(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

/// A TCP echo server; its port.
async fn echo() -> u16 {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut reader, mut writer) = stream.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
            });
        }
    });
    port
}

/// Sends `SIZE` patterned bytes through `stream` and expects them back.
async fn echoes<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static>(
    stream: S,
) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let sent: Vec<u8> = (0..SIZE).map(|i| (i * 31 + i / 7) as u8).collect();
    let expected = sent.clone();
    let writing = tokio::spawn(async move {
        writer.write_all(&sent).await.unwrap();
        // The upload ends here; the download must survive it on both exits.
        writer.shutdown().await.unwrap();
        writer
    });
    let mut got = vec![0; SIZE];
    tokio::time::timeout(Duration::from_secs(60), reader.read_exact(&mut got))
        .await
        .expect("the echo came back in time")
        .unwrap();
    assert!(got == expected, "the echo differed");
    let _writer = writing.await.unwrap();
}

async fn connected(config: &TransportConfig, exit: Exit, roots: Option<RootCertStore>) -> Client {
    let client = match roots {
        Some(roots) => Client::with_cdn_roots(None, roots),
        None => Client::new(None),
    };
    client.connect(config, exit).await.unwrap();
    client
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN and www.microsoft.com"]
async fn test_reality_exit_carries_tcp_both_ways() {
    let (_server, config) = reality_server();
    let client = connected(&config, Exit::Reality, None).await;
    let stream = client.connect_tcp(&target(echo().await)).await.unwrap();
    echoes(stream).await;
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN and www.microsoft.com"]
async fn test_reality_exit_switches_to_raw_for_inner_tls13() {
    let (_server, config) = reality_server();
    let client = connected(&config, Exit::Reality, None).await;
    let (key, certificate) = cdn_certificate(&SNI.parse().unwrap()).unwrap();
    let certificate = CertificateDer::from_pem_slice(certificate.as_str().as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.expose_text().as_bytes()).unwrap();
    let mut roots = RootCertStore::empty();
    roots.add(certificate.clone()).unwrap();
    let port = tls_echo(certificate, key);
    let stream = client.connect_tcp(&target(port)).await.unwrap();
    let inner = ClientConfig::builder_with_provider(Arc::new(tls::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connection =
        ClientConnection::new(Arc::new(inner), ServerName::try_from(SNI).unwrap()).unwrap();
    let stream = TlsStream::handshake(stream, connection, false)
        .await
        .unwrap();
    echoes(stream).await;
    // Only this test carries inner TLS, so any switch is its own: both ends went raw.
    assert!(switches::RAW_READS.load(Ordering::Relaxed) > 0);
    assert!(switches::RAW_WRITES.load(Ordering::Relaxed) > 0);
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_cdn_exit_carries_tls_to_a_target() {
    let (_server, config, mut roots) = cdn_server();
    let (key, certificate) = cdn_certificate(&"dns.groupn.test".parse().unwrap()).unwrap();
    let certificate = CertificateDer::from_pem_slice(certificate.as_str().as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.expose_text().as_bytes()).unwrap();
    roots.add(certificate.clone()).unwrap();
    let client = connected(&config, Exit::Cdn, Some(roots)).await;
    let port = tls_echo(certificate, key);
    let stream = client
        .connect_tls(&target(port), "dns.groupn.test")
        .await
        .unwrap();
    echoes(stream).await;
    let refused = client.connect_tls(&target(port), "other.groupn.test").await;
    assert!(matches!(refused, Err(Error::Tls(_))));
}

#[tokio::test]
async fn test_web_fetch_goes_direct_to_a_server_with_only_p256() {
    let (key, certificate) = cdn_certificate(&"localhost".parse().unwrap()).unwrap();
    let pem = certificate.as_str().to_owned();
    let certificate = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(key.expose_text().as_bytes()).unwrap();
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::SECP256R1];
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let port = serve_echo(Arc::new(config));
    let client = Client::new(None);
    let roots = crate::WebRoots::from_pem(&pem).unwrap();
    let stream = client
        .connect_web(crate::Route::Direct, "localhost", port, &roots)
        .await
        .unwrap();
    echoes(stream).await;
    let refused = client
        .connect_web(crate::Route::Exit, "localhost", port, &roots)
        .await;
    assert!(matches!(refused, Err(Error::NotConnected)));
}

/// A blocking TLS 1.3 echo server on loopback; its port.
fn tls_echo(certificate: CertificateDer<'static>, key: PrivateKeyDer<'static>) -> u16 {
    let config = ServerConfig::builder_with_provider(Arc::new(tls::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    serve_echo(Arc::new(config))
}

/// A blocking TLS echo server on loopback with `config`; its port.
fn serve_echo(config: Arc<ServerConfig>) -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        while let Ok((socket, _)) = listener.accept() {
            let connection = ServerConnection::new(Arc::clone(&config)).unwrap();
            let mut stream = StreamOwned::new(connection, socket);
            let mut buffer = vec![0; 64 * 1024];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 || stream.write_all(&buffer[..read]).is_err() {
                    break;
                }
                let _ = stream.flush();
            }
        }
    });
    port
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN and www.microsoft.com"]
async fn test_reality_exit_carries_udp() {
    let (_server, config) = reality_server();
    let client = connected(&config, Exit::Reality, None).await;
    udp_echoes(&client).await;
}

async fn udp_echoes(client: &Client) {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buffer = vec![0; 65_535];
        while let Ok((len, from)) = socket.recv_from(&mut buffer).await {
            let _ = socket.send_to(&buffer[..len], from).await;
        }
    });
    let (mut sender, mut receiver) = client.connect_udp(target(port)).await.unwrap();
    let mut buffer = vec![0; MAX_DATAGRAM];
    for len in [1, 100, 1200, 6000] {
        let sent: Vec<u8> = (0..len).map(|i| i as u8).collect();
        sender.send(&sent).await.unwrap();
        let received = tokio::time::timeout(Duration::from_secs(10), receiver.recv(&mut buffer))
            .await
            .expect("a datagram came back in time")
            .unwrap();
        assert_eq!(received, Some(len));
        assert_eq!(&buffer[..len], &sent[..]);
    }
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN and www.microsoft.com"]
async fn test_reality_exit_refuses_another_short_id() {
    let (_server, mut config) = reality_server();
    config.reality.short_id = short_id().unwrap();
    let error = Client::new(None)
        .connect(&config, Exit::Reality)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Tls(_)), "{error}");
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_cdn_exit_carries_tcp_both_ways() {
    let (_server, config, roots) = cdn_server();
    let client = connected(&config, Exit::Cdn, Some(roots)).await;
    let stream = client.connect_tcp(&target(echo().await)).await.unwrap();
    echoes(stream).await;
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_cdn_exit_carries_udp() {
    let (_server, config, roots) = cdn_server();
    let client = connected(&config, Exit::Cdn, Some(roots)).await;
    udp_echoes(&client).await;
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_cdn_exit_refuses_another_path() {
    let (_server, mut config, roots) = cdn_server();
    if let Some(cdn) = &mut config.cdn {
        cdn.path = cdn_path().unwrap();
    }
    let client = Client::with_cdn_roots(None, roots);
    let error = client.connect(&config, Exit::Cdn).await.unwrap_err();
    assert!(matches!(error, Error::WebSocket(_)), "{error}");
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_disconnect_ends_streams_and_refuses_dials() {
    let (_server, config, roots) = cdn_server();
    let client = connected(&config, Exit::Cdn, Some(roots)).await;
    let port = echo().await;
    let mut stream = client.connect_tcp(&target(port)).await.unwrap();
    stream.write_all(b"ping").await.unwrap();
    let mut buffer = [0; 4];
    stream.read_exact(&mut buffer).await.unwrap();
    client.disconnect();
    let ended = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer)).await;
    assert!(ended.expect("the read ended").is_err());
    assert!(matches!(
        client.connect_tcp(&target(port)).await,
        Err(Error::NotConnected)
    ));
}

#[tokio::test]
#[ignore = "needs SING_BOX_BIN"]
async fn test_a_failed_dial_reports_the_exit() {
    let (server, config, roots) = cdn_server();
    let (events, mut seen) = tokio::sync::mpsc::channel(4);
    let client = Client::with_cdn_roots(Some(events), roots);
    client.connect(&config, Exit::Cdn).await.unwrap();
    drop(server);
    assert!(client.connect_tcp(&target(1)).await.is_err());
    let event = tokio::time::timeout(Duration::from_secs(5), seen.recv())
        .await
        .expect("the failure was reported");
    assert!(matches!(event, Some(Event::ExitFailed(_))), "{event:?}");
}

//! Forwards one loopback port through one exit, for `spikes/transport/bench.sh` and for manual
//! checks: `forward LISTEN reality|cdn`, with the exit's settings in `GROUPN_*` environment
//! variables (never on the command line, where other users could read them).

use std::{env, fs, net::SocketAddr, process::ExitCode, time::Duration};

use overlay_core::{CdnExit, RealityExit, TransportConfig};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use shared::{CdnPath, DomainName, Exit, Host, RealityPublicKey, ShortId, VlessUuid};
use tokio::{
    io::{AsyncWriteExt, BufReader, copy_buf},
    net::{TcpListener, TcpStream},
    runtime::Builder,
};
use transport::{Client, Target};

const BUFFER: usize = 128 * 1024;
const CONNECT_TRIES: u32 = 50;

type Error = Box<dyn std::error::Error>;

fn var(name: &str) -> Result<String, Error> {
    env::var(name).map_err(|_| format!("{name} is not set").into())
}

fn exit_config(exit: Exit) -> Result<(TransportConfig, RootCertStore), Error> {
    let server: SocketAddr = var("GROUPN_SERVER")?.parse()?;
    let SocketAddr::V4(address) = server else {
        return Err("GROUPN_SERVER must be an IPv4 address".into());
    };
    let name: DomainName = var("GROUPN_SERVER_NAME")?.parse()?;
    let uuid: VlessUuid = var("GROUPN_UUID")?.parse()?;
    let mut roots = RootCertStore::empty();
    let cdn = match exit {
        Exit::Cdn => {
            let pem = fs::read(var("GROUPN_CERT")?)?;
            roots.add(CertificateDer::from_pem_slice(&pem)?)?;
            Some(CdnExit {
                server: Host::Ip(*address.ip()),
                server_port: address.port(),
                server_name: name.clone(),
                path: var("GROUPN_PATH")?.parse::<CdnPath>()?,
                host: name.clone(),
                uuid: uuid.clone(),
            })
        }
        Exit::Reality => None,
    };
    let (public_key, short_id) = match exit {
        Exit::Reality => (
            var("GROUPN_PUBLIC_KEY")?.parse::<RealityPublicKey>()?,
            var("GROUPN_SHORT_ID")?.parse::<ShortId>()?,
        ),
        Exit::Cdn => (
            RealityPublicKey::from_bytes([0; 32]),
            ShortId::from_bytes([0; 8]),
        ),
    };
    let reality = RealityExit {
        server: *address.ip(),
        server_port: address.port(),
        server_name: name,
        public_key,
        short_id,
        uuid,
        flow: "xtls-rprx-vision",
    };
    Ok((TransportConfig { reality, cdn }, roots))
}

async fn forward(
    client: &Client,
    target: &Target,
    local: TcpStream,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    local.set_nodelay(true)?;
    let remote = client.connect_tcp(target).await?;
    let (local_reader, mut local_writer) = local.into_split();
    let (remote_reader, mut remote_writer) = tokio::io::split(remote);
    let up = async move {
        let mut reader = BufReader::with_capacity(BUFFER, local_reader);
        copy_buf(&mut reader, &mut remote_writer).await?;
        remote_writer.shutdown().await
    };
    let down = async move {
        let mut reader = BufReader::with_capacity(BUFFER, remote_reader);
        copy_buf(&mut reader, &mut local_writer).await?;
        local_writer.shutdown().await
    };
    // Two tasks, as wgframe's client pumps a stream's two directions.
    let up = tokio::spawn(up);
    let down = tokio::spawn(down);
    up.await??;
    down.await??;
    Ok(())
}

async fn run(listen: &str, exit: Exit) -> Result<(), Error> {
    let target: SocketAddr = env::var("GROUPN_TARGET")
        .unwrap_or_else(|_| "127.0.0.1:7001".into())
        .parse()?;
    let target = Target::from(target);
    let (config, roots) = exit_config(exit)?;
    let client = match exit {
        Exit::Reality => Client::new(None),
        Exit::Cdn => Client::with_cdn_roots(None, roots),
    };
    // Bound first, so nothing else takes the port while the server starts.
    let listener = TcpListener::bind(listen).await?;
    let mut tries = 0;
    while let Err(error) = client.connect(&config, exit).await {
        tries += 1;
        if tries > CONNECT_TRIES {
            return Err(format!("the exit did not answer: {error}").into());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("forwarding {listen} through {}", exit.as_str());
    loop {
        let (local, _) = listener.accept().await?;
        let (client, target) = (client.clone(), target.clone());
        tokio::spawn(async move {
            if let Err(error) = forward(&client, &target, local).await {
                eprintln!("forward: {error}");
            }
        });
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let (listen, exit) = match arguments.as_slice() {
        [listen, exit] if exit == "reality" => (listen, Exit::Reality),
        [listen, exit] if exit == "cdn" => (listen, Exit::Cdn),
        _ => {
            eprintln!("usage: forward LISTEN reality|cdn (settings in GROUPN_* variables)");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("no runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = runtime.block_on(run(listen, exit)) {
        eprintln!("forward: {error}");
        runtime.shutdown_timeout(Duration::from_millis(100));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

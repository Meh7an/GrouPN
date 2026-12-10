//! Runs the spike server for the bench and the interop checks: `serve LISTEN`, with its settings
//! in `GROUPN_*` environment variables (never on the command line, where other users could read
//! them): `GROUPN_PRIVATE_KEY`, `GROUPN_SHORT_ID`, `GROUPN_UUID`, `GROUPN_SERVER_NAME`,
//! `GROUPN_TARGET` (host:port) and `GROUPN_FRAME` (`loopback`, or `inprocess:UDP_ADDRESS` to
//! carry wgframe streams in this process to WireGuard at that address).

use std::{env, net::SocketAddr, process::ExitCode, sync::Arc};

use reality_server::{
    Accepted, Config, Frame, Server, auth::Keys, server::FRAME_ADDRESS, target::Target,
};
use shared::{RealityPrivateKey, ShortId, VlessUuid};
use tokio::{net::TcpListener, runtime::Builder};

type Error = Box<dyn std::error::Error>;

fn var(name: &str) -> Result<String, Error> {
    env::var(name).map_err(|_| format!("{name} is not set").into())
}

async fn config() -> Result<Config, Error> {
    let private_key: RealityPrivateKey = var("GROUPN_PRIVATE_KEY")?.parse()?;
    let short_id: ShortId = var("GROUPN_SHORT_ID")?.parse()?;
    let uuid: VlessUuid = var("GROUPN_UUID")?.parse()?;
    let keys = Keys::new(
        private_key.expose_bytes(),
        vec![*short_id.expose_bytes()],
        vec![var("GROUPN_SERVER_NAME")?],
        None,
    )
    .map_err(|_| "GROUPN_PRIVATE_KEY is not an X25519 key")?;
    let target = var("GROUPN_TARGET")?;
    let (host, port) = target
        .rsplit_once(':')
        .ok_or("GROUPN_TARGET must be host:port")?;
    let frame = match var("GROUPN_FRAME")?.as_str() {
        "loopback" => Frame::Loopback,
        other => {
            let udp = other
                .strip_prefix("inprocess:")
                .ok_or("GROUPN_FRAME must be loopback or inprocess:UDP_ADDRESS")?
                .parse::<SocketAddr>()?;
            Frame::InProcess(wgframe::ServerConfig::new(FRAME_ADDRESS, udp))
        }
    };
    Ok(Config {
        keys,
        target: Target::new(host, port.parse()?).await?,
        users: vec![*uuid.expose_bytes()],
        frame,
    })
}

async fn run(listen: &str) -> Result<(), Error> {
    let server = Arc::new(Server::new(config().await?)?);
    let listener = TcpListener::bind(listen).await?;
    println!("serving REALITY on {listen}");
    loop {
        let (stream, from) = listener.accept().await?;
        let server = Arc::clone(&server);
        tokio::spawn(async move {
            match server.accept(stream).await {
                Ok(Accepted::Reality { stream, flight }) => {
                    println!("{from}: REALITY, flight {flight:?}");
                    if let Err(error) = server.serve(*stream, from).await {
                        eprintln!("{from}: {error}");
                    }
                }
                Ok(Accepted::Relayed(fallback)) => println!("{from}: relayed, {fallback:?}"),
                Err(error) => eprintln!("{from}: {error}"),
            }
        });
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [listen] = arguments.as_slice() else {
        eprintln!("usage: serve LISTEN (settings in GROUPN_* variables)");
        return ExitCode::FAILURE;
    };
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("no runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = runtime.block_on(run(listen)) {
        eprintln!("serve: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

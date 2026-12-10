//! Dials the REALITY exit again and again, as the agent's probe does, and prints one line per
//! handshake: `reality_dials COUNT [PAUSE_MS]`, with the exit's settings in the same `GROUPN_*`
//! environment variables as `forward`. Each line is the start (Unix ms), the time taken (ms)
//! and `ok` or the error.

use std::{
    env,
    net::SocketAddr,
    process::ExitCode,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use overlay_core::{RealityExit, TransportConfig};
use shared::{DomainName, Exit, RealityPublicKey, ShortId, VlessUuid};
use tokio::runtime::Builder;
use transport::Client;

type Error = Box<dyn std::error::Error>;

fn var(name: &str) -> Result<String, Error> {
    env::var(name).map_err(|_| format!("{name} is not set").into())
}

fn config() -> Result<TransportConfig, Error> {
    let server: SocketAddr = var("GROUPN_SERVER")?.parse()?;
    let SocketAddr::V4(address) = server else {
        return Err("GROUPN_SERVER must be an IPv4 address".into());
    };
    let reality = RealityExit {
        server: *address.ip(),
        server_port: address.port(),
        server_name: var("GROUPN_SERVER_NAME")?.parse::<DomainName>()?,
        public_key: var("GROUPN_PUBLIC_KEY")?.parse::<RealityPublicKey>()?,
        short_id: var("GROUPN_SHORT_ID")?.parse::<ShortId>()?,
        uuid: var("GROUPN_UUID")?.parse::<VlessUuid>()?,
        flow: "xtls-rprx-vision",
    };
    Ok(TransportConfig { reality, cdn: None })
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

async fn run(count: u32, pause: Duration) -> Result<(), Error> {
    let config = config()?;
    let client = Client::new(None);
    for _ in 0..count {
        let started = unix_ms();
        let clock = Instant::now();
        let outcome = client.connect(&config, Exit::Reality).await;
        let elapsed = clock.elapsed().as_millis();
        match outcome {
            Ok(()) => println!("{started}\t{elapsed}\tok"),
            Err(error) => println!("{started}\t{elapsed}\t{error}"),
        }
        tokio::time::sleep(pause).await;
    }
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let parsed = match arguments.as_slice() {
        [count] => count.parse().ok().map(|count| (count, 0)),
        [count, pause] => count.parse().ok().zip(pause.parse().ok()),
        _ => None,
    };
    let Some((count, pause)) = parsed else {
        eprintln!("usage: reality_dials COUNT [PAUSE_MS] (settings in GROUPN_* variables)");
        return ExitCode::FAILURE;
    };
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("no runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = runtime.block_on(run(count, Duration::from_millis(pause))) {
        eprintln!("reality_dials: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

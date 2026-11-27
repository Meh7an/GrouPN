//! The IPC spike binary: `serve`, `whoami` and `watch` over this OS's local transport.

use std::{env, process::ExitCode, time::Duration};

use anyhow::{Context, Result, bail};
use ipc_spike::proto::{WatchRequest, WhoAmIRequest, spike_client::SpikeClient};
use tokio::time::{Instant, timeout_at};
use tonic::transport::Channel;

const USAGE: &str = "usage: ipc-spike serve ADDRESS [GROUP] | whoami ADDRESS | \
                     watch ADDRESS SECONDS [INTERVAL_MS]\n\
                     ADDRESS is a pipe name (NAME or \\\\.\\pipe\\NAME) on Windows and a socket \
                     path on Linux and macOS, where serve also takes the allowed group (a gid \
                     or a name)";
#[cfg(windows)]
const PIPE_PREFIX: &str = r"\\.\pipe\";
const DEFAULT_INTERVAL_MS: u32 = 1000;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: &[&str]) -> Result<()> {
    match args {
        ["serve", address, rest @ ..] => serve(address, rest).await,
        ["whoami", address] => whoami(address).await,
        ["watch", address, seconds] => watch(address, seconds.parse()?, DEFAULT_INTERVAL_MS).await,
        ["watch", address, seconds, interval] => {
            watch(address, seconds.parse()?, interval.parse()?).await
        }
        _ => bail!(USAGE),
    }
}

#[cfg(windows)]
async fn serve(address: &str, rest: &[&str]) -> Result<()> {
    use ipc_spike::{pipe, win_security};

    if !rest.is_empty() {
        bail!(USAGE);
    }
    let name = pipe_name(address);
    let sddl = win_security::pipe_sddl(&win_security::current_user_sid()?);
    let incoming = pipe::incoming(&name, &sddl).with_context(|| format!("creating pipe {name}"))?;
    println!(
        "serving on {name} as pid {}, DACL {sddl}",
        std::process::id()
    );
    serve_incoming(incoming).await
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn serve(address: &str, rest: &[&str]) -> Result<()> {
    use std::path::Path;

    use ipc_spike::uds;

    let [group] = rest else { bail!(USAGE) };
    let gid = uds::resolve_group(group).with_context(|| format!("resolving group {group}"))?;
    let path = Path::new(address);
    uds::prepare(path, gid).with_context(|| format!("preparing socket {address}"))?;
    let incoming = uds::incoming(path, gid).with_context(|| format!("binding socket {address}"))?;
    println!(
        "serving on {address}, group {gid}, mode {:o}",
        uds::SOCKET_MODE
    );
    serve_incoming(incoming).await
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
async fn serve(_address: &str, _rest: &[&str]) -> Result<()> {
    bail!("the spike has no transport for this OS")
}

/// Serves the spike service on the authorized connections from `incoming` until it ends.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
async fn serve_incoming<T>(
    incoming: tokio_stream::wrappers::ReceiverStream<std::io::Result<ipc_spike::PeerConn<T>>>,
) -> Result<()>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use ipc_spike::{SpikeService, proto::spike_server::SpikeServer};
    use tonic::transport::Server;

    Server::builder()
        .add_service(SpikeServer::new(SpikeService))
        .serve_with_incoming(incoming)
        .await?;
    Ok(())
}

#[cfg(windows)]
async fn channel(address: &str) -> Result<Channel> {
    Ok(ipc_spike::pipe::channel(&pipe_name(address)).await?)
}

/// Accepts a bare pipe name too, since shells mangle the `\\.\pipe\` prefix.
#[cfg(windows)]
fn pipe_name(address: &str) -> String {
    if address.starts_with(PIPE_PREFIX) {
        address.to_owned()
    } else {
        format!("{PIPE_PREFIX}{address}")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn channel(address: &str) -> Result<Channel> {
    Ok(ipc_spike::uds::channel(std::path::Path::new(address)).await?)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
async fn channel(_address: &str) -> Result<Channel> {
    bail!("the spike has no transport for this OS")
}

async fn connect(address: &str) -> Result<SpikeClient<Channel>> {
    let channel = channel(address)
        .await
        .with_context(|| format!("connecting to {address}"))?;
    Ok(SpikeClient::new(channel))
}

async fn whoami(address: &str) -> Result<()> {
    let caller = connect(address)
        .await?
        .who_am_i(WhoAmIRequest {})
        .await?
        .into_inner();
    println!(
        "user {} pid {} admin {} ({}); my pid {}",
        caller.user,
        caller.pid,
        caller.admin,
        caller.detail,
        std::process::id()
    );
    Ok(())
}

async fn watch(address: &str, seconds: u64, interval_ms: u32) -> Result<()> {
    let mut stream = connect(address)
        .await?
        .watch(WatchRequest { interval_ms })
        .await?
        .into_inner();
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut expected = 0;
    loop {
        let Ok(message) = timeout_at(deadline, stream.message()).await else {
            break;
        };
        let Some(tick) = message? else {
            bail!("the server ended the stream after {expected} ticks");
        };
        if tick.seq != expected {
            bail!("tick gap: expected {expected}, got {}", tick.seq);
        }
        expected += 1;
    }
    println!("held the stream for {seconds} s: {expected} ticks, no gaps");
    Ok(())
}

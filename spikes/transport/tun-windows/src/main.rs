//! M0.10 spike: a Rust-owned TUN on Windows (wintun through tun-rs) with smoltcp as the
//! userspace TCP stack, plus `blast`, a one-stream throughput test.

mod blast;
// Only the Windows TUN drives the stack in the binary; elsewhere it is built for its tests.
#[cfg_attr(not(windows), allow(dead_code))]
mod stack;
#[cfg(windows)]
mod wintun;

use std::{
    collections::HashMap,
    env,
    net::{SocketAddr, TcpListener},
    process::ExitCode,
    str::FromStr,
};

use anyhow::{Context, bail};

use crate::blast::Direction;

const USAGE: &str = "usage:
  tun-windows run --wintun <wintun.dll> --forward <port>=<addr:port>...
                  [--mtu 9000] [--ring <bytes>] [--tcp-buffer <bytes>]
  tun-windows blast-server --listen <addr:port>
  tun-windows blast --connect <addr:port> [--secs 30] [--down]";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let (command, rest) = args
        .split_first()
        .map_or(("", &[][..]), |(command, rest)| (command.as_str(), rest));
    let result = match command {
        "run" => run(rest),
        "blast-server" => blast_server(rest),
        "blast" => blast_client(rest),
        _ => Err(anyhow::anyhow!(USAGE)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn run(args: &[String]) -> anyhow::Result<()> {
    use std::{
        io::BufRead,
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread,
    };

    const DEFAULT_MTU: u16 = 9000;
    const DEFAULT_RING: u32 = 4 * 1024 * 1024;
    const DEFAULT_TCP_BUFFER: usize = 2 * 1024 * 1024;

    let options = Options::parse(
        args,
        &["wintun", "forward", "mtu", "ring", "tcp-buffer"],
        &[],
    )?;
    let wintun_dll = Path::new(options.one("wintun")?);
    let mtu = options.number("mtu", DEFAULT_MTU)?;
    let ring = options.number("ring", DEFAULT_RING)?;
    let tcp_buffer = options.number("tcp-buffer", DEFAULT_TCP_BUFFER)?;
    let forwards = parse_forwards(options.all("forward"))?;
    if forwards.is_empty() {
        bail!("give at least one --forward\n{USAGE}");
    }

    let adapter = wintun::Adapter::open(wintun_dll, mtu, ring)
        .context("creating the wintun adapter (this needs an elevated terminal)")?;
    wintun::add_route(adapter.index()).context("adding the bench route")?;
    println!(
        "ready: adapter {} (index {}), route {} into it, mtu {mtu}; press Enter to stop",
        wintun::ADAPTER_NAME,
        adapter.index(),
        wintun::ROUTE
    );

    let stop = Arc::new(AtomicBool::new(false));
    let waker = adapter.waker();
    {
        let stop = Arc::clone(&stop);
        let waker = Arc::clone(&waker);
        thread::spawn(move || {
            // Enter or end of input; Ctrl+C would skip the cleanup below.
            let _ = std::io::stdin().lock().read_line(&mut String::new());
            stop.store(true, Ordering::Release);
            waker.wake();
        });
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let config = stack::Config {
        mtu: usize::from(mtu),
        address: wintun::STACK_ADDRESS,
        prefix_len: wintun::PREFIX_LEN,
        tcp_buffer,
        forwards,
    };
    let result = stack::run(&mut adapter.io(), waker, &config, runtime.handle(), &stop);
    let route = wintun::delete_route(adapter.index());
    drop(adapter);
    let stats = result.context("the stack stopped on a device error")?;
    route.context("deleting the bench route")?;
    println!(
        "stopped: {} packets in ({} bytes), {} out ({} bytes), {} flows opened, {} closed",
        stats.packets_in,
        stats.bytes_in,
        stats.packets_out,
        stats.bytes_out,
        stats.flows_opened,
        stats.flows_closed
    );
    Ok(())
}

#[cfg(not(windows))]
fn run(_args: &[String]) -> anyhow::Result<()> {
    bail!("run needs Windows and wintun")
}

/// `<port>=<addr:port>` pairs.
#[cfg(windows)]
fn parse_forwards(specs: &[String]) -> anyhow::Result<HashMap<u16, SocketAddr>> {
    specs
        .iter()
        .map(|spec| {
            let (port, target) = spec
                .split_once('=')
                .with_context(|| format!("--forward {spec}: expected <port>=<addr:port>"))?;
            let port = port
                .parse()
                .with_context(|| format!("--forward {spec}: bad port"))?;
            let target = target
                .parse()
                .with_context(|| format!("--forward {spec}: bad target"))?;
            Ok((port, target))
        })
        .collect()
}

fn blast_server(args: &[String]) -> anyhow::Result<()> {
    let options = Options::parse(args, &["listen"], &[])?;
    let listener = TcpListener::bind(options.one("listen")?)?;
    println!("blast server on {}", listener.local_addr()?);
    blast::serve(&listener)?;
    Ok(())
}

fn blast_client(args: &[String]) -> anyhow::Result<()> {
    const DEFAULT_SECS: u32 = 30;

    let options = Options::parse(args, &["connect", "secs"], &["down"])?;
    let addr: SocketAddr = options
        .one("connect")?
        .parse()
        .context("--connect: expected <addr:port>")?;
    let secs = options.number("secs", DEFAULT_SECS)?;
    let direction = if options.flag("down") {
        Direction::Down
    } else {
        Direction::Up
    };
    println!("{}", blast::run(addr, direction, secs)?);
    Ok(())
}

/// `--name value` options, where a name may repeat, and bare `--flag`s.
#[derive(Debug, Default)]
struct Options {
    values: HashMap<String, Vec<String>>,
    flags: Vec<String>,
}

impl Options {
    fn parse(args: &[String], names: &[&str], flags: &[&str]) -> anyhow::Result<Self> {
        let mut options = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let Some(name) = arg.strip_prefix("--") else {
                bail!("unexpected argument {arg}\n{USAGE}");
            };
            if flags.contains(&name) {
                options.flags.push(name.to_owned());
            } else if names.contains(&name) {
                let value = args
                    .next()
                    .with_context(|| format!("--{name} needs a value"))?;
                options
                    .values
                    .entry(name.to_owned())
                    .or_default()
                    .push(value.clone());
            } else {
                bail!("unknown option --{name}\n{USAGE}");
            }
        }
        Ok(options)
    }

    fn all(&self, name: &str) -> &[String] {
        self.values.get(name).map_or(&[], Vec::as_slice)
    }

    fn one(&self, name: &str) -> anyhow::Result<&str> {
        match self.all(name) {
            [value] => Ok(value),
            [] => bail!("--{name} is required\n{USAGE}"),
            _ => bail!("--{name} given more than once"),
        }
    }

    fn number<T: FromStr>(&self, name: &str, default: T) -> anyhow::Result<T>
    where
        T::Err: std::error::Error + Send + Sync + 'static,
    {
        if self.all(name).is_empty() {
            return Ok(default);
        }
        self.one(name)?
            .parse()
            .with_context(|| format!("--{name}: not a number"))
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|flag| flag == name)
    }
}

//! The traffic for the measurements: `echo` on the far side, `flows` for short flows, `blast` for
//! bulk TCP. Plain blocking sockets, so nothing here depends on the router.

use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use crate::args::Args;

const REPLY_TIMEOUT: Duration = Duration::from_secs(2);
const BLAST_CHUNK: usize = 128 * 1024;
const UP: u8 = b'u';
const DOWN: u8 = b'd';

/// `echo --tcp P --udp P[,P...]`: answers every TCP connection and datagram with what it got.
///
/// # Errors
/// A port could not be bound.
pub fn echo(args: &mut Args) -> Result<()> {
    let tcp: u16 = args.required("tcp")?;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, tcp))
        .with_context(|| format!("cannot listen on TCP {tcp}"))?;
    for port in args.list("udp") {
        let port: u16 = port.parse()?;
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))
            .with_context(|| format!("cannot bind UDP {port}"))?;
        thread::spawn(move || {
            let mut buffer = [0u8; 2048];
            while let Ok((len, from)) = socket.recv_from(&mut buffer) {
                let _ = socket.send_to(&buffer[..len], from);
            }
        });
    }
    let blast: Option<u16> = args.text("blast").map(str::parse).transpose()?;
    if let Some(port) = blast {
        let sink = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
            .with_context(|| format!("cannot listen on TCP {port}"))?;
        thread::spawn(move || {
            for stream in sink.incoming().flatten() {
                thread::spawn(move || blast_peer(stream));
            }
        });
    }
    println!("echo pid {} on TCP {tcp}", std::process::id());
    for stream in listener.incoming().flatten() {
        thread::spawn(move || {
            let mut stream = stream;
            let mut buffer = [0u8; 2048];
            while let Ok(len) = stream.read(&mut buffer) {
                if len == 0 || stream.write_all(&buffer[..len]).is_err() {
                    break;
                }
            }
        });
    }
    Ok(())
}

/// `flows --target IP --tcp P --udp P --count N [--gap-ms G] [--threads T] [--fire 1]
/// [--names SUFFIX] [--only tcp,udp,dns,names]`: N short TCP flows, N one-datagram UDP flows,
/// N DNS queries from fresh sockets to the target's port 53, and with `--names`, N lookups of
/// fresh names through the OS resolver. `--threads` runs each kind from T threads at once;
/// `--fire` sends each UDP datagram and closes its socket without waiting for the reply.
///
/// # Errors
/// Bad options.
pub fn flows(args: &mut Args) -> Result<()> {
    let target: Ipv4Addr = args.required("target")?;
    let tcp: u16 = args.required("tcp")?;
    let udp: u16 = args.required("udp")?;
    let count: usize = args.or("count", 200)?;
    let threads: usize = args.or("threads", 1)?;
    let gap = Duration::from_millis(args.or("gap-ms", 20)?);
    let fire = args.or("fire", 0u8)? == 1;
    let names = args.text("names").map(str::to_owned);
    let only = args.list("only");
    let wanted = |kind: &str| only.is_empty() || only.iter().any(|name| name == kind);
    let pacing = Pacing {
        count,
        threads,
        gap,
    };
    println!("flows pid {}", std::process::id());

    if wanted("tcp") {
        let ok = pacing.run(|_| short_tcp((target, tcp).into()).is_ok());
        println!("tcp: {ok} of {count} answered");
    }
    if wanted("udp") {
        let ok = pacing.run(|_| one_datagram((target, udp).into(), b"x", fire).is_ok());
        println!("udp (fire {fire}): {ok} of {count} sent and answered");
    }
    if wanted("dns") {
        let ok = pacing.run(|index| {
            let query = dns_query(index as u16, "example.com");
            one_datagram((target, 53).into(), &query, fire).is_ok()
        });
        println!("dns from this process (fire {fire}): {ok} of {count} sent and answered");
    }
    if let Some(suffix) = names.filter(|_| wanted("names")) {
        let run = std::process::id();
        let ok = pacing.run(|index| {
            let name = format!("p{run}-{index}.{suffix}:443");
            name.to_socket_addrs().is_ok()
        });
        println!("dns through the OS resolver: {ok} of {count} resolved");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct Pacing {
    count: usize,
    threads: usize,
    gap: Duration,
}

impl Pacing {
    /// Runs `flow` `count` times over `threads` threads, `gap` apart in each; counts successes.
    fn run(self, flow: impl Fn(usize) -> bool + Sync) -> usize {
        let threads = self.threads.max(1);
        thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|worker| {
                    let flow = &flow;
                    scope.spawn(move || {
                        (worker..self.count)
                            .step_by(threads)
                            .filter(|&index| {
                                let ok = flow(index);
                                thread::sleep(self.gap);
                                ok
                            })
                            .count()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap_or(0))
                .sum()
        })
    }
}

fn short_tcp(target: SocketAddr) -> Result<()> {
    let mut stream = TcpStream::connect_timeout(&target, REPLY_TIMEOUT)?;
    stream.set_read_timeout(Some(REPLY_TIMEOUT))?;
    stream.write_all(b"x")?;
    let mut reply = [0u8; 1];
    stream.read_exact(&mut reply)?;
    Ok(())
}

fn one_datagram(target: SocketAddr, payload: &[u8], fire: bool) -> Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_read_timeout(Some(REPLY_TIMEOUT))?;
    socket.send_to(payload, target)?;
    if fire {
        return Ok(());
    }
    let mut reply = [0u8; 2048];
    socket.recv_from(&mut reply)?;
    Ok(())
}

/// A standard query for `name`'s A record.
fn dns_query(id: u16, name: &str) -> Vec<u8> {
    let mut query = Vec::with_capacity(32 + name.len());
    query.extend_from_slice(&id.to_be_bytes());
    query.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        query.push(label.len() as u8);
        query.extend_from_slice(label.as_bytes());
    }
    query.extend_from_slice(&[0, 0, 1, 0, 1]);
    query
}

/// `blast --target IP:P --dir up|down --seconds S`: one TCP stream for S seconds against
/// `echo --blast P`, printing Mbps.
///
/// # Errors
/// Bad options, or the stream failed.
pub fn blast(args: &mut Args) -> Result<()> {
    let target: SocketAddr = args.required("target")?;
    let seconds: u64 = args.or("seconds", 30)?;
    let direction = match args.or("dir", "up".to_owned())?.as_str() {
        "up" => UP,
        "down" => DOWN,
        other => bail!("--dir {other:?}: up or down"),
    };
    let mut stream = TcpStream::connect_timeout(&target, REPLY_TIMEOUT)?;
    stream.set_nodelay(true)?;
    stream.write_all(&[direction])?;
    stream.write_all(&seconds.to_be_bytes())?;
    let start = Instant::now();
    let bytes = if direction == UP {
        send_for(&mut stream, Duration::from_secs(seconds))?
    } else {
        receive_all(&mut stream)?
    };
    let elapsed = start.elapsed().as_secs_f64();
    println!(
        "{} {:.0} Mbps ({bytes} bytes in {elapsed:.2} s)",
        if direction == UP { "up" } else { "down" },
        bytes as f64 * 8.0 / elapsed / 1e6
    );
    Ok(())
}

fn blast_peer(mut stream: TcpStream) {
    let mut head = [0u8; 9];
    if stream.read_exact(&mut head).is_err() {
        return;
    }
    let mut seconds = [0u8; 8];
    seconds.copy_from_slice(&head[1..]);
    let seconds = Duration::from_secs(u64::from_be_bytes(seconds));
    let _ = if head[0] == DOWN {
        send_for(&mut stream, seconds)
    } else {
        receive_all(&mut stream)
    };
}

fn send_for(stream: &mut TcpStream, seconds: Duration) -> Result<u64> {
    let chunk = vec![0x5au8; BLAST_CHUNK];
    let end = Instant::now() + seconds;
    let mut sent = 0u64;
    while Instant::now() < end {
        stream.write_all(&chunk)?;
        sent += BLAST_CHUNK as u64;
    }
    stream.shutdown(std::net::Shutdown::Write)?;
    Ok(sent)
}

fn receive_all(stream: &mut TcpStream) -> Result<u64> {
    let mut buffer = vec![0u8; BLAST_CHUNK];
    let mut received = 0u64;
    loop {
        let len = stream.read(&mut buffer)?;
        if len == 0 {
            return Ok(received);
        }
        received += len as u64;
    }
}

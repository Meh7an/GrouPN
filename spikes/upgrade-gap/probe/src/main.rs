use std::{
    env,
    error::Error,
    io::{self, ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const USAGE: &str = "usage:
  upgrade-probe serve <listen-addr:port>
  upgrade-probe watch <target-addr:port> [--interval-ms 50] [--secs 120]";

const RECONNECT_EVERY: Duration = Duration::from_millis(250);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const PROBE_LEN: usize = 8;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let outcome = match args.first().map(String::as_str) {
        Some("serve") => args
            .get(1)
            .ok_or_else(|| USAGE.into())
            .and_then(|addr| serve(addr)),
        Some("watch") => WatchConfig::parse(&args[1..]).and_then(watch),
        _ => Err(USAGE.into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn serve(addr: &str) -> Result<()> {
    let udp = UdpSocket::bind(addr)?;
    let tcp = TcpListener::bind(addr)?;
    println!("serving UDP and TCP echo on {}", tcp.local_addr()?);
    thread::spawn(move || echo_udp(&udp));
    for stream in tcp.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(move || echo_tcp(stream));
            }
            Err(error) => eprintln!("accept: {error}"),
        }
    }
    Ok(())
}

fn echo_udp(socket: &UdpSocket) {
    let mut buffer = [0u8; 64];
    loop {
        match socket.recv_from(&mut buffer) {
            Ok((len, from)) => {
                let _ = socket.send_to(&buffer[..len], from);
            }
            Err(error) => eprintln!("udp: {error}"),
        }
    }
}

fn echo_tcp(mut stream: TcpStream) {
    let peer = stream
        .peer_addr()
        .map(|addr| addr.to_string())
        .unwrap_or_default();
    let _ = stream.set_nodelay(true);
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(len) => {
                if stream.write_all(&buffer[..len]).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    println!("{} tcp session from {peer} ended", Clock::new().now());
}

#[derive(Debug, Clone, Copy)]
struct WatchConfig {
    target: SocketAddr,
    interval: Duration,
    run_for: Duration,
}

impl WatchConfig {
    fn parse(args: &[String]) -> Result<Self> {
        let target = args.first().ok_or(USAGE)?.parse()?;
        let mut config = Self {
            target,
            interval: Duration::from_millis(50),
            run_for: Duration::from_secs(120),
        };
        let mut rest = args[1..].iter();
        while let Some(flag) = rest.next() {
            let value: u64 = rest.next().ok_or(USAGE)?.parse()?;
            match flag.as_str() {
                "--interval-ms" => config.interval = Duration::from_millis(value),
                "--secs" => config.run_for = Duration::from_secs(value),
                _ => return Err(USAGE.into()),
            }
        }
        Ok(config)
    }

    /// A probe counts as a gap once this long passes without an answer.
    fn stall_after(&self) -> Duration {
        self.interval * 3
    }
}

/// Wall-clock UTC stamps taken from one monotonic clock, so stamps stay ordered.
#[derive(Debug, Clone, Copy)]
struct Clock {
    started: Instant,
    started_wall: SystemTime,
}

impl Clock {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            started_wall: SystemTime::now(),
        }
    }

    fn now(&self) -> String {
        self.at(Instant::now())
    }

    fn at(&self, instant: Instant) -> String {
        let wall = self.started_wall + instant.saturating_duration_since(self.started);
        format_utc(wall.duration_since(UNIX_EPOCH).unwrap_or_default())
    }
}

fn format_utc(since_epoch: Duration) -> String {
    let secs = since_epoch.as_secs();
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let of_day = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
        since_epoch.subsec_millis()
    )
}

/// Howard Hinnant's days-to-civil algorithm, for dates after 1970.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn watch(config: WatchConfig) -> Result<()> {
    let clock = Clock::new();
    let deadline = clock.started + config.run_for;
    println!(
        "{} watch {} every {:?} for {:?}",
        clock.now(),
        config.target,
        config.interval,
        config.run_for
    );
    let udp = thread::spawn(move || watch_udp(config, clock, deadline));
    let tcp = thread::spawn(move || watch_tcp(config, clock, deadline));
    let udp = udp.join().map_err(|_| "the UDP watcher panicked")??;
    let tcp = tcp.join().map_err(|_| "the TCP watcher panicked")?;
    println!(
        "{} summary udp sent={} answered={} longest_gap_ms={} gaps={} longest_silence_ms={}",
        clock.now(),
        udp.sent,
        udp.answered,
        udp.longest_gap.as_millis(),
        udp.gaps,
        udp.longest_silence.as_millis()
    );
    println!(
        "{} summary tcp sessions={} drops={} longest_stall_ms={} longest_down_ms={}",
        clock.now(),
        tcp.sessions,
        tcp.drops,
        tcp.longest_stall.as_millis(),
        tcp.longest_down.as_millis()
    );
    Ok(())
}

#[derive(Debug, Default)]
struct UdpReport {
    sent: usize,
    answered: usize,
    gaps: usize,
    longest_gap: Duration,
    longest_silence: Duration,
}

fn watch_udp(config: WatchConfig, clock: Clock, deadline: Instant) -> Result<UdpReport> {
    let socket = UdpSocket::bind(if config.target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })?;
    socket.set_read_timeout(Some(config.interval / 2))?;
    let mut sent_at: Vec<Instant> = Vec::new();
    let mut answered: Vec<bool> = Vec::new();
    let mut next_send = Instant::now();
    let mut buffer = [0u8; 64];
    // The overlay rides TCP, so a cut delays answers rather than losing them: silence between
    // answers is the gap a user sees, loss alone is not.
    let mut last_answer = Instant::now();
    let mut longest_silence = Duration::ZERO;
    while Instant::now() < deadline {
        if Instant::now() >= next_send {
            let seq = sent_at.len() as u64;
            sent_at.push(Instant::now());
            answered.push(false);
            if let Err(error) = socket.send_to(&seq.to_be_bytes(), config.target)
                && (seq == 0 || answered.get(seq as usize - 1) == Some(&true))
            {
                println!("{} udp send failed seq={seq}: {error}", clock.now());
            }
            next_send += config.interval;
        }
        match socket.recv_from(&mut buffer) {
            Ok((PROBE_LEN, _)) => {
                let seq = u64::from_be_bytes(buffer[..PROBE_LEN].try_into()?) as usize;
                if let Some(slot) = answered.get_mut(seq) {
                    *slot = true;
                }
                let silence = last_answer.elapsed();
                if silence >= config.stall_after() {
                    longest_silence = longest_silence.max(silence);
                    println!(
                        "{} udp silence {}ms from {}",
                        clock.now(),
                        silence.as_millis(),
                        clock.at(last_answer)
                    );
                }
                last_answer = Instant::now();
            }
            Ok(_) => {}
            Err(error) if is_timeout(&error) => {}
            Err(_) => thread::sleep(config.interval / 4),
        }
    }
    let mut report = udp_gaps(&sent_at, &answered, config, clock);
    report.longest_silence = longest_silence;
    Ok(report)
}

/// A gap runs from the first unanswered probe to the next answered one; a lone loss is noise.
fn udp_gaps(
    sent_at: &[Instant],
    answered: &[bool],
    config: WatchConfig,
    clock: Clock,
) -> UdpReport {
    let mut report = UdpReport {
        sent: sent_at.len(),
        answered: answered.iter().filter(|done| **done).count(),
        ..UdpReport::default()
    };
    let mut gap_start: Option<usize> = None;
    for (seq, done) in answered.iter().enumerate() {
        match (done, gap_start) {
            (false, None) => gap_start = Some(seq),
            (true, Some(start)) => {
                let length = sent_at[seq] - sent_at[start];
                if length >= config.stall_after() {
                    report.gaps += 1;
                    report.longest_gap = report.longest_gap.max(length);
                    println!(
                        "{} udp gap {}ms from {} to {} (probes {start}..{seq})",
                        clock.at(sent_at[seq]),
                        length.as_millis(),
                        clock.at(sent_at[start]),
                        clock.at(sent_at[seq])
                    );
                }
                gap_start = None;
            }
            _ => {}
        }
    }
    if let Some(start) = gap_start {
        println!(
            "{} udp unanswered from {} to the end",
            clock.now(),
            clock.at(sent_at[start])
        );
    }
    report
}

#[derive(Debug, Default)]
struct TcpReport {
    sessions: usize,
    drops: usize,
    longest_stall: Duration,
    longest_down: Duration,
}

fn watch_tcp(config: WatchConfig, clock: Clock, deadline: Instant) -> TcpReport {
    let mut report = TcpReport::default();
    let mut down_since: Option<Instant> = None;
    while Instant::now() < deadline {
        match TcpStream::connect_timeout(&config.target, CONNECT_TIMEOUT) {
            Ok(stream) => {
                report.sessions += 1;
                if let Some(since) = down_since.take() {
                    let down = since.elapsed();
                    report.longest_down = report.longest_down.max(down);
                    println!(
                        "{} tcp new session after {}ms down",
                        clock.now(),
                        down.as_millis()
                    );
                }
                let ended = hold_session(stream, config, clock, deadline, &mut report);
                if let Some(error) = ended {
                    report.drops += 1;
                    println!("{} tcp session dropped: {error}", clock.now());
                    down_since = Some(Instant::now());
                }
            }
            Err(error) => {
                if down_since.is_none() {
                    println!("{} tcp connect failed: {error}", clock.now());
                    down_since = Some(Instant::now());
                }
                thread::sleep(RECONNECT_EVERY);
            }
        }
    }
    report
}

/// Holds one stream until the deadline; returns why it ended early, if it did.
fn hold_session(
    stream: TcpStream,
    config: WatchConfig,
    clock: Clock,
    deadline: Instant,
    report: &mut TcpReport,
) -> Option<String> {
    let broken = Arc::new(AtomicBool::new(false));
    let write_error = Arc::new(Mutex::new(None));
    let writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(error) => return Some(error.to_string()),
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(config.interval));
    let sender = {
        let broken = Arc::clone(&broken);
        let write_error = Arc::clone(&write_error);
        thread::spawn(move || send_probes(writer, config.interval, deadline, &broken, &write_error))
    };
    let ended = read_echoes(stream, config, clock, deadline, &broken, report);
    broken.store(true, Ordering::Relaxed);
    let _ = sender.join();
    let written = write_error.lock().ok().and_then(|mut slot| slot.take());
    ended.or(written)
}

fn send_probes(
    mut stream: TcpStream,
    interval: Duration,
    deadline: Instant,
    broken: &AtomicBool,
    write_error: &Mutex<Option<String>>,
) {
    let mut seq = 0u64;
    while Instant::now() < deadline && !broken.load(Ordering::Relaxed) {
        if let Err(error) = stream.write_all(&seq.to_be_bytes()) {
            if let Ok(mut slot) = write_error.lock() {
                *slot = Some(format!("write: {error}"));
            }
            broken.store(true, Ordering::Relaxed);
            return;
        }
        seq += 1;
        thread::sleep(interval);
    }
}

fn read_echoes(
    mut stream: TcpStream,
    config: WatchConfig,
    clock: Clock,
    deadline: Instant,
    broken: &AtomicBool,
    report: &mut TcpReport,
) -> Option<String> {
    let mut buffer = [0u8; 4096];
    let mut last_echo = Instant::now();
    let mut stalled = false;
    while Instant::now() < deadline && !broken.load(Ordering::Relaxed) {
        match stream.read(&mut buffer) {
            Ok(0) => return Some("closed by the other end".to_owned()),
            Ok(_) => {
                let quiet = last_echo.elapsed();
                if stalled {
                    report.longest_stall = report.longest_stall.max(quiet);
                    println!(
                        "{} tcp stall {}ms from {} (same session)",
                        clock.now(),
                        quiet.as_millis(),
                        clock.at(last_echo)
                    );
                    stalled = false;
                }
                last_echo = Instant::now();
            }
            Err(error) if is_timeout(&error) => {
                if !stalled && last_echo.elapsed() >= config.stall_after() {
                    stalled = true;
                }
            }
            Err(error) => return Some(format!("read: {error}")),
        }
    }
    if stalled {
        println!(
            "{} tcp stalled since {} at the end",
            clock.now(),
            clock.at(last_echo)
        );
    }
    None
}

fn is_timeout(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_utc_known_instant_matches() {
        let instant = Duration::from_millis(1_796_817_600_123);
        assert_eq!(format_utc(instant), "2026-12-09T12:00:00.123Z");
    }

    #[test]
    fn test_civil_from_days_leap_day_matches() {
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }
}

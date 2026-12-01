//! A one-stream throughput test in the spirit of iperf3, which ESnet does not build for
//! Windows. The receiving side times from its first byte to the sender's FIN, so data still
//! buffered when the sender stops is counted at the rate it actually arrived.

use std::{
    fmt,
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

/// iperf3's default TCP write size.
pub const CHUNK: usize = 128 * 1024;

const UPLOAD: u8 = b'u';
const DOWNLOAD: u8 = b'd';
const HEADER_LEN: usize = 5;
const SUMMARY_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Client to server.
    Up,
    /// Server to client.
    Down,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Up => "up",
            Self::Down => "down",
        })
    }
}

/// What the receiving side measured.
#[derive(Debug, Clone, Copy)]
pub struct Report {
    pub direction: Direction,
    pub bytes: u64,
    pub elapsed: Duration,
}

impl Report {
    pub fn mbps(&self) -> f64 {
        let secs = self.elapsed.as_secs_f64();
        if secs == 0.0 {
            return 0.0;
        }
        self.bytes as f64 * 8.0 / secs / 1e6
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "blast {} mbps={:.1} bytes={} secs={:.3}",
            self.direction,
            self.mbps(),
            self.bytes,
            self.elapsed.as_secs_f64()
        )
    }
}

/// Serves tests on `listener`, one thread per connection, until accepting fails.
///
/// # Errors
///
/// Returns the error that stopped accepting.
pub fn serve(listener: &TcpListener) -> io::Result<()> {
    loop {
        let (stream, peer) = listener.accept()?;
        thread::spawn(move || {
            if let Err(error) = answer(stream) {
                eprintln!("blast from {peer}: {error}");
            }
        });
    }
}

fn answer(mut stream: TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut header = [0; HEADER_LEN];
    stream.read_exact(&mut header)?;
    let secs = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    match header[0] {
        UPLOAD => {
            let (bytes, elapsed) = receive(&mut stream)?;
            // Printed before the summary goes back, so the result survives a path that drops it
            // after the client's half-close (sing-box's TUN, M0.10).
            let report = Report {
                direction: Direction::Up,
                bytes,
                elapsed,
            };
            println!("server {report}");
            let micros = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
            let mut summary = [0; SUMMARY_LEN];
            summary[..8].copy_from_slice(&bytes.to_be_bytes());
            summary[8..].copy_from_slice(&micros.to_be_bytes());
            stream.write_all(&summary)
        }
        DOWNLOAD => {
            send_for(&mut stream, Duration::from_secs(u64::from(secs)))?;
            stream.shutdown(Shutdown::Write)
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown direction byte {other:#04x}"),
        )),
    }
}

/// Runs one test of `secs` seconds against the server at `addr`.
///
/// # Errors
///
/// Returns connection and transfer errors.
pub fn run(addr: SocketAddr, direction: Direction, secs: u32) -> io::Result<Report> {
    let mut stream = TcpStream::connect(addr)?;
    stream.set_nodelay(true)?;
    let mut header = [0; HEADER_LEN];
    header[0] = match direction {
        Direction::Up => UPLOAD,
        Direction::Down => DOWNLOAD,
    };
    header[1..].copy_from_slice(&secs.to_be_bytes());
    stream.write_all(&header)?;
    let (bytes, elapsed) = match direction {
        Direction::Up => {
            send_for(&mut stream, Duration::from_secs(u64::from(secs)))?;
            stream.shutdown(Shutdown::Write)?;
            let mut summary = [0; SUMMARY_LEN];
            stream.read_exact(&mut summary)?;
            let mut bytes = [0; 8];
            let mut micros = [0; 8];
            bytes.copy_from_slice(&summary[..8]);
            micros.copy_from_slice(&summary[8..]);
            (
                u64::from_be_bytes(bytes),
                Duration::from_micros(u64::from_be_bytes(micros)),
            )
        }
        Direction::Down => receive(&mut stream)?,
    };
    Ok(Report {
        direction,
        bytes,
        elapsed,
    })
}

fn send_for(stream: &mut TcpStream, duration: Duration) -> io::Result<()> {
    let chunk = vec![0x5a; CHUNK];
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        stream.write_all(&chunk)?;
    }
    Ok(())
}

/// Reads to EOF; the clock starts at the first byte.
fn receive(stream: &mut TcpStream) -> io::Result<(u64, Duration)> {
    let mut buf = vec![0; CHUNK];
    let mut bytes = 0;
    let mut started = None;
    loop {
        let len = stream.read(&mut buf)?;
        if len == 0 {
            break;
        }
        started.get_or_insert_with(Instant::now);
        bytes += len as u64;
    }
    Ok((bytes, started.map_or(Duration::ZERO, |at| at.elapsed())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || serve(&listener));
        addr
    }

    #[test]
    fn test_run_up_server_reports_bytes_received() {
        let report = run(server(), Direction::Up, 1).unwrap();

        assert_eq!(report.direction, Direction::Up);
        assert!(report.bytes > 0);
        assert!(report.mbps() > 0.0);
    }

    #[test]
    fn test_run_down_client_counts_bytes_received() {
        let report = run(server(), Direction::Down, 1).unwrap();

        assert_eq!(report.direction, Direction::Down);
        assert!(report.bytes > 0);
        assert!(report.elapsed >= Duration::from_millis(500));
    }

    #[test]
    fn test_report_display_is_one_parseable_line() {
        let report = Report {
            direction: Direction::Down,
            bytes: 125_000_000,
            elapsed: Duration::from_secs(1),
        };

        assert_eq!(
            report.to_string(),
            "blast down mbps=1000.0 bytes=125000000 secs=1.000"
        );
    }
}

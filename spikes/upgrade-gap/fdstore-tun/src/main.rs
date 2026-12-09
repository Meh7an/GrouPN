//! A systemd service that opens a TUN once, keeps its fd in the service's fdstore, and takes it
//! back after a restart. It answers ICMP echo requests sent into the TUN, so a `ping -D` from
//! the host shows which requests a restart lost and which waited in the queue.

#[cfg(target_os = "linux")]
mod tun;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    match tun::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fdstore-tun: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Linux only");
}

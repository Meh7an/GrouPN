//! `groupn-keeper`: run by the service manager as `GrouPNKeeper`, never by hand.

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    keeper::service::dispatch()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("groupn-keeper runs only on Windows");
    ExitCode::FAILURE
}

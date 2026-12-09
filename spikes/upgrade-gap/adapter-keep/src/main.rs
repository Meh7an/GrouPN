//! Whether a Wintun or WireGuardNT adapter outlives the process that created it, and what an
//! open costs against a create. Both DLLs export the same five-call shape under their prefix.

#[cfg(windows)]
mod adapter;

const USAGE: &str = "usage: adapter-keep <wintun|wireguard> <dll> <create|open> <name> \
                     [--hold-secs N] [--close]";

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match adapter::run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows only\n{USAGE}");
}

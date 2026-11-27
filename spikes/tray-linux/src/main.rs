//! M0.5 spike, throwaway: a ksni tray icon plus a GTK 4 / libadwaita window, to learn how a tray
//! app behaves on GNOME with the AppIndicator extension, on GNOME without it, and on KDE.

#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod status;
#[cfg(target_os = "linux")]
mod tray;

#[cfg(target_os = "linux")]
fn main() -> gtk::glib::ExitCode {
    app::run()
}

/// The spike only means something on Linux; elsewhere the crate builds to this stub so the
/// workspace stays green on every CI runner.
#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("tray-spike runs on Linux only");
    std::process::ExitCode::FAILURE
}

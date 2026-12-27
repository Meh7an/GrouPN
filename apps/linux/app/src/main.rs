//! GrouPN for Linux: a GTK 4 and libadwaita window, and a StatusNotifierItem tray where the
//! desktop has one (KDE, GNOME with the AppIndicator extension). Its state layer is
//! `groupn-linux-core`.
//!
//! `--agent-socket PATH|fake`, then `GROUPN_AGENT_SOCKET`, name the agent's socket; the default
//! is the agent service's, `/run/groupn/agent.sock`. Admin signs through the SSH agent at
//! `--ssh-agent-socket PATH`, else at `SSH_AUTH_SOCK`. `--tray`, as the login start passes it,
//! starts in the tray without the window.

#[cfg(target_os = "linux")]
mod adapters_view;
#[cfg(target_os = "linux")]
mod admin_dialogs;
#[cfg(target_os = "linux")]
mod admin_services_view;
#[cfg(target_os = "linux")]
mod admin_settings_view;
#[cfg(target_os = "linux")]
mod admin_view;
#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod app_adapters_view;
#[cfg(target_os = "linux")]
mod app_picker;
#[cfg(target_os = "linux")]
mod diagnostics_view;
#[cfg(target_os = "linux")]
mod dialogs;
#[cfg(target_os = "linux")]
mod first_run_view;
#[cfg(target_os = "linux")]
mod hubs_view;
#[cfg(target_os = "linux")]
mod intent;
#[cfg(target_os = "linux")]
mod lan_view;
#[cfg(target_os = "linux")]
mod names_dialog;
#[cfg(target_os = "linux")]
mod network_names;
#[cfg(target_os = "linux")]
mod peers_view;
#[cfg(target_os = "linux")]
mod preferences_view;
#[cfg(target_os = "linux")]
mod rules_view;
#[cfg(target_os = "linux")]
mod services_view;
#[cfg(target_os = "linux")]
mod status_view;
#[cfg(target_os = "linux")]
mod style;
#[cfg(target_os = "linux")]
mod time;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod window;

#[cfg(target_os = "linux")]
fn main() -> gtk::glib::ExitCode {
    app::run()
}

/// The app only runs on Linux; elsewhere the crate builds to this stub, so the workspace stays
/// green on every CI runner.
#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("{} for Linux runs on Linux only", shared::PRODUCT_NAME);
    std::process::ExitCode::FAILURE
}

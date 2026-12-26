//! The Linux app's state layer: everything the GTK app shows, decided without GTK, so it is unit
//! tested on every OS.
//!
//! - [`status::StatusModel`]: the Status view, the tray and its menu, read from one agent status,
//!   with the profile and exit route pickers.
//! - [`shell::Shell`]: which page and view the window shows, holding every page's model.
//! - [`first_run::FirstRun`]: the single first-run page, also used to add or replace a hub.
//! - [`hubs::HubsModel`]: the Hubs page, its dialogs, and the hubs the other views name.
//! - [`lan::LanModel`]: the Peers and Services views and a peer's page.
//! - [`local::LocalServices`]: this device's services and the service dialog.
//! - [`address::AddressChange`]: the Change My Address dialog.
//! - [`rules::RulesModel`]: the Rules view, its rule dialog, the app picker and the rules-file
//!   import preview.
//! - [`apps`]: the menu's apps, the wrapper entries that make them follow their rules, and the
//!   running programs.
//! - [`admin::AdminModel`]: the Admin page, its dialogs and the SSH agent that signs.
//! - [`diagnostics::DiagnosticsModel`]: the Diagnostics page and its export.
//! - [`network::AdaptersModel`]: the Network Adapters page; [`network::summarize`], Status's
//!   Network row.
//! - [`app_adapters::AppAdaptersModel`]: the page's second part, the apps that prefer adapters of
//!   their own, and its dialog.
//! - [`local_network::LocalNetwork`]: the Preferences dialog's local network switch.
//! - [`updates::UpdatesModel`]: the Preferences dialog's automatic updates and versions.
//! - [`agent`]: the agent's Unix socket, the calls the app makes, and the status stream with
//!   its retry loop (Linux and macOS only, like `ipc::uds`).
//! - [`tokens`]: the design tokens as colors and as a GTK CSS block.
//!
//! The models never call the agent themselves. The app asks a model what to send (`begin_*`),
//! makes the call, and hands the answer back (`finish_*`), so every rule here is a plain function
//! of the agent's answers. The English text lives in [`strings`], following the GNOME HIG's
//! capitalization (header capitalization for headings, buttons and menu items, sentence
//! capitalization for body text and field labels).

pub mod address;
pub mod admin;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod agent;
pub mod app_adapters;
pub mod apps;
pub mod call;
pub mod diagnostics;
pub mod first_run;
pub mod hubs;
pub mod lan;
pub mod local;
pub mod local_network;
pub mod names;
pub mod network;
pub mod rules;
pub mod shell;
pub mod status;
pub mod strings;
pub mod tokens;
pub mod updates;

pub use call::CallFailure;

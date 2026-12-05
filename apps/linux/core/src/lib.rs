//! The Linux app's state layer: everything the GTK app shows, decided without GTK, so it is unit
//! tested on every OS.
//!
//! - [`status::StatusModel`]: the Status view, the tray and its menu, read from one agent status.
//! - [`shell::Shell`]: which page the window shows, holding the status and first-run models.
//! - [`first_run::FirstRun`]: the single first-run page, also used by More, Import Bundle.
//! - [`agent`]: the agent's Unix socket, the calls the app makes, and the status stream with
//!   its retry loop (Linux and macOS only, like `ipc::uds`).
//! - [`tokens`]: the design tokens as colors and as a GTK CSS block.
//!
//! The models never call the agent themselves. The app asks a model what to send (`begin_*`),
//! makes the call, and hands the answer back (`finish_*`), so every rule here is a plain function
//! of the agent's answers. The English text lives in [`strings`], following the GNOME HIG's
//! capitalization (header capitalization for headings, buttons and menu items, sentence
//! capitalization for body text and field labels).

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod agent;
pub mod call;
pub mod first_run;
pub mod names;
pub mod shell;
pub mod status;
pub mod strings;
pub mod tokens;

pub use call::CallFailure;

//! What the user asks for in the views and dialogs. Widgets send an [`Intent`] to the main loop
//! through the app's event channel, so no view holds the app; the app handles each one with
//! the shell's models.

use groupn_linux_core::{lan::ServiceRow, shell::Read, status::Switch};
use shared::{Exit, Protocol};
use tokio::sync::mpsc::UnboundedSender;

use crate::app::Event;

/// Where widgets send what the user asks for.
pub type Sink = UnboundedSender<Event>;

/// Which dialog closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    Exit,
    Address,
    Service,
}

#[derive(Debug, Clone)]
pub enum Intent {
    /// The hero's action, from a LAN page's Connect.
    Connect,
    /// A profile or exit route picked in the window or the tray.
    Switch(Switch),
    ShowExitDialog,
    ChooseExit(Exit),
    UseExit,
    ShowAddressDialog,
    AddressInput(String),
    ChangeAddress,
    /// Reads a list again: Refresh, Try Again, Check Again.
    Read(Read),
    PeerQuery(String),
    ShowAllServices(bool),
    OpenPeer(String),
    /// Copies a peer's address.
    CopyAddress(String),
    ServiceAction(ServiceRow),
    CopyService(ServiceRow),
    OpenService(ServiceRow),
    ShowLocalServices,
    SetAnnounced(usize, bool),
    RemoveService(usize),
    /// Opens the add dialog (`None`) or the edit dialog for a row.
    EditService(Option<usize>),
    ServiceName(String),
    ServiceProtocol(Protocol),
    ServicePort(String),
    SaveService,
    DialogClosed(DialogKind),
}

/// Sends `intent` to the main loop. The receiver lives as long as the app; once it is gone
/// nothing is left to tell.
pub fn send(sink: &Sink, intent: Intent) {
    let _ = sink.send(Event::Ui(Box::new(intent)));
}

/// A signal handler that sends `intent` each time.
pub fn on<W>(sink: &Sink, intent: Intent) -> impl Fn(&W) + 'static {
    let sink = sink.clone();
    move |_| send(&sink, intent.clone())
}

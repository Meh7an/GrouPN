//! What the user asks for in the views and dialogs. Widgets send an [`Intent`] to the main loop
//! through the app's event channel, so no view holds the app; the app handles each one with
//! the shell's models.

use groupn_linux_core::{
    admin::Section,
    lan::{LevelChoice, ServiceRow},
    network::AdapterChoice,
    rules::RuleFilter,
    shell::Read,
    status::Switch,
};
use shared::{
    AccessLevel, AdapterId, AppId, DeviceKind, DomainMatch, Exit, Protocol, RoutingRule,
    RuleListKind,
};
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
    Rule,
    RuleImport,
    AddPeer,
    MovePeer,
    Revoke,
    AdminService,
    Sni,
    Cdn,
    TurnOffCdn,
    Preferences,
    AppPicker,
    BundleCode,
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
    /// This device's service dialog's "Access for Peers".
    ServiceLevel(AccessLevel),
    SaveService,
    /// A peer service row's access level menu.
    SetServiceLevel(Box<ServiceRow>, LevelChoice),
    /// Status's kept services row: shows the Services view.
    ShowServicesView,
    /// Status's Network row and the primary menu: the Network Adapters page.
    ShowAdapters,
    SetAdapterRule(AdapterId, AdapterChoice),
    /// Moves a preferred adapter up (true) or down.
    MoveAdapter(AdapterId, bool),
    /// Add Rule's App…: the app picker.
    ShowAppPicker,
    AppQuery(String),
    ChooseApp(AppId),
    BrowseApp,
    AppList(RuleListKind),
    AddApp,
    /// Copies the command that starts a program in its rule's group.
    CopyCommand(String),
    /// Status's Edit Rules: shows the Rules view.
    EditRules,
    RuleFilter(RuleFilter),
    /// Opens the Add Rule dialog (`None`) or the Edit dialog for a rule.
    EditRule(Option<RoutingRule>),
    RuleValue(String),
    RuleMatch(DomainMatch),
    RuleList(RuleListKind),
    SaveRule,
    MoveRule(RoutingRule),
    RemoveRule(RoutingRule),
    /// The import preview's Import N Rules.
    ConfirmImport,
    /// A hub row opens an admin area.
    AdminSection(Section),
    AdminSelectKey(usize),
    AdminUnlock,
    AdminLock,
    /// Opens the Add a Peer dialog.
    AdminAddPeer,
    AdminPeerName(String),
    AdminPeerKind(DeviceKind),
    AdminPeerHost(String),
    AdminPeerSubnets(String),
    AdminAdd,
    /// Opens the Move dialog for a peer.
    AdminMovePeer(String),
    AdminMoveHost(String),
    AdminMove,
    /// Asks to confirm revoking a peer.
    AdminAskRevoke(String),
    /// The confirmation's Revoke, for this peer.
    AdminRevoke(String),
    AdminSaveBundle(String),
    /// Shows a GrouPN phone's bundle as a code to scan.
    AdminShowCode(String),
    /// Saves the bundle of the peer just added.
    AdminSaveAdded,
    AdminDismissAdded,
    /// Opens a peer's services from admin's Services area.
    AdminOpenPeerServices(String),
    /// Opens admin's add dialog (`None`) or the edit dialog for a service of the open peer;
    /// the dialog's fields send the same intents as This Device's.
    AdminEditService(Option<usize>),
    AdminRemoveService(usize),
    AdminShowSni,
    AdminSniInput(String),
    AdminChangeSni,
    AdminShowCdn,
    AdminCdnDomain(String),
    AdminCdnPort(u16),
    AdminCdnEdge(String),
    AdminSetCdn,
    /// Asks to confirm turning the CDN fallback off.
    AdminAskTurnOffCdn,
    /// The confirmation's Turn Off CDN Fallback.
    AdminTurnOffCdn,
    AdminCopyRootStep,
    AdminDismissRootStep,
    /// The crash-loop banner's Open Diagnostics.
    ShowDiagnostics,
    ExportDiagnostics,
    /// Preferences' automatic updates switch.
    SetAutoUpdate(bool),
    /// Preferences' Check Now.
    CheckForUpdates,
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

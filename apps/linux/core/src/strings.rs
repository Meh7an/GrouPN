//! Every string the Linux app shows, in English (design: English only, strings externalized).
//!
//! The wording is the Windows app's (`apps/windows/ViewModels/Strings.resx`). Capitalization
//! follows the GNOME HIG's writing style: header capitalization for headings, view and page
//! titles, buttons, menu items and row titles; sentence capitalization for text that forms a
//! sentence, field labels and body text. The product name comes from `shared::PRODUCT_NAME`.

use shared::PRODUCT_NAME;

// Views and the primary menu
pub const VIEW_STATUS: &str = "Status";
pub const VIEW_PEERS: &str = "Peers";
pub const VIEW_SERVICES: &str = "Services";
pub const VIEW_RULES: &str = "Rules";
pub const MAIN_MENU: &str = "Main Menu";
pub const MENU_IMPORT_BUNDLE: &str = "Import Bundle…";
pub const MENU_DIAGNOSTICS: &str = "Diagnostics";
pub const MENU_ADMIN: &str = "Admin";
pub const MENU_PREFERENCES: &str = "Preferences";
pub const MENU_SHORTCUTS: &str = "Keyboard Shortcuts";

/// "About GrouPN".
pub fn menu_about() -> String {
    format!("About {PRODUCT_NAME}")
}

/// "Quit GrouPN".
pub fn quit() -> String {
    format!("Quit {PRODUCT_NAME}")
}

/// Quit while the VPN is on: the agent keeps it on.
pub fn quit_vpn_stays_on() -> String {
    format!("Quit {PRODUCT_NAME} (VPN Stays On)")
}

/// "Open GrouPN".
pub fn open() -> String {
    format!("Open {PRODUCT_NAME}")
}

/// Shown before the agent's first answer.
pub fn starting() -> String {
    format!("Looking for the {PRODUCT_NAME} service…")
}

// The hero
pub const ACTION_CONNECT: &str = "Connect";
pub const ACTION_DISCONNECT: &str = "Disconnect";
pub const ACTION_CANCEL: &str = "Cancel";
pub const TITLE_OFF: &str = "Off";
pub const TITLE_OFF_RULES_ONE: &str = "Off · 1 rule active";
pub const TITLE_CONNECTING: &str = "Connecting…";
pub const TITLE_CONNECTED: &str = "Connected";
pub const TITLE_RECONNECTING: &str = "Reconnecting…";
pub const TITLE_DOWN: &str = "VPN down";
pub const TITLE_DOWN_BYPASSED: &str = "VPN down, rules bypassed";
pub const SUBTITLE_OFF: &str = "Nothing goes through the VPN";
pub const SUBTITLE_OFF_RULES: &str = "Always rules still use the VPN";

pub fn title_off_rules_many(count: u32) -> String {
    format!("Off · {count} rules active")
}

pub fn subtitle_profile(profile: &str) -> String {
    format!("{profile} profile")
}

pub fn subtitle_connected(profile: &str, since: &str) -> String {
    format!("{profile} profile · since {since}")
}

pub fn subtitle_reconnecting(profile: &str, at: &str) -> String {
    format!("{profile} profile · dropped at {at}")
}

pub fn subtitle_down(profile: &str, since: &str) -> String {
    format!("{profile} profile · down since {since}")
}

// Profiles and exit routes
pub const PROFILE_LAN: &str = "LAN";
pub const PROFILE_INTERNET: &str = "Internet";
pub const PROFILE_FULL: &str = "Full";
pub const EXIT_REALITY: &str = "REALITY";
pub const EXIT_CDN: &str = "CDN fallback";

// The route figure
pub const SUBJECT_LAN: &str = "LAN";
pub const SUBJECT_INTERNET: &str = "Internet";
pub const SUBJECT_EVERYTHING: &str = "Everything";
pub const SUBJECT_EVERYTHING_ELSE: &str = "Everything else";
pub const ALWAYS_RULES_ONE: &str = "1 always rule";
pub const NEVER_RULES_ONE: &str = "1 never rule";
pub const ROUTE_THROUGH_VPN: &str = "through the VPN";
pub const ROUTE_THROUGH_CDN: &str = "the CDN fallback";
pub const ROUTE_DIRECT: &str = "direct";
pub const ROUTE_WAITING: &str = "waiting for the tunnel";
pub const ROUTE_UNREACHABLE: &str = "unreachable until the tunnel returns";
pub const ROUTE_BYPASSED: &str = "direct for now";
pub const ROUTE_STARTING: &str = "Starting the tunnel to the server";

pub fn route_line(subject: &str, phrase: &str) -> String {
    format!("{subject} · {phrase}")
}

pub fn routes_name(lines: &[String]) -> String {
    format!("Routes now: {}", lines.join("; "))
}

pub fn always_rules_many(count: u32) -> String {
    format!("{count} always rules")
}

pub fn never_rules_many(count: u32) -> String {
    format!("{count} never rules")
}

pub fn route_through_exit(exit: &str) -> String {
    format!("through {exit}")
}

// The Status view
pub const PROFILE_PICKER: &str = "Profile";
pub const PROFILE_PICKER_OFF: &str = "Profile to connect with";
pub const CONNECT_WITH: &str = "Connect With";
pub const PROFILE_HINT: &str = "You can change the profile once the tunnel is up.";
pub const MY_ADDRESS: &str = "My Address";
pub const ADDRESS_NOTE_OFF: &str = "Reachable by peers once you connect";
pub const COPY_ADDRESS: &str = "Copy Address";
pub const ADDRESS_COPIED: &str = "Address copied";
pub const EXIT_ROUTE: &str = "Exit Route";
pub const CHANGE_EXIT_ROUTE: &str = "Change Exit Route…";
pub const RULES_TITLE: &str = "Rules";
pub const NO_RULES: &str = "No rules";
pub const EDIT_RULES: &str = "Edit Rules…";
pub const OPEN_DIAGNOSTICS: &str = "Open Diagnostics";

pub fn always_via_vpn(count: u32) -> String {
    format!("{count} always via VPN")
}

pub fn never_via_vpn(count: u32) -> String {
    format!("{count} never via VPN")
}

pub fn rules_summary(always: &str, never: &str) -> String {
    format!("{always}, {never}")
}

/// The down banner.
pub fn keeps_trying() -> String {
    format!("{PRODUCT_NAME} keeps trying.")
}

/// The crash-loop banner on Status, also the tray tooltip's last sentence.
pub fn crash_loop() -> String {
    format!("Part of {PRODUCT_NAME} keeps stopping. It tries again every minute.")
}

/// The note over every page while the status stream comes back.
pub fn reconnecting_to_service() -> String {
    format!("Reconnecting to the {PRODUCT_NAME} service…")
}

/// The hero's subtitle while the stream sends and gets nothing back.
pub fn no_reply_since(at: &str) -> String {
    format!("No reply from the server since {at}")
}

// The tray: its menu's state line, menu items and tooltip
pub const MENU_PROFILE: &str = "Profile";
pub const MENU_EXIT_ROUTE: &str = "Exit Route";
pub const MENU_COPY_ADDRESS_NONE: &str = "Copy My Address";
pub const TRAY_OFF: &str = "Off";
pub const TRAY_DOWN: &str = "VPN down, reconnecting";
pub const TRAY_NOT_SET_UP: &str = "Not set up yet";
pub const TRAY_UNREACHABLE: &str = "Can't reach the service";

pub fn menu_copy_address(address: &str) -> String {
    format!("Copy My Address ({address})")
}

pub const MENU_COPY_PEER_ADDRESS: &str = "Copy Peer Address";

/// The tray's last peers item, `count` always more than the menu lists.
pub fn menu_all_peers(count: usize) -> String {
    format!("All {count} Peers…")
}

pub fn tray_line(state: &str) -> String {
    format!("{PRODUCT_NAME} · {state}")
}

pub fn tray_connected(profile: &str) -> String {
    format!("Connected in {profile}")
}

pub fn tray_connecting(profile: &str) -> String {
    format!("Connecting in {profile}")
}

pub fn tray_reconnecting(profile: &str) -> String {
    format!("Reconnecting in {profile}")
}

pub fn summary_connected(profile: &str, since: &str) -> String {
    format!("{PRODUCT_NAME}: connected in {profile} since {since}.")
}

pub fn summary_connecting(profile: &str) -> String {
    format!("{PRODUCT_NAME}: connecting in {profile}.")
}

pub fn summary_reconnecting(profile: &str) -> String {
    format!("{PRODUCT_NAME}: reconnecting in {profile}.")
}

pub fn summary_off() -> String {
    format!("{PRODUCT_NAME}: off.")
}

pub fn summary_down() -> String {
    format!("{PRODUCT_NAME}: VPN down, reconnecting.")
}

pub fn summary_not_set_up() -> String {
    format!("{PRODUCT_NAME}: not set up yet.")
}

pub fn summary_unreachable() -> String {
    format!("{PRODUCT_NAME}: can't reach the {PRODUCT_NAME} service.")
}

pub fn summary_rules(lists: &str) -> String {
    format!("{lists}.")
}

pub const SUMMARY_OFF_RULES_ONE: &str = "1 always rule still uses the VPN.";
pub const SUMMARY_DOWN_RULES_ONE: &str = "1 always rule goes direct until it is back.";

pub fn summary_off_rules_many(count: u32) -> String {
    format!("{count} always rules still use the VPN.")
}

pub fn summary_down_rules_many(count: u32) -> String {
    format!("{count} always rules go direct until it is back.")
}

// Errors
pub const ERROR_NO_PROFILE: &str = "Import a bundle first.";
pub const ERROR_NOT_CONNECTED: &str = "Connect first.";
pub const ERROR_SERVER_UNREACHABLE: &str =
    "The server didn't answer. Check this device's internet connection.";
pub const ERROR_FILE_UNREADABLE: &str =
    "This file can't be read. Choose another copy of the bundle.";

pub fn error_unavailable() -> String {
    format!("Can't reach the {PRODUCT_NAME} service.")
}

pub fn error_busy() -> String {
    format!("{PRODUCT_NAME} is busy with another change. Try again in a moment.")
}

pub fn error_agent_failure() -> String {
    format!("The {PRODUCT_NAME} service ran into a problem. Try again.")
}

pub fn error_refused() -> String {
    format!("The {PRODUCT_NAME} service refused this.")
}

pub fn error_lan_unavailable(profile: &str) -> String {
    format!("LAN features are off in the {profile} profile.")
}

pub fn error_exit_unavailable(exit: &str) -> String {
    format!("This device can't use the {exit} exit route.")
}

pub fn error_port_in_use(port: u16, by: &str) -> String {
    format!("{by} is using UDP port {port}, which the tunnel needs. Stop it, then connect again.")
}

pub fn error_port_in_use_unknown(port: u16) -> String {
    format!(
        "Another program is using UDP port {port}, which the tunnel needs. Stop it, then connect \
         again."
    )
}

pub fn error_bundle_for_phone(name: &str) -> String {
    format!(
        "This bundle is for a phone. Import it on {name}, and choose the bundle made for this \
         computer here."
    )
}

pub fn error_not_a_bundle() -> String {
    format!("This file isn't a {PRODUCT_NAME} bundle. Choose the .groupn file your admin sent.")
}

pub fn error_service_not_running() -> String {
    format!(
        "The {PRODUCT_NAME} service isn't running on this device, so the bundle can't be \
         imported. Start the service, then try again."
    )
}

pub const ERROR_POOL_FULL: &str = "No free address is left. Ask an admin to free one.";
pub const ERROR_ADMIN_ONLY: &str = "Only an admin can make this change.";
pub const ERROR_NOT_A_PEER: &str =
    "The server doesn't know this device at its address. Import a new bundle.";

pub fn error_address_taken(address: &str, peer: &str) -> String {
    format!("{address} is used by {peer}. Pick a free address.")
}

pub fn error_server_invalid(message: &str) -> String {
    format!("The server refused this: {message}")
}

// The exit route dialog
pub const EXIT_PICKER_TITLE: &str = "Choose Exit Route";
pub const EXIT_PICKER_INTRO: &str = "How this device reaches the server";
pub const EXIT_REALITY_DESCRIPTION: &str = "Straight to the server over port 443. Fastest.";
pub const EXIT_CDN_DESCRIPTION: &str = "Through Cloudflare when the server is blocked. Slower.";
pub const EXIT_NOT_SET_UP: &str = "Not set up on the server yet.";
pub const EXIT_PICKER_NOTE: &str = "Changing the exit reconnects the tunnel for a few seconds.";
pub const CANCEL: &str = "Cancel";

pub fn use_exit(exit: &str) -> String {
    format!("Use {exit}")
}

// Change my address
pub const ADDRESS_OPTIONS: &str = "More Options for My Address";
pub const CHANGE_MY_ADDRESS: &str = "Change My Address…";
pub const CHANGE_MY_ADDRESS_NOT_UP: &str = "Change My Address (Once the Tunnel Is Up)";
pub const CHANGE_MY_ADDRESS_INTERNET: &str = "Change My Address (Not in the Internet Profile)";
pub const ADDRESS_CHANGE_TITLE: &str = "Change My Address";
pub const NEW_ADDRESS: &str = "New address";
pub const NEW_ADDRESS_HINT: &str = "Free addresses come from the server's pool.";
pub const FREE_ADDRESSES: &str = "Free";
pub const ADDRESS_CHANGE_RESTARTS: &str = "The tunnel restarts with the new address.";
pub const CHANGE_ADDRESS: &str = "Change Address";
pub const ADDRESS_CHANGING: &str = "Changing the address…";
pub const ADDRESS_NOT_A_NUMBER: &str = "Enter a number from 2 to 254.";

pub fn address_change_now(address: &str) -> String {
    format!("Now {address}. Peers reach this device at the new address within a minute.")
}

pub fn address_is_current(address: &str) -> String {
    format!("This device has {address} now. Pick another address.")
}

pub fn address_change_unknown() -> String {
    format!("{PRODUCT_NAME} can't tell whether the address changed. Check My Address on Status.")
}

pub fn use_free_address(address: &str) -> String {
    format!("Use {address}")
}

// Peers and services
pub const LINE_SEPARATOR: &str = " · ";
pub const NAME_SEPARATOR: &str = ", ";
pub const KIND_NODE: &str = "Node";
pub const KIND_PHONE: &str = "Phone";
pub const KIND_ANDROID_PHONE: &str = "Android phone";
pub const PRESENCE_ONLINE: &str = "Online";
pub const PRESENCE_NEVER_SEEN: &str = "Never seen";
/// A device whose hub does not answer, and that no other hub has online.
pub const PRESENCE_UNKNOWN: &str = "Unknown";
/// A peer whose traffic goes over the LAN now, and not through the hub.
pub const PEER_LOCAL: &str = "Local network";
pub const SUBNETS_ONE: &str = "1 subnet";
pub const SERVICES_ONE: &str = "1 service";
pub const TRANSPORT_TCP: &str = "TCP";
pub const TRANSPORT_UDP: &str = "UDP";
pub const REACH_REACHABLE: &str = "Reachable";
pub const REACH_UNREACHABLE: &str = "Not reachable";
pub const REACH_CHECKING: &str = "Checking…";
pub const REACH_NOT_CHECKED: &str = "Not checked";
pub const ACTION_COPY: &str = "Copy";
pub const ACTION_OPEN: &str = "Open in Browser";
pub const ACTION_CHECK_AGAIN: &str = "Check Again";
pub const REFRESH: &str = "Refresh";
pub const LAN_OFF_TITLE: &str = "Not Connected";
pub const LAN_WAITING_BODY: &str = "Peers and their services show once the tunnel is up.";
pub const LAN_DOWN_BODY: &str = "The VPN is down. Peers and their services show once it is back.";
pub const LAN_INTERNET_TITLE: &str = "LAN Features Are Off in the Internet Profile";
pub const SWITCH_TO_LAN: &str = "Switch to LAN";
pub const LAN_FAILED_TITLE: &str = "Couldn't Load Peers";
pub const LAN_LOADING: &str = "Loading peers…";
pub const SEARCH_PEERS: &str = "Search peers";
pub const PEERS_LIST_NAME: &str = "Peers list";
pub const PEERS_ONE: &str = "1 peer";
pub const PEERS_EMPTY_TITLE: &str = "No Other Peers Yet";
pub const PEERS_EMPTY_BODY: &str = "When your admin adds a device, it shows up here.";
pub const PEER_ADDRESS: &str = "Address";
pub const PEER_PATH: &str = "Path";
pub const PEER_PATH_LOCAL: &str = "Local network, encrypted";
pub const PUBLISHED_SUBNET_ONE: &str = "Published Subnet";
pub const PUBLISHED_SUBNET_MANY: &str = "Published Subnets";
pub const PEER_SERVICES: &str = "Services";
pub const PHONE_NOTE: &str = "This phone runs the sing-box app. It reaches every device, and \
    peers reach it while it is online. It doesn't announce services.";
pub const SERVICES_LIST_NAME: &str = "Services list";
pub const SERVICES_FILTER_NAME: &str = "Show";
pub const SERVICES_EMPTY_TITLE: &str = "No Services Yet";
pub const SERVICES_EMPTY_BODY: &str = "When a peer announces a service, like a file share or \
    remote desktop, it shows up here with its port.";
pub const NONE_REACHABLE: &str = "No service answered the last check.";
pub const SERVICE_OPTIONS_NAME: &str = "More Options";

pub fn lan_off_body() -> String {
    format!("Peers and their services show while {PRODUCT_NAME} is connected.")
}

pub fn lan_internet_body() -> String {
    format!(
        "This profile sends only internet traffic through {PRODUCT_NAME}, so peers and their \
         services can't be reached. Full gives you both; LAN gives you peers only."
    )
}

/// "Through home": the path of a peer that the hub carries.
pub fn peer_path_hub(hub: &str) -> String {
    format!("Through {hub}")
}

pub fn presence_online_seen(ago: &str) -> String {
    format!("Online · seen {ago}")
}

pub fn presence_last_seen(ago: &str) -> String {
    format!("Last seen {ago}")
}

pub fn ago_seconds(count: i64) -> String {
    format!("{count} s ago")
}

pub fn ago_minutes(count: i64) -> String {
    format!("{count} min ago")
}

pub fn ago_hours(count: i64) -> String {
    format!("{count} h ago")
}

pub fn subnets_many(count: usize) -> String {
    format!("{count} subnets")
}

pub fn services_many(count: usize) -> String {
    format!("{count} services")
}

pub fn service_port(transport: &str, port: u16) -> String {
    format!("{transport} {port}")
}

pub fn no_answer_at(time: &str) -> String {
    format!("No answer at {time}")
}

pub fn copy_endpoint(endpoint: &str) -> String {
    format!("Copy {endpoint}")
}

pub fn open_service_name(name: &str) -> String {
    format!("Open {name} in browser")
}

pub fn check_again_name(name: &str) -> String {
    format!("Check {name} again")
}

pub fn copied_endpoint(endpoint: &str) -> String {
    format!("Copied {endpoint}")
}

pub fn open_failed(link: &str) -> String {
    format!("Couldn't open {link}.")
}

pub fn peers_count(peers: &str, online: &str) -> String {
    format!("{peers} · {online}")
}

pub fn peers_many(count: usize) -> String {
    format!("{count} peers")
}

pub fn online_count(count: usize) -> String {
    format!("{count} online")
}

pub fn peers_no_match(query: &str) -> String {
    format!("No peers match {query}.")
}

pub fn subnet_hint(peer: &str) -> String {
    format!("Devices on {peer}'s network, reached through {peer}")
}

pub fn no_services_announced(peer: &str) -> String {
    format!("{peer} announces no services.")
}

pub fn peer_gone(peer: &str) -> String {
    format!(
        "{peer} is no longer on the peers list. An admin may have changed its address or removed \
         it."
    )
}

/// [`peer_gone`] on a device with several hubs.
pub fn peer_gone_or_hub(peer: &str) -> String {
    format!(
        "{peer} is no longer on the peers list. Its hub may be disconnected, or an admin may have \
         changed its address or removed it."
    )
}

pub fn filter_all(count: usize) -> String {
    format!("All · {count}")
}

pub fn filter_reachable(count: usize) -> String {
    format!("Reachable · {count}")
}

pub fn service_group_heading(peer: &str, address: &str) -> String {
    format!("{peer} · {address}")
}

// This device's services
pub const LOCAL_SERVICES_TITLE: &str = "This Device's Services";
pub const LOCAL_SERVICES_LOADING: &str = "Loading…";
pub const LOCAL_SERVICES_HINT: &str = "Switch on: peers can see and use the service. Switch off: \
    it stays on this device but is hidden from peers.";
pub const LOCAL_SERVICES_EMPTY: &str = "No services on this device yet. Add one, like a file \
    share or a game server, so peers can find it.";
pub const LOCAL_SERVICES_FAILED_TITLE: &str = "Couldn't Load This Device's Services";
pub const ANNOUNCE_FROM_DEVICE: &str = "Announce a Service from This Device";
pub const ANNOUNCED_TO_PEERS: &str = "Announced to peers";
pub const NOT_ANNOUNCED: &str = "Not announced";
pub const ADD_SERVICE: &str = "Add Service…";
pub const EDIT_SERVICE: &str = "Edit…";
pub const REMOVE_SERVICE: &str = "Remove";
pub const ADD_SERVICE_TITLE: &str = "Add a Service";
pub const SERVICE_NAME_LABEL: &str = "Name";
pub const SERVICE_PROTOCOL_LABEL: &str = "Protocol";
pub const SERVICE_PORT_LABEL: &str = "Port";
pub const ADD: &str = "Add";
pub const SAVE: &str = "Save";
pub const SERVICE_NAME_EMPTY: &str = "Enter a name.";
pub const SERVICE_NAME_CONTROL: &str = "The name can't hold tabs or line breaks.";
pub const SERVICE_PORT_INVALID: &str = "Enter a port from 1 to 65535.";

pub fn local_services_intro() -> String {
    format!(
        "Peers see the services you announce, with their ports. {PRODUCT_NAME} checks that each \
         one answers."
    )
}

pub fn local_services_announced(count: usize) -> String {
    format!("{count} announced")
}

pub fn announce_switch_name(name: &str) -> String {
    format!("Announce {name} to peers")
}

pub fn service_options(name: &str) -> String {
    format!("More options for {name}")
}

pub fn edit_service_title(name: &str) -> String {
    format!("Edit {name}")
}

pub fn service_name_too_long(count: usize) -> String {
    format!("Use at most {count} characters.")
}

pub fn service_duplicate(endpoint: &str) -> String {
    format!("{endpoint} is already on this list.")
}

pub fn services_full(count: usize) -> String {
    format!("A device can announce at most {count} services.")
}

// Several hubs. Hub names are written as typed, without quotes.
pub const HUBS_TITLE: &str = "Hubs";
pub const HUBS_LIST_NAME: &str = "Hubs, one selected";
pub const HUBS_INTRO: &str = "The selected hub sets your profile, exit route and services. Other connected hubs carry their own LAN and the rules that use them.";
pub const MANAGE_HUBS: &str = "Manage Hubs";
pub const CHANGE_HUB: &str = "Change Hub";
pub const ADD_HUB: &str = "Add Hub…";
pub const ADD_HUB_TITLE: &str = "Add Hub";
pub const HUB_OFF: &str = "Off";
pub const HUB_CONNECTING: &str = "Connecting…";
pub const HUB_CONNECTED: &str = "Connected";
pub const HUB_RECONNECTING: &str = "Reconnecting…";
pub const HUB_UNREACHABLE: &str = "Can't be reached";
pub const HUB_SELECTED: &str = "selected";
pub const HUB_LAN_ONLY: &str = "LAN only";
pub const HUB_USED_BY_ONE: &str = "1 rule still uses it";
pub const RENAME_HUB: &str = "Rename Hub";
pub const HUB_NAME_LABEL: &str = "Name";
pub const HUB_NAME_HINT: &str = "Use letters, digits and hyphens. If another hub has the name, \
    GrouPN adds a number.";
pub const HUB_NAME_EMPTY: &str = "Enter a name.";
pub const HUB_NAME_SPACES: &str = "A name can't contain spaces.";
pub const HUB_NAME_LETTERS: &str = "Use only letters, digits and hyphens.";
pub const HUB_NAME_HYPHEN: &str = "A name can't start or end with a hyphen.";
pub const NAME_ON_DEVICE: &str = "Name on this device";
pub const NAME_ON_DEVICE_HINT: &str = "Use letters, digits and hyphens. You can rename it later.";
pub const ADD_AND_CONNECT: &str = "Add and Connect";
pub const ADD_ONLY: &str = "Add Only";
pub const ADDRESS_NOW: &str = "Address now";
pub const REVIEW_NEW_ADDRESS: &str = "New address";
pub const MENU_SELECTED_HUB: &str = "Selected Hub";
pub const MENU_CONNECTED_HUBS: &str = "Connected";
pub const MENU_MANAGE_HUBS: &str = "Manage Hubs…";
pub const RULE_THROUGH: &str = "Through";
pub const RULE_SELECTED_HUB: &str = "selected hub";
pub const RULE_HUB_REMOVED: &str = "Inactive: its hub was removed";
pub const RULE_REMOVED_HUB: &str = "A removed hub";
pub const RULE_REMOVED_HUB_NOTE: &str = "This rule does nothing until you add its hub again or \
    pick another one here.";
pub const ADMIN_OTHER_HUB_NOTE: &str = "To manage another hub, select it first. That moves your \
    profile and services to it too.";
pub const ADMIN_LOCKED_HUB: &str = "Admin locked when you selected another hub. Unlock it again \
    to go on.";

/// "2 of 3 connected", the Hubs row and the Hubs page's summary.
pub fn hubs_connected(connected: usize, count: usize) -> String {
    format!("{connected} of {count} connected")
}

/// "1 can't be reached", after the summary's count.
pub fn hubs_unreachable(count: usize) -> String {
    format!("{count} can't be reached")
}

/// "office can't be reached"; `names` may join several.
pub fn hub_unreachable(names: &str) -> String {
    format!("{names} can't be reached")
}

/// "home and office", "home, office and lab".
pub fn join_names(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

pub fn hub_limit(count: u32) -> String {
    format!("This device holds {count} hubs at most. Remove one to add another.")
}

pub fn hub_used_by_many(count: usize) -> String {
    format!("{count} rules still use it")
}

/// Under a hub that can't be reached and that no rule uses.
pub fn hub_keeps_trying() -> String {
    format!("{PRODUCT_NAME} keeps trying.")
}

/// Under a hub that can't be reached and that rules use.
pub fn hub_keeps_trying_rules(hub: &str, rules: usize) -> String {
    if rules == 1 {
        format!("{PRODUCT_NAME} keeps trying. 1 rule that uses {hub} is skipped until it answers.")
    } else {
        format!(
            "{PRODUCT_NAME} keeps trying. {rules} rules that use {hub} are skipped until it \
             answers."
        )
    }
}

pub fn hub_overlap(hub: &str, other: &str, overlay: &str) -> String {
    format!("{hub} and {other} both use {overlay}. Disconnect {other} first, then connect {hub}.")
}

pub const ERROR_HUB_GONE: &str = "That hub is no longer on this device.";

pub fn connect_hub(hub: &str) -> String {
    format!("Connect {hub}")
}

pub fn disconnect_hub(hub: &str) -> String {
    format!("Disconnect {hub}")
}

pub fn cancel_hub(hub: &str) -> String {
    format!("Cancel {hub}")
}

pub fn hub_options(hub: &str) -> String {
    format!("More for {hub}")
}

pub fn select_hub(hub: &str) -> String {
    format!("Select {hub}")
}

pub fn copy_address_on(hub: &str) -> String {
    format!("Copy My Address on {hub}")
}

pub fn rename_hub_item(hub: &str) -> String {
    format!("Rename {hub}…")
}

pub fn remove_hub_item(hub: &str) -> String {
    format!("Remove {hub}…")
}

/// The Remove item of the selected hub, off with the reason.
pub fn remove_hub_selected(hub: &str) -> String {
    format!("Remove {hub} (Select Another Hub First)")
}

pub fn rename_hub_title(hub: &str) -> String {
    format!("Rename {hub}")
}

pub fn rename_hub_note(hub: &str) -> String {
    format!("Only this device uses the name. Rules that use {hub} keep working.")
}

pub fn hub_name_try(problem: &str, suggestion: &str) -> String {
    format!("{problem} Try {suggestion}.")
}

pub fn hub_name_too_long(count: usize) -> String {
    format!("Use at most {count} characters.")
}

pub fn remove_hub_title(hub: &str) -> String {
    format!("Remove {hub} from this device?")
}

pub fn remove_hub_body(hub: &str) -> String {
    format!(
        "This device disconnects from {hub} and deletes its keys. To come back, you need a \
         bundle for {hub}."
    )
}

pub fn remove_hub_rules(hub: &str, rules: usize) -> String {
    if rules == 1 {
        format!(
            "1 rule uses {hub}. It stays in the list but does nothing until you add {hub} again."
        )
    } else {
        format!(
            "{rules} rules use {hub}. They stay in the list but do nothing until you add {hub} \
             again."
        )
    }
}

pub fn remove_hub(hub: &str) -> String {
    format!("Remove {hub}")
}

// What a screen reader hears as a hub's state changes
pub fn hub_now_off(hub: &str) -> String {
    format!("{hub} is off")
}

pub fn hub_now_connecting(hub: &str) -> String {
    format!("{hub} is connecting")
}

pub fn hub_now_connected(hub: &str) -> String {
    format!("{hub} is connected")
}

pub fn hub_now_reconnecting(hub: &str) -> String {
    format!("{hub} is reconnecting")
}

// Status with several hubs
pub fn title_connected_to(hub: &str) -> String {
    format!("Connected to {hub}")
}

/// "office stays connected", "office and lab stay connected".
pub fn hubs_stay_connected(names: &[&str]) -> String {
    let verb = if names.len() == 1 { "stays" } else { "stay" };
    format!("{} {verb} connected", join_names(names))
}

pub fn connect_hub_with(hub: &str) -> String {
    format!("Connect {hub} With")
}

pub fn my_address_on(hub: &str) -> String {
    format!("My Address on {hub}")
}

/// A route line's phrase that names the hub first: "home, through REALITY".
pub fn route_on_hub(hub: &str, phrase: &str) -> String {
    format!("{hub}, {phrase}")
}

pub fn tray_hub_connected(hub: &str, profile: &str) -> String {
    format!("{hub} connected in {profile}")
}

pub fn tray_hub_connecting(hub: &str, profile: &str) -> String {
    format!("{hub} connecting in {profile}")
}

pub fn tray_hub_reconnecting(hub: &str, profile: &str) -> String {
    format!("{hub} reconnecting in {profile}")
}

/// The tooltip's sentence on the selected hub: "GrouPN: home connected in Full."
pub fn summary_hub(state: &str) -> String {
    format!("{PRODUCT_NAME}: {state}.")
}

pub fn summary_hub_since(state: &str, since: &str) -> String {
    format!("{PRODUCT_NAME}: {state} since {since}.")
}

pub fn summary_hubs_connected(connected: usize, count: usize) -> String {
    format!("{connected} of {count} hubs connected.")
}

/// A sentence that ends the tooltip.
pub fn sentence(text: &str) -> String {
    format!("{text}.")
}

// Rules with several hubs
pub fn rules_line_connected_to(hub: &str, profile: &str) -> String {
    format!("Connected to {hub} in {profile}. Always rules use {hub} unless they name another hub.")
}

pub fn rule_through(hub: &str) -> String {
    format!("through {hub}")
}

pub fn rule_hub_off(hub: &str) -> String {
    format!("{hub} is off, still used for this rule")
}

pub fn rule_hub_skipped(hub: &str) -> String {
    format!("Skipped: {hub} can't be reached")
}

pub fn through_selected(hub: &str) -> String {
    format!("Selected hub ({hub} now)")
}

pub fn through_off(hub: &str) -> String {
    format!("{hub} (off)")
}

pub fn through_note(hub: &str) -> String {
    format!("If {hub} can't be reached, {PRODUCT_NAME} skips this rule.")
}

pub fn through_note_off(hub: &str) -> String {
    format!("{hub} is off. {PRODUCT_NAME} still uses it for this rule, without joining its LAN.")
}

// Peers, services and admin with several hubs
pub const HUB_PEERS_UNKNOWN: &str = "Its peers show as Unknown until it answers.";
pub const HUB_PEERS_LATER: &str = "Its peers show once it answers.";

/// "3 services on home", "10.66.0.24 on home".
pub fn on_hub(what: &str, hub: &str) -> String {
    format!("{what} on {hub}")
}

/// "7 peers on 2 hubs".
pub fn on_hubs(what: &str, hubs: usize) -> String {
    format!("{what} on {hubs} hubs")
}

pub fn hub_peers_unused_title(hub: &str) -> String {
    format!("{hub}'s peers aren't listed")
}

pub fn hub_peers_unused_body(hub: &str) -> String {
    format!("Your Internet profile doesn't use {hub}'s LAN.")
}

/// A row's last line, for the addresses it leaves out.
pub fn more_addresses(count: usize) -> String {
    format!("{count} more")
}

pub fn more_addresses_spoken(count: usize) -> String {
    if count == 1 {
        "1 more address".to_owned()
    } else {
        format!("{count} more addresses")
    }
}

/// The label of a device's address on one hub.
pub fn address_on(hub: &str) -> String {
    format!("On {hub}")
}

/// [`address_on`] for a hub that calls the device something else.
pub fn address_on_as(hub: &str, name: &str) -> String {
    format!("On {hub}, as {name}")
}

pub fn copy_address_named(address: &str, label: &str) -> String {
    format!("Copy {address}, {label}")
}

// The names of a peer
pub const PEER_NAMES: &str = "Names";
pub const PEER_NAMES_USE: &str = "Use them wherever you would type the address.";
pub const PEER_NAME_OWN: &str = "Its own name";
pub const PEER_NAME_BY_HAND: &str = "Set by hand";
pub const PEER_NAMES_OFF_TITLE: &str = "Names don't work on this device yet";
pub const PEER_NAMES_OFF_BODY: &str =
    "They need the systemd-resolved package. Until it is installed, use the address.";
pub const NAME_COPIED: &str = "Name copied";
pub const MENU_COPY_PEER_NAME: &str = "Copy Peer Name";

/// The line of a device with names set by hand: "Also cache, docs, 6 more".
pub fn peer_also(names: &[&str], more: usize) -> String {
    let names = names.join(NAME_SEPARATOR);
    if more == 0 {
        format!("Also {names}")
    } else {
        format!("Also {names}, {more} more")
    }
}

/// [`PEER_NAMES_USE`] on the page of a device with several addresses.
pub fn peer_names_lead_to(address: &str) -> String {
    format!("{PEER_NAMES_USE} They lead to {address}.")
}

pub fn peer_name_on(hub: &str) -> String {
    format!("Its name on {hub}")
}

/// Under a name whose short form leads to a peer of that name on another hub.
pub fn peer_name_short_elsewhere(peer: &str, hub: &str) -> String {
    format!("Its full name. The short one leads to {peer} on {hub}")
}

/// [`peer_name_short_elsewhere`] where that peer has another name of its own.
pub fn peer_name_short_another(hub: &str) -> String {
    format!("Its full name. The short one leads to another device on {hub}")
}

pub fn copy_peer_name(name: &str) -> String {
    format!("Copy {name}")
}

pub fn copy_my_name(name: &str) -> String {
    format!("Copy My Name ({name})")
}

/// On the page of a device that is not on the selected hub.
pub fn services_of_selected(hub: &str) -> String {
    format!("Services show for the selected hub, {hub}.")
}

pub fn no_services_announced_on(peer: &str, hub: &str) -> String {
    format!("{peer} announces no services on {hub}.")
}

pub fn level_only_while_selected(hub: &str) -> String {
    format!("Only While {hub} Is Selected")
}

pub fn access_only_while_selected(line: &str, hub: &str) -> String {
    format!("{line} · only while {hub} is selected")
}

pub fn admin_title_for(hub: &str) -> String {
    format!("Admin for {hub}")
}

// Add and replace a hub
pub fn add_hub_note(selected: &str, hub: &str) -> String {
    format!(
        "{selected} stays your selected hub. {hub} carries only its own LAN until you select it \
         or a rule uses it."
    )
}

/// Stands for the added hub while its name is not valid.
pub const ADD_HUB_THIS: &str = "The new hub";

pub const ADD_HUB_KEYS: &str = "The bundle holds this device's private keys. Delete the file \
    after you add the hub.";

pub fn replace_hub(hub: &str) -> String {
    format!("Replace {hub}")
}

pub fn replace_hub_note(hub: &str) -> String {
    format!(
        "This device already has {hub}. The new bundle replaces its keys and address. The name \
         {hub} and the rules that use it stay."
    )
}

// The unreachable page
pub const TRY_AGAIN: &str = "Try Again";
pub const RETRY_NOTE: &str = "Trying again on its own every 5 seconds.";

pub fn unreachable_title() -> String {
    format!("Can't reach the {PRODUCT_NAME} service")
}

pub fn unreachable_body() -> String {
    format!(
        "This app talks to the {PRODUCT_NAME} service on this device, and the service isn't \
         answering. It may be stopped or still starting. Your VPN and rules keep their last \
         state."
    )
}

/// Where the service lives on Linux (M3.1: unit `groupn-agent.service`, group `groupn`).
pub const UNREACHABLE_HINT: &str = "The service is the groupn-agent system service. Start it, or \
    restart this computer. Your account must be in the groupn group; sign in again after joining \
    it.";

// First run and Import Bundle
pub const IMPORT_BUNDLE_TITLE: &str = "Import Bundle";
pub const DROP_HERE: &str = "Drop the bundle file here";
pub const CHOOSE_BUNDLE: &str = "Choose Bundle File…";
pub const NO_BUNDLE_HINT: &str = "No bundle yet? Ask your admin to create one for this device.";
pub const CHOOSE_ANOTHER_FILE: &str = "Choose Another File…";
pub const REVIEW_DEVICE: &str = "Device";
pub const REVIEW_KIND: &str = "Kind";
pub const REVIEW_ADDRESS: &str = "Address";
pub const REVIEW_PROFILES: &str = "Profiles";
pub const KIND_NODE_THIS_COMPUTER: &str = "Node, this computer";
pub const PROFILES_ALL: &str = "LAN, Internet, Full";
pub const START_WITH: &str = "Start with";
pub const IMPORT_AND_CONNECT: &str = "Import and Connect";
pub const IMPORT_ONLY: &str = "Import Only";
pub const FIRST_RUN_INTRO: &str = "Import the bundle file your admin made for this device. It \
    holds this device's keys and settings.";

pub fn first_run_title() -> String {
    format!("Set Up {PRODUCT_NAME}")
}

pub fn keys_notice() -> String {
    format!(
        "The bundle holds this device's private keys. {PRODUCT_NAME} keeps them in its service; \
         delete the file after import."
    )
}

/// The file dialog's filter name.
pub fn bundle_file_type() -> String {
    format!("{PRODUCT_NAME} bundle")
}

// Routing rules
pub const LIST_ALWAYS: &str = "Always via VPN";
pub const LIST_NEVER: &str = "Never via VPN";
pub const RULES_LINE_CONNECTING: &str =
    "Connecting. Always rules keep using the VPN; never rules take effect once connected.";
pub const RULES_LINE_OFF: &str =
    "Off. Always rules still use the VPN. Never rules take effect when you connect.";
pub const RULES_LINE_DOWN: &str = "VPN down. Always rules go direct until the tunnel is back.";
pub const RULES_FILTER_NAME: &str = "Show rules";
pub const RULES_LIST_NAME: &str = "Rules, most specific first";
pub const RULES_MORE: &str = "More rule options";
pub const IMPORT_RULES_MENU: &str = "Import Rules…";
pub const EXPORT_RULES_MENU: &str = "Export Rules…";
pub const ADD_RULE: &str = "Add Rule";
pub const RULES_EMPTY_TITLE: &str = "No Rules Yet";
pub const RULES_FILTERED_EMPTY: &str = "No rules in this list.";
pub const RULES_APPS_EMPTY: &str = "No app rules yet.";
pub const RULES_FAILED_TITLE: &str = "Rules Can't Be Read";
pub const RULE_TAG_ALWAYS: &str = "Always";
pub const RULE_TAG_NEVER: &str = "Never";
pub const RULE_KIND_SUFFIX: &str = "And subdomains";
pub const RULE_KIND_DOMAIN: &str = "This domain only";
pub const RULE_KIND_ADDRESS: &str = "One address";
pub const RULE_KIND_RANGE: &str = "Address range";
pub const RULE_KIND_APP: &str = "Application";
pub const RULE_KIND_PORTS: &str = "Ports";
pub const RULE_EDIT: &str = "Edit…";
pub const RULE_VALUE_LABEL: &str = "Domain, address, range or ports";
pub const RULE_MATCH_LABEL: &str = "Match";
pub const RULE_MATCH_SUBDOMAINS_SHORT: &str = "And Subdomains";
pub const RULE_MATCH_EXACT_SHORT: &str = "This Domain Only";
pub const RULE_MATCH_SUBDOMAINS: &str = "This domain and its subdomains";
pub const RULE_MATCH_EXACT: &str = "This domain only";
pub const RULE_LIST_LABEL: &str = "Add to";
pub const RULE_ADD_TO_NEVER: &str = "Never via VPN, even while connected";
pub const RULES_HINT: &str = "Such as example.com, 203.0.113.0/24, tcp/443 or udp/50000-65535. \
    Domains match their subdomains unless you pick this domain only.";
pub const RULE_PORTS_NOTE: &str = "Port rules cover public addresses only. Your LANs are not \
    affected.";
pub const RULE_VALUE_EMPTY: &str = "Enter a domain, an address, a range or ports.";
pub const RULE_ZERO_PREFIX: &str = "A range of every address (/0) can't be a rule.";
pub const ERROR_RULE_NOT_FOUND: &str = "That rule is no longer in either list.";
pub const ERROR_SERVICE_NOT_FOUND: &str = "That service is no longer announced.";
pub const IMPORT_NOTHING_NEW: &str = "There are no new rules in this file.";
pub const IMPORT_NEW_ONE: &str = "1 new rule";
pub const IMPORT_SKIPPED_ONE: &str = "1 line is skipped.";
pub const IMPORT_SHOW_SKIPPED: &str = "Show Skipped Lines";
pub const IMPORT_RULES_ONE: &str = "Import 1 Rule";
pub const SKIP_ADDRESS: &str = "not a valid address";
pub const SKIP_ZERO_PREFIX: &str = "a range of every address";
pub const SKIP_DOMAIN: &str = "not a valid domain";
pub const SKIP_HEADER: &str = "not [always] or [never]";
pub const SKIP_OUTSIDE_LIST: &str = "not under [always] or [never]";
pub const SKIP_PORTS: &str = "not valid ports";
pub const SKIP_INVALID: &str = "not a valid rule";
pub const ERROR_RULES_FILE_UNREADABLE: &str =
    "This file can't be read. Choose another copy of the rules file.";
pub const ERROR_RULES_FILE_EMPTY: &str = "This file is empty.";
pub const ERROR_RULES_FILE_TOO_LARGE: &str = "This file is too large to be a rules file.";
pub const ERROR_RULES_NOT_SAVED: &str = "The rules file couldn't be saved. Pick another place.";
pub const RULES_IMPORTED_ONE: &str = "Added 1 rule.";
pub const RULES_EXPORTED: &str = "Rules exported.";

pub fn rules_line_connected(profile: &str) -> String {
    format!("Connected in {profile}. Always rules use the VPN; never rules go direct.")
}

pub fn rules_empty_body() -> String {
    format!(
        "Add a domain or address that should always use the VPN, even while {PRODUCT_NAME} is \
         off. Or add one that should never use it."
    )
}

pub fn rules_filter_all(count: usize) -> String {
    format!("All · {count}")
}

pub fn rules_filter_always(count: usize) -> String {
    format!("Always · {count}")
}

pub fn rules_filter_never(count: usize) -> String {
    format!("Never · {count}")
}

pub fn rule_overrides(value: &str) -> String {
    format!("overrides {value}")
}

pub fn rule_options(value: &str) -> String {
    format!("More options for {value}")
}

pub fn rule_move_to(list: &str) -> String {
    format!("Move to {list}")
}

pub fn rule_remove(value: &str) -> String {
    format!("Remove {value}")
}

pub fn edit_rule_title(value: &str) -> String {
    format!("Edit {value}")
}

pub fn rule_add_to_always() -> String {
    format!("Always via VPN, even while {PRODUCT_NAME} is off")
}

pub fn rule_address_invalid(input: &str) -> String {
    format!("{input} isn't a valid address. Use four numbers from 0 to 255, such as 203.0.113.7.")
}

pub fn rule_range_invalid(input: &str) -> String {
    format!(
        "{input} isn't a valid range. Use an address and a prefix length, such as \
         203.0.113.0/24."
    )
}

pub fn rule_host_bits(input: &str, range: &str) -> String {
    format!("{input} doesn't start its range. Use {range}.")
}

pub fn rule_ports_invalid(input: &str) -> String {
    format!(
        "{input} isn't valid. Use tcp or udp and a port or a range of ports, such as tcp/443 or \
         udp/50000-65535."
    )
}

pub fn rule_domain_not_ascii(input: &str) -> String {
    format!("{input} has letters outside ASCII. Use the name's xn-- form.")
}

pub fn rule_domain_too_long(input: &str, count: usize) -> String {
    format!("{input} is longer than {count} characters.")
}

pub fn rule_domain_invalid(input: &str) -> String {
    format!(
        "{input} isn't a valid domain. Each part between dots needs 1 to 63 letters, digits or \
         hyphens, with no hyphen at either end."
    )
}

pub fn rule_domain_numeric(input: &str) -> String {
    format!("{input} isn't a valid domain: its last part is all digits.")
}

pub fn rule_already_in_other(value: &str, list: &str) -> String {
    format!(
        "{value} is already in {list}. A rule can be in one list only: edit it there, or remove \
         it first."
    )
}

pub fn rule_already_in_same(value: &str, list: &str) -> String {
    format!("{value} is already in {list}.")
}

pub fn error_rule_invalid(reason: &str) -> String {
    format!("This rule isn't valid: {reason}.")
}

pub fn import_rules_title(file: &str) -> String {
    format!("Import rules from {file}?")
}

pub fn import_new_many(count: u32) -> String {
    format!("{count} new rules")
}

pub fn import_added_both(subject: &str, always: u32, never: u32) -> String {
    format!("{subject} will be added: {always} to Always via VPN, {never} to Never via VPN.")
}

pub fn import_added_one(subject: &str, list: &str) -> String {
    format!("{subject} will be added to {list}.")
}

pub fn import_skipped_many(count: usize) -> String {
    format!("{count} lines are skipped.")
}

pub fn import_skipped_line(line: u32, text: &str, reason: &str) -> String {
    format!("Line {line}: {text}, {reason}")
}

pub fn import_rules_many(count: u32) -> String {
    format!("Import {count} Rules")
}

pub fn skip_already_in(list: &str) -> String {
    format!("already in {list}")
}

pub fn skip_host_bits(network: &str) -> String {
    format!("doesn't start its range ({network})")
}

pub fn rules_imported_many(count: u32) -> String {
    format!("Added {count} rules.")
}

pub const ALL_FILES: &str = "All Files";

/// The file dialogs' filter name.
pub fn rules_file_type() -> String {
    format!("{PRODUCT_NAME} rules")
}

// Admin refusals
pub const ERROR_KEY_NOT_ADMIN: &str = "The server didn't accept this key. Choose a key on the \
                                       admin list, or ask an admin to add yours.";
pub const ERROR_SIGNATURE_INVALID: &str =
    "The server couldn't verify the signature. Try again, or choose another key.";
pub const ERROR_CHALLENGE_SPENT: &str =
    "The signing request ran out before the server got the signature. Try again.";

pub fn error_name_taken(name: &str) -> String {
    format!("{name} is taken. Pick another name.")
}

/// [`error_name_taken`] where the app knows which peer has the name, as its own or by hand.
pub fn error_name_used(name: &str, peer: &str) -> String {
    if name == peer {
        format!("{name} is already a peer. Pick another name.")
    } else {
        format!("{name} is used by {peer}. Pick another name.")
    }
}

pub fn error_peer_not_found(name: &str) -> String {
    format!("{name} is no longer on the server's peers list.")
}

// Admin: unlock and hub
pub const ADMIN_TITLE: &str = "Admin";
pub const ADMIN_UNLOCK_TITLE: &str = "Unlock Admin";
pub const ADMIN_PEERS_TITLE: &str = "Admin · Peers";
pub const ADMIN_BUNDLES_TITLE: &str = "Admin · Bundles";
pub const ADMIN_AUDIT_TITLE: &str = "Admin · Audit Log";
pub const ADMIN_KEY_LABEL: &str = "Key";
pub const ADMIN_SECURITY_KEY: &str = "Security key";
pub const ADMIN_SSH_KEY: &str = "SSH key";
pub const ADMIN_KIND_ED25519: &str = "ed25519";
pub const ADMIN_KIND_SK: &str = "sk-ed25519";
pub const ADMIN_TOUCH_KEY: &str = "Touch the key when it blinks.";
pub const ADMIN_UNLOCK_BUTTON: &str = "Unlock With This Key";
pub const ADMIN_NO_KEYS: &str =
    "No keys found? Start your SSH agent, or add a key to it, then come back.";
pub const ADMIN_NO_AGENT: &str = "No SSH agent answered. Check that SSH_AUTH_SOCK names a running \
                                  agent, add your key with ssh-add, then come back.";
pub const ADMIN_LOOK_AGAIN: &str = "Look Again";
pub const ADMIN_NEEDS_CONNECTION: &str = "Admin needs the VPN connected in LAN or Full, since the \
                                          server answers only through the VPN.";
pub const ADMIN_NEEDS_LAN: &str =
    "Admin needs the LAN, which the Internet profile turns off. Switch to LAN or Full.";
pub const ADMIN_UNAVAILABLE_TITLE: &str = "Admin Isn't Available Now";
pub const ADMIN_LOCK: &str = "Lock";
pub const ADMIN_LOCKED: &str = "Admin is locked. Unlock it again to make changes.";
pub const ADMIN_LOCKED_EXPIRED: &str = "Admin locked after 15 minutes. Unlock it again to go on.";
pub const ADMIN_LOCKED_DISCONNECTED: &str =
    "Admin locked when the VPN left LAN or Full. Unlock it again to go on.";
pub const ADMIN_NOT_SIGNED: &str = "Your SSH agent didn't sign the change, so nothing changed. \
                                    Check that the key is still in the agent, then try again.";
pub const ADMIN_HUB_PEERS: &str = "Peers";
pub const ADMIN_HUB_BUNDLES: &str = "Bundles";
pub const ADMIN_HUB_BUNDLES_DETAIL: &str = "Download a node bundle or a phone profile";
pub const ADMIN_HUB_AUDIT: &str = "Audit Log";
pub const ADMIN_HUB_AUDIT_DETAIL: &str = "Every admin change, who signed it, and the result";

pub fn admin_unlock_intro() -> String {
    format!(
        "Admin changes need a signature from an SSH key on the server's admin list. \
         {PRODUCT_NAME} asks your SSH agent to sign; the key never leaves this device."
    )
}

/// "you@laptop-07 · ed25519".
pub fn admin_key_title(name: &str, kind: &str) -> String {
    format!("{name} · {kind}")
}

pub fn admin_key_touch(fingerprint: &str) -> String {
    format!("{fingerprint} · Touch the key when it blinks")
}

pub fn admin_no_usable_keys(count: usize) -> String {
    if count == 1 {
        format!(
            "Your SSH agent has 1 key, but {PRODUCT_NAME} needs an ed25519 key or a security key."
        )
    } else {
        format!(
            "Your SSH agent has {count} keys, but {PRODUCT_NAME} needs an ed25519 key or a \
             security key."
        )
    }
}

pub fn admin_unlocked_as(name: &str) -> String {
    format!("Unlocked as {name}. Each change asks your key to sign.")
}

pub fn admin_hub_peers_detail(count: usize) -> String {
    if count == 1 {
        "Add, re-address or revoke · 1 peer".to_owned()
    } else {
        format!("Add, re-address or revoke · {count} peers")
    }
}

// Admin: peers and bundles
pub const ADMIN_ADD_PEER: &str = "Add Peer…";
pub const ADMIN_ADD_PEER_TITLE: &str = "Add a Peer";
pub const ADMIN_PEER_NAME_LABEL: &str = "Name";
pub const ADMIN_PEER_NAME_HINT: &str = "Lowercase letters, digits and hyphens.";
pub const ADMIN_PEER_KIND_LABEL: &str = "Kind";
pub const ADMIN_PEER_KIND_PHONE_HINT: &str = "Phone: the sing-box app";
pub const ADMIN_ADDRESS_LABEL: &str = "Address";
pub const ADMIN_SUBNETS_LABEL: &str = "Subnets it routes (optional)";
pub const ADMIN_SUBNETS_HINT: &str = "Such as 192.168.50.0/24, separated by commas.";
pub const ADMIN_ADD_PEER_NOTE: &str = "Your key signs this change, and it is written to the audit \
                                       log. Save the new peer's bundle next and send it to the \
                                       device.";
pub const ADMIN_ADD_BUTTON: &str = "Add";
pub const ADMIN_NAME_INVALID: &str = "Use lowercase letters, digits and inner hyphens, at most 63.";
pub const ADMIN_SAVE_BUNDLE: &str = "Save Bundle…";
pub const ADMIN_MOVE: &str = "Move to Another Address…";
pub const ADMIN_MOVE_BUTTON: &str = "Move";
pub const ADMIN_MOVE_SAME_ADDRESS: &str = "The peer is at this address already.";
pub const ADMIN_REVOKE: &str = "Revoke…";
pub const ADMIN_SIGNS_NOTE: &str =
    "Your key signs this change when you confirm, and it is written to the audit log.";
pub const ADMIN_BUNDLES_INTRO: &str = "A node or an Android phone with GrouPN gets one .groupn \
                                       bundle, which the phone can also scan as a code; a \
                                       sing-box phone gets a profile for each profile and exit \
                                       route. They hold the device's keys, so send them only to \
                                       that device.";
pub const ADMIN_SHOW_CODE: &str = "Show Code…";
pub const ADMIN_CODE_BODY: &str = "Open GrouPN on the phone and point its camera at the code. \
                                   The code holds the phone's keys, so it closes by itself \
                                   after 2 minutes.";
pub const ADMIN_CODE_DONE: &str = "Done";
pub const ADMIN_BUNDLE_EXISTS: &str =
    "A file with that name is there already. Pick another folder; bundles never replace a file.";
pub const ADMIN_BUNDLE_FAILED: &str = "Couldn't save the bundle. Check the folder, then try again.";
pub const ADMIN_CHOOSE_FOLDER: &str = "Save Here";
pub const ADMIN_PEERS_EMPTY: &str = "No peers yet.";
pub const DISMISS: &str = "Dismiss";

pub fn admin_peer_kind_node_hint() -> String {
    format!("Node: a computer running {PRODUCT_NAME}")
}

pub fn admin_subnet_invalid(subnet: &str) -> String {
    format!("{subnet} isn't a network such as 192.168.50.0/24.")
}

pub fn admin_subnet_in_overlay(subnet: &str) -> String {
    format!("{subnet} overlaps the VPN's own addresses.")
}

pub fn admin_subnet_twice(subnet: &str) -> String {
    format!("{subnet} is listed twice.")
}

pub fn admin_added_save_bundle(name: &str) -> String {
    format!("Added {name}. Save its bundle and send it to the device.")
}

pub fn admin_move_title(name: &str) -> String {
    format!("Move {name}")
}

pub fn admin_move_intro(name: &str, address: &str) -> String {
    format!("{name} is at {address} now. It needs a new bundle after the move.")
}

pub fn admin_moved(name: &str, address: &str) -> String {
    format!("Moved {name} to {address}")
}

pub fn admin_revoke_title(name: &str) -> String {
    format!("Revoke {name}?")
}

pub fn admin_revoke_body(name: &str) -> String {
    format!("{name} loses access now. Its keys can't be restored; it would need a new bundle.")
}

/// The confirmation's last sentence for a peer with names set by hand; all of them up to three,
/// else how many.
pub fn admin_revoke_names(names: &[&str]) -> String {
    match names {
        [one] => format!("Its name {one} becomes free."),
        names if names.len() <= 3 => {
            format!("Its names {} become free.", join_names(names))
        }
        names => format!("Its {} other names become free.", names.len()),
    }
}

// Admin: the names of a peer
pub const ADMIN_NAMES: &str = "Names…";
pub const ADMIN_NAMES_FIELD: &str = "Another name";
pub const ADMIN_NAMES_SAVE: &str = "Save Names";
pub const ADMIN_NAMES_SAVING: &str = "Saving. Your key may ask you to confirm.";

pub fn admin_names_title(peer: &str) -> String {
    format!("Names of {peer}")
}

pub fn admin_names_intro(hub: &str, peer: &str) -> String {
    format!("Peers on {hub} reach {peer} by these names too. Its own name stays.")
}

pub fn admin_names_none(peer: &str) -> String {
    format!("{peer} has only its own name.")
}

pub fn admin_names_count(count: usize, most: usize) -> String {
    format!("{count} of {most}")
}

pub fn admin_names_limit(most: usize) -> String {
    format!("A peer can have {most} more names at most. Remove one to add another.")
}

pub fn admin_name_reserved(name: &str) -> String {
    format!("Programs look up {name} by themselves, so no peer can have this name.")
}

pub fn admin_name_twice(peer: &str, name: &str) -> String {
    format!("{peer} already has the name {name}.")
}

/// Under a name in the list that another peer took since the dialog opened.
pub fn admin_name_lost(name: &str, peer: &str) -> String {
    if name == peer {
        format!("{name} is a peer now. Remove it here to save the others.")
    } else {
        format!("{name} is used by {peer} now. Remove it here to save the others.")
    }
}

/// What a screen reader hears once a name is in the list: "cloud added, 3 of 8".
pub fn admin_name_added(name: &str, count: &str) -> String {
    format!("{name} added, {count}")
}

pub fn admin_name_remove(name: &str) -> String {
    format!("Remove {name}")
}

pub fn admin_names_old_hub(hub: &str) -> String {
    format!("{hub} needs a newer version to give peers more names.")
}

pub fn admin_revoke_button(name: &str) -> String {
    format!("Revoke {name}")
}

pub fn admin_revoked(name: &str) -> String {
    format!("Revoked {name}")
}

pub fn admin_peer_options(name: &str) -> String {
    format!("More Options for {name}")
}

/// "desk-01, Node, 10.66.0.22", what a screen reader reads for a peer's row; with `also` before
/// the kind for a peer with names set by hand.
pub fn admin_peer_row_name(name: &str, also: Option<&str>, kind: &str, detail: &str) -> String {
    let named = [Some(name), also, Some(kind), Some(detail)];
    named
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(NAME_SEPARATOR)
}

pub fn admin_bundle_saved(name: &str) -> String {
    format!("Saved the bundle for {name}")
}

pub fn admin_code_title(name: &str) -> String {
    format!("Scan this code on {name}")
}

pub fn admin_code_image(name: &str) -> String {
    format!("Bundle code for {name}")
}

/// The save dialog's filter name for a node bundle.
pub fn bundle_file_type_for(name: &str) -> String {
    format!("{PRODUCT_NAME} bundle for {name}")
}

// Admin: any peer's services
pub const ADMIN_HUB_SERVICES: &str = "Services";
pub const ADMIN_HUB_SERVICES_DETAIL: &str = "Edit any peer's services";
pub const ADMIN_SERVICES_TITLE: &str = "Admin · Services";
pub const ADMIN_SERVICES_INTRO: &str = "Pick a peer to change the services it announces. Your key \
                                        signs each change, and it is written to the audit log.";

pub fn admin_peer_services_title(name: &str) -> String {
    format!("Admin · Services of {name}")
}

pub fn admin_services_node_note(name: &str) -> String {
    format!(
        "If {name} runs {PRODUCT_NAME}, its app announces its own services again and replaces \
         changes made here within a minute. Change them on {name} instead."
    )
}

// Admin: server settings
pub const ADMIN_HUB_SETTINGS: &str = "Server Settings";
pub const ADMIN_HUB_SETTINGS_DETAIL: &str = "REALITY SNI, CDN fallback";
pub const ADMIN_SETTINGS_TITLE: &str = "Admin · Server Settings";
pub const ADMIN_SETTINGS_INTRO: &str = "These settings change how every device reaches the \
                                        server. Your key signs each change, and it is written to \
                                        the audit log.";
pub const ADMIN_SETTINGS_LOADING: &str = "Reading the server settings…";
pub const ADMIN_SETTINGS_FAILED_TITLE: &str = "Couldn't Read the Server Settings";
pub const ADMIN_SNI_LABEL: &str = "REALITY SNI";
pub const ADMIN_SNI_HINT: &str = "The real website that REALITY connections look like.";
pub const ADMIN_SNI_CHANGE: &str = "Change SNI…";
pub const ADMIN_SNI_TITLE: &str = "Change the REALITY SNI";
pub const ADMIN_SNI_FIELD: &str = "SNI";
pub const ADMIN_SNI_IMPACT_CDN: &str = "Every node and phone gets the new site. Nodes connected \
                                        over REALITY lose the server until they read it over the \
                                        CDN fallback or import a new bundle; phones need new \
                                        profiles.";
pub const ADMIN_SNI_IMPACT_NO_CDN: &str = "Every node and phone gets the new site. The CDN \
                                           fallback is off, so every node connected over REALITY \
                                           loses the server until it imports a new bundle, and \
                                           phones need new profiles.";
pub const ADMIN_SNI_BUTTON: &str = "Change SNI";
pub const ADMIN_SNI_SAME: &str = "The server uses this SNI already.";
pub const ADMIN_DOMAIN_INVALID: &str = "Enter a domain name such as www.example.org.";
pub const ADMIN_CDN_LABEL: &str = "CDN Fallback";
pub const ADMIN_CDN_OFF: &str = "Off";
pub const ADMIN_CDN_TURN_ON: &str = "Turn On…";
pub const ADMIN_CDN_CHANGE: &str = "Change…";
pub const ADMIN_CDN_TURN_OFF: &str = "Turn Off…";
pub const ADMIN_CDN_ON_TITLE: &str = "Turn On the CDN Fallback";
pub const ADMIN_CDN_CHANGE_TITLE: &str = "Change the CDN Fallback";
pub const ADMIN_CDN_ON_BUTTON: &str = "Turn On";
pub const ADMIN_CDN_DOMAIN_LABEL: &str = "Domain";
pub const ADMIN_CDN_DOMAIN_HINT: &str = "The server's name, proxied by Cloudflare.";
pub const ADMIN_CDN_PORT_LABEL: &str = "Origin port";
pub const ADMIN_CDN_PORT_LOCKED: &str = "To move it to another port, turn it off first.";
pub const ADMIN_CDN_EDGE_LABEL: &str = "Edge (optional)";
pub const ADMIN_CDN_EDGE_HINT: &str =
    "A Cloudflare address or name for devices to dial instead of the domain.";
pub const ADMIN_EDGE_INVALID: &str = "Enter an IPv4 address or a domain name.";
pub const ADMIN_CDN_IMPACT: &str = "Devices use the new settings once they read them from the \
                                    server. Turning it on leaves a root step on the server, which \
                                    refuses other changes until it runs.";
pub const ADMIN_CDN_OFF_TITLE: &str = "Turn Off the CDN Fallback?";
pub const ADMIN_CDN_OFF_BODY: &str = "Devices on the CDN fallback move to REALITY. If REALITY is \
                                      blocked where they are, they lose the server.";
pub const ADMIN_CDN_OFF_BUTTON: &str = "Turn Off CDN Fallback";
pub const ADMIN_CDN_TURNED_OFF: &str = "Turned off the CDN fallback";
pub const ADMIN_ROOT_STEP_TITLE: &str = "One Step Left on the Server";
pub const ADMIN_ROOT_STEP_BODY: &str = "Run this on the server as root to finish the change.";
pub const ADMIN_COPY_COMMAND: &str = "Copy Command";
pub const ADMIN_COMMAND_COPIED: &str = "Command copied";

pub fn admin_sni_now(sni: &str) -> String {
    format!("Now {sni}.")
}

pub fn admin_sni_changed(sni: &str) -> String {
    format!("Changed the SNI to {sni}")
}

pub fn admin_cdn_port(port: u16) -> String {
    format!("Port {port}")
}

pub fn admin_cdn_edge(edge: &str) -> String {
    format!("edge {edge}")
}

pub fn admin_cdn_turned_on(domain: &str) -> String {
    format!("Turned on the CDN fallback at {domain}")
}

pub fn admin_cdn_changed(domain: &str) -> String {
    format!("Changed the CDN fallback to {domain}")
}

// Admin: the audit log
pub const AUDIT_EMPTY: &str = "No admin changes yet.";
pub const AUDIT_NOTE: &str = "Times use this device's time zone.";
pub const AUDIT_TIME_UNKNOWN: &str = "Time unknown";
pub const AUDIT_OUTCOME_DONE: &str = "done";
pub const AUDIT_OUTCOME_REFUSED: &str = "refused";
pub const AUDIT_UNLOCKED: &str = "Unlocked admin";
pub const AUDIT_UNLOCK: &str = "Unlock";
pub const AUDIT_CDN_CHANGED: &str = "Set up the CDN fallback";
pub const AUDIT_CDN_REMOVED: &str = "Removed the CDN fallback";
pub const AUDIT_CDN_REMOVE: &str = "Remove the CDN fallback";
pub const AUDIT_REASON_KEY_NOT_ADMIN: &str = "key not on the admin list";
pub const AUDIT_REASON_SIGNATURE: &str = "signature not valid";
pub const AUDIT_REASON_EXPIRED: &str = "signed too late";
pub const AUDIT_REASON_USED: &str = "request already used";
pub const AUDIT_REASON_UNKNOWN_CHALLENGE: &str = "request unknown";
pub const AUDIT_REASON_NAME_TAKEN: &str = "name taken";
pub const AUDIT_REASON_ADDRESS_TAKEN: &str = "address taken";
pub const AUDIT_REASON_PEER_NOT_FOUND: &str = "peer not found";
pub const AUDIT_REASON_POOL_FULL: &str = "no free address";
pub const AUDIT_REASON_INVALID: &str = "not valid";
pub const AUDIT_REASON_SERVER_FAILURE: &str = "server failure";
pub const AUDIT_REASON_OTHER: &str = "refused by the server";

pub fn audit_today(time: &str) -> String {
    format!("Today {time}")
}

pub fn audit_yesterday(time: &str) -> String {
    format!("Yesterday {time}")
}

pub fn audit_signed_by(name: &str) -> String {
    format!("signed by {name}")
}

pub fn audit_refused(action: &str) -> String {
    format!("{action} refused")
}

pub fn audit_added(name: &str, address: &str) -> String {
    format!("Added {name} at {address}")
}

pub fn audit_add(name: &str, address: &str) -> String {
    format!("Add {name} at {address}")
}

pub fn audit_revoked(name: &str) -> String {
    format!("Revoked {name}")
}

pub fn audit_revoke(name: &str) -> String {
    format!("Revoke {name}")
}

pub fn audit_moved(name: &str, address: &str) -> String {
    format!("Moved {name} to {address}")
}

pub fn audit_move(name: &str, address: &str) -> String {
    format!("Move {name} to {address}")
}

pub fn audit_exported(name: &str) -> String {
    format!("Exported the bundle for {name}")
}

pub fn audit_export(name: &str) -> String {
    format!("Export the bundle for {name}")
}

pub fn audit_services_changed(name: &str) -> String {
    format!("Changed the services of {name}")
}

pub fn audit_services_change(name: &str) -> String {
    format!("Change the services of {name}")
}

pub fn audit_names_changed(name: &str) -> String {
    format!("Changed the names of {name}")
}

pub fn audit_names_change(name: &str) -> String {
    format!("Change the names of {name}")
}

pub const AUDIT_UNKNOWN_ACTION: &str = "An admin change this app doesn't know";
pub const AUDIT_APP_GROUPN: &str = "GrouPN";
pub const AUDIT_APP_SING_BOX: &str = "the sing-box app";

pub fn audit_app_switched(name: &str, app: &str) -> String {
    format!("Switched {name} to {app}")
}

pub fn audit_app_switch(name: &str, app: &str) -> String {
    format!("Switch {name} to {app}")
}

pub fn audit_sni_changed(sni: &str) -> String {
    format!("Changed the REALITY SNI to {sni}")
}

pub fn audit_sni_change(sni: &str) -> String {
    format!("Change the REALITY SNI to {sni}")
}

// Diagnostics (technical terms allowed, D018)
pub const DIAGNOSTICS_TITLE: &str = "Diagnostics";
pub const DIAG_CONNECTION: &str = "Connection";
pub const DIAG_SELECTION: &str = "Profile and Exit Route";
pub const DIAG_WIREGUARD: &str = "WireGuard Interface";
pub const DIAG_HANDSHAKE: &str = "Latest Handshake";
pub const DIAG_STREAM: &str = "Stream";
pub const DIAG_FRAME_PORT: &str = "wgframe Port";
pub const DIAG_EXIT: &str = "Exit Route";
pub const DIAG_ROUTER_TUN: &str = "Router TUN";
pub const DIAG_TRANSFER: &str = "Transfer";
pub const DIAG_CHECKED: &str = "Health Checked";
pub const DIAG_OFF: &str = "Off";
pub const DIAG_CONNECTING: &str = "Connecting";
pub const DIAG_UP: &str = "Up";
pub const DIAG_DOWN: &str = "Down";
pub const DIAG_NONE_YET: &str = "None yet";
pub const DIAG_STREAM_FLOWING: &str = "Sending and receiving";
pub const DIAG_STREAM_IDLE: &str = "Idle, no traffic either way";
pub const DIAG_STREAM_CLOSED: &str = "Closed";
pub const DIAG_PART_STOPPED: &str = "Stopped";
pub const DIAG_FAILURE_REFUSED: &str = "refused";
pub const DIAG_FAILURE_TIMEOUT: &str = "timed out";
pub const DIAG_FAILURE_TLS: &str = "TLS handshake failed";
pub const DIAG_FAILURE_AUTH: &str = "server refused this device's user";
pub const DIAG_FAILURE_OTHER: &str = "other error";
pub const DIAG_CAUSE_EXIT: &str = "replacing the exit connection";
pub const DIAG_CAUSE_STREAM: &str = "replacing the stream after no reply";
pub const DIAG_CAUSE_TUNNEL: &str = "bringing the tunnel interface back";
pub const DIAG_CAUSE_NETWORK: &str = "after a network change or wake";
pub const DIAG_HEALTH_OFF: &str = "Health checks run while the VPN is on.";
pub const EXPORT_DIAGNOSTICS: &str = "Export Diagnostics…";
pub const EXPORT_DIAGNOSTICS_NOTE: &str =
    "Keys, UUIDs, tokens and the server's address are removed from the export.";
pub const DIAGNOSTICS_SAVED: &str = "Diagnostics saved";
pub const ERROR_DIAGNOSTICS_NOT_SAVED: &str =
    "The diagnostics file couldn't be saved. Pick another place.";
pub const DIAGNOSTICS_FILE_TYPE: &str = "Text files";

/// What the export's header says asked for it: "GrouPN for Linux 0.1.0".
pub fn diagnostics_client(version: &str) -> String {
    format!("{PRODUCT_NAME} for Linux {version}")
}

pub fn diag_since(state: &str, at: &str) -> String {
    format!("{state} since {at}")
}

pub fn diag_reconnecting(at: &str, cause: Option<&str>) -> String {
    match cause {
        Some(cause) => format!("Reconnecting since {at}, {cause}"),
        None => format!("Reconnecting since {at}"),
    }
}

pub fn diag_selection(profile: &str, exit: &str) -> String {
    format!("{profile} profile over {exit}")
}

pub fn diag_mtu(state: &str, mtu: u16) -> String {
    format!("{state}, MTU {mtu}")
}

pub fn diag_send_only(at: &str) -> String {
    format!("Sending only, no reply since {at}")
}

pub fn diag_port_listening(endpoint: &str) -> String {
    format!("{endpoint}, listening")
}

pub fn diag_port_not_listening(endpoint: &str) -> String {
    format!("{endpoint}, not listening")
}

pub fn diag_port_in_use(endpoint: &str, by: Option<&str>) -> String {
    match by {
        Some(by) => format!("{endpoint}, in use by {by}"),
        None => format!("{endpoint}, in use by another program"),
    }
}

pub fn diag_exit_success(exit: &str, ago: &str) -> String {
    format!("{exit}, last success {ago}")
}

pub fn diag_exit_no_success(exit: &str) -> String {
    format!("{exit}, no success yet")
}

pub fn diag_exit_failures(line: &str, failures: u32, reason: &str) -> String {
    if failures == 1 {
        format!("{line}; 1 failure, {reason}")
    } else {
        format!("{line}; {failures} failures in a row, the latest {reason}")
    }
}

pub fn diag_running(restarts: u32) -> String {
    format!("Running, {}", restarts_24h(restarts))
}

pub fn diag_crash_loop(restarts: u32) -> String {
    format!("Crash loop, {}", restarts_24h(restarts))
}

fn restarts_24h(restarts: u32) -> String {
    if restarts == 1 {
        "1 restart in 24 h".to_owned()
    } else {
        format!("{restarts} restarts in 24 h")
    }
}

pub fn diag_transfer(received: &str, sent: &str) -> String {
    format!("{received} received, {sent} sent")
}

// Preferences: the local network
pub const LOCAL_NETWORK_GROUP: &str = "Local Network";
pub const LOCAL_NETWORK_TITLE: &str = "Use the local network between devices";
pub const LOCAL_NETWORK_SUBTITLE: &str = "Devices on the same network reach each other without \
                                          the hub. The traffic stays encrypted.";
pub const LOCAL_NETWORK_PAUSE: &str =
    "Turning this off can pause traffic between them for a few seconds.";
pub const LOCAL_NETWORK_BLOCKED: &str = "This device can't use the local network yet";
/// GTK markup: the interfaces' names are in a monospace font.
pub const LOCAL_NETWORK_FIREWALL: &str = "Firewall rules that name <tt>groupn</tt> don't cover \
                                          this link. Name <tt>groupn-d0</tt> as well.";

/// An agent before contract revision 26, which has no switch for it.
pub fn local_network_needs_newer_service() -> String {
    format!("Using the local network needs a newer {PRODUCT_NAME} service.")
}

pub fn hub_local_network_off(hub: &str) -> String {
    format!("{hub} has this turned off")
}

pub fn hub_local_network_off_body(hub: &str) -> String {
    format!("Its devices reach each other through {hub}.")
}

pub fn hub_too_old(hub: &str) -> String {
    format!("{hub} needs a newer version")
}

pub fn hub_too_old_body(hub: &str) -> String {
    format!("Until then its devices reach each other through {hub}.")
}

// Preferences: automatic updates and versions
pub const PREFERENCES_TITLE: &str = "Preferences";
pub const UPDATES_TITLE: &str = "Updates";
pub const CHECK_NOW: &str = "Check Now";
pub const AUTO_UPDATE_TITLE: &str = "Install updates automatically";
pub const AUTO_UPDATE_SUBTITLE: &str = "New releases install in the background, the desktop \
                                        app's package too. Your connection stays up.";
pub const INSTALLED_TITLE: &str = "Installed";
pub const NEVER_CHECKED: &str = "Never checked";
pub const UPDATES_ROLLBACK_NOTE: &str =
    "If a new version can't reach your hub, the one you had comes back.";
pub const UPDATE_UP_TO_DATE: &str = "You have the newest release.";
pub const TONE_DONE: &str = "Done";
pub const TONE_INFO: &str = "Information";
pub const TONE_PROGRESS: &str = "In progress";
pub const TONE_WARNING: &str = "Warning";
pub const TONE_ERROR: &str = "Error";
pub const ABOUT_TITLE: &str = "About";
pub const VERSIONS_TITLE: &str = "Versions";

/// "Only releases signed by GrouPN install."
pub fn updates_description() -> String {
    format!("Only releases signed by {PRODUCT_NAME} install.")
}

/// An agent before contract revision 10, which has no automatic updates.
pub fn updates_need_newer_service() -> String {
    format!("Automatic updates need a newer {PRODUCT_NAME} service.")
}

/// Under the installed version while the service that runs is older than this app.
pub fn older_service(service: &str, app: &str) -> String {
    format!("The {PRODUCT_NAME} service is still {service}. This app is {app}.")
}

/// "GrouPN 0.2.0".
pub fn product_version(version: &str) -> String {
    format!("{PRODUCT_NAME} {version}")
}

pub fn last_checked(when: &str) -> String {
    format!("Last checked {when}")
}

/// A day or more ago: "on December 3".
pub fn on_date(date: &str) -> String {
    format!("on {date}")
}

pub fn update_available(latest: Option<&str>) -> String {
    match latest {
        Some(latest) => {
            format!("{PRODUCT_NAME} {latest} is out. Turn on automatic updates to install it.")
        }
        None => {
            format!("A new {PRODUCT_NAME} release is out. Turn on automatic updates to install it.")
        }
    }
}

pub fn update_installing(version: Option<&str>) -> String {
    match version {
        Some(version) => {
            format!("Installing {PRODUCT_NAME} {version}. Your connection stays up.")
        }
        None => format!("Installing a new {PRODUCT_NAME} release. Your connection stays up."),
    }
}

pub fn update_installed(version: &str, when: Option<&str>) -> String {
    match when {
        Some(when) => format!("{PRODUCT_NAME} {version} was installed {when}."),
        None => format!("{PRODUCT_NAME} {version} was installed."),
    }
}

pub fn update_rolled_back(version: Option<&str>, installed: &str) -> String {
    match version {
        Some(version) => format!(
            "{PRODUCT_NAME} {version} couldn't reach your hub, so {installed} came back. This \
             device skips {version}."
        ),
        None => format!(
            "The new release couldn't reach your hub, so {installed} came back. This device \
             skips it."
        ),
    }
}

pub fn update_failed() -> String {
    format!("Couldn't check or install the update. {PRODUCT_NAME} tries again later.")
}

pub fn update_refused() -> String {
    format!("The newest release isn't signed by {PRODUCT_NAME}, so nothing was installed.")
}

pub fn update_no_build() -> String {
    format!(
        "This copy of {PRODUCT_NAME} wasn't installed from a release package, so it doesn't \
         update itself."
    )
}

/// "app 0.1.2 · service 0.2.0"; the app's alone before the agent answers.
pub fn versions(app: &str, service: Option<&str>) -> String {
    match service {
        Some(service) => format!("app {app} · service {service}"),
        None => format!("app {app}"),
    }
}

// Kept services (service levels) on Status
pub const TITLE_OFF_KEPT_ONE: &str = "Off · 1 service kept";
pub const SUBTITLE_OFF_KEPT: &str = "Kept services still use the VPN";
pub const SUBTITLE_OFF_RULES_KEPT_ONE: &str = "Always rules and 1 kept service still use the VPN";
pub const KEPT_SERVICES_ONE: &str = "1 kept service";
pub const KEPT_WHILE_OFF_ONE: &str = "1 service kept while off";
pub const KEPT_IN_INTERNET_ONE: &str = "1 service kept in the Internet profile";
pub const SERVICES_LINK: &str = "Show Kept Services";
pub const KEPT_SERVICES_TITLE: &str = "Kept Services";

pub fn title_off_kept_many(count: u32) -> String {
    format!("Off · {count} services kept")
}

pub fn subtitle_off_rules_kept_many(count: u32) -> String {
    format!("Always rules and {count} kept services still use the VPN")
}

pub fn kept_services_many(count: u32) -> String {
    format!("{count} kept services")
}

pub fn kept_while_off_many(count: u32) -> String {
    format!("{count} services kept while off")
}

pub fn kept_in_internet_many(count: u32) -> String {
    format!("{count} services kept in the Internet profile")
}

// Service access levels
pub const LEVEL_LAN: &str = "Follows the Profile";
pub const LEVEL_INTERNET: &str = "Also in the Internet Profile";
pub const LEVEL_PEER_LAN: &str = "Follows their profile";
pub const LEVEL_PEER_INTERNET: &str = "Also in their Internet profile";
pub const LEVEL_WORD_LAN: &str = "follows the profile";
pub const LEVEL_WORD_INTERNET: &str = "also in the Internet profile";
pub const ACCESS_MENU_HEADING: &str = "Access on This Device";
pub const LEVEL_DIALOG_LABEL: &str = "Access for Peers";
pub const LEVEL_DIALOG_HINT: &str = "Each peer can change this for itself.";
pub const SERVICE_KEPT: &str = "Kept reachable";
pub const SERVICE_NOT_IN_PROFILE: &str = "Not in this profile";
pub const SAVED_LIST_INTERNET: &str = "Internet profile. Only services set to also in the \
                                       Internet profile, or always, are reachable now.";

/// The Full level as a menu item.
pub fn level_full() -> String {
    format!("Always, Even While {PRODUCT_NAME} Is Off")
}

/// The Full level as the announcing device's dialog offers it.
pub fn level_peer_full() -> String {
    format!("Always, even while their {PRODUCT_NAME} is off")
}

/// The Full level mid-sentence.
pub fn level_word_full() -> String {
    format!("always, even while {PRODUCT_NAME} is off")
}

/// "Access: follows the profile".
pub fn access_line(level: &str) -> String {
    format!("Access: {level}")
}

/// "Access: always… · set by you", for this device's own level.
pub fn access_line_set_by_you(line: &str) -> String {
    format!("{line} · set by you")
}

/// The level menu's first choice: "desk-01's Choice: Follows the Profile".
pub fn level_default_choice(peer: &str, level: &str) -> String {
    format!("{peer}'s Choice: {level}")
}

/// Announced after a level change went through: "Remote desktop access: follows the profile".
pub fn level_changed(service: &str, level: &str) -> String {
    format!("{service} access: {level}")
}

pub fn service_not_while_off() -> String {
    format!("Not while {PRODUCT_NAME} is off")
}

pub fn saved_list_off() -> String {
    format!(
        "Off. Only services set to always, even while {PRODUCT_NAME} is off, are reachable now."
    )
}

/// The saved list's note with the time of the sync it is from.
pub fn saved_list_as_of(note: &str, time: &str) -> String {
    format!("{note} List as of {time}.")
}

// App rules
pub const RULE_APP_INVALID: &str = "That isn't a valid app. Choose the app again.";
pub const APP_NOT_FOUND: &str = "not found on this device";
pub const APP_NOT_ENFORCEABLE: &str = "Rules can't be applied to this app on this device";
pub const APPS_NOT_YET: &str = "App rules are saved, but this device does not apply them yet.";
pub const APPS_BEST_EFFORT: &str = "App rules are best-effort on this device. A short burst \
                                    of an app's traffic can miss its rule.";
pub const ADD_RULE_DOMAIN: &str = "Domain or Address…";
pub const ADD_RULE_APP: &str = "App…";
pub const APP_PICKER_TITLE: &str = "Add an App Rule";
pub const APP_SEARCH_LABEL: &str = "Search apps";
pub const APPS_ON_DEVICE: &str = "Apps on this device";
pub const APP_BROWSE: &str = "Browse…";
pub const APP_BROWSE_TITLE: &str = "Choose a Program";
pub const APPS_LOADING: &str = "Finding apps…";
pub const APPS_NONE_FOUND: &str = "No Apps Found";
pub const APP_NONE_CHOSEN: &str = "Choose an app from the list, or browse for its program.";
pub const APP_NO_MATCH_HINT: &str = "Apps not in the app menu and not running now are not \
                                     listed. Browse for the app's program instead.";
pub const APP_NOT_A_PROGRAM: &str = "That file isn't a program. Choose the app's program or \
                                     its .desktop file.";
pub const APP_ADD_TO: &str = "Add to";
pub const APP_RUNNING_NOW: &str = "Running now. Quit it and open it again so the rule applies.";
pub const APP_FLATPAK: &str = "Flatpak";
pub const APP_SNAP: &str = "Snap";
pub const APP_SNAP_NOT_HELD: &str = "Snap starts this app where GrouPN can't follow it, so \
                                     rules can't hold it on Linux yet.";

/// A Snap app's line in the picker: "Snap · firefox · rules can't hold it yet".
pub fn app_snap_choice_line(name: &str) -> String {
    format!("{APP_SNAP} · {name} · rules can't hold it yet")
}
pub const COPY_COMMAND: &str = "Copy Command";
pub const COMMAND_COPIED: &str = "Command copied";
pub const APPS_WRAPPER_FAILED: &str = "The app menu entry for this rule couldn't be written. \
                                       Open the app with groupn run instead.";

/// The Linux note above the rules while any app rule exists.
pub fn apps_note_linux() -> String {
    format!(
        "An app follows its rule when it is opened from the app menu or with groupn run. \
         {PRODUCT_NAME} changes the app's menu entry for that. An app that runs now keeps its \
         route until it is opened again."
    )
}

/// "App · /usr/bin/firefox".
pub fn app_rule_line(detail: &str) -> String {
    format!("App · {detail}")
}

/// "Apps · 2".
pub fn rules_filter_apps(count: usize) -> String {
    format!("Apps · {count}")
}

/// "Add Firefox".
pub fn add_app(name: &str) -> String {
    format!("Add {name}")
}

/// "No app matches "torrent"".
pub fn app_no_match(query: &str) -> String {
    format!("No app matches \"{query}\"")
}

/// Announced after Browse picked an app: "Firefox chosen".
pub fn app_chosen(name: &str) -> String {
    format!("{name} chosen")
}

/// "Running · /usr/bin/firefox".
pub fn app_running_line(detail: &str) -> String {
    format!("Running · {detail}")
}

/// "Flatpak · org.mozilla.firefox".
pub fn app_packaged_line(kind: &str, name: &str) -> String {
    format!("{kind} · {name}")
}

/// The row line of a program with no app menu entry: it follows its rule only through the
/// command.
pub fn app_start_with(command: &str) -> String {
    format!("Start it with {command}")
}

// Network adapters on Status and their page
pub const NETWORK_LABEL: &str = "Network";
pub const NETWORK_NONE: &str = "No adapter can reach the network";
pub const NETWORK_READY: &str = "Ready for when you connect";
pub const NETWORK_CARRIES_BOTH: &str = "Carries the tunnel and direct traffic";
pub const NETWORK_CARRIES_TUNNEL: &str = "Carries the tunnel";
pub const NETWORK_CARRIES_DIRECT: &str = "Carries direct traffic";
pub const PREFERRED_FAILING: &str = "the server did not answer through it";
pub const PREFERRED_LINK_DOWN: &str = "it has no cable or network";
pub const PREFERRED_NO_ADDRESS: &str = "it has no address yet";
pub const PREFERRED_NO_ROUTE: &str = "it has no internet route";
pub const PREFERRED_UNUSABLE: &str = "it can't be used now";
pub const ADAPTERS_BUTTON: &str = "Adapters";
pub const ADAPTERS_TITLE: &str = "Network Adapters";
pub const ADAPTERS_MENU: &str = "Network Adapters";
pub const ADAPTER_RULES_BEST_EFFORT_SHORT: &str = "Adapter rules are best-effort on this device";
pub const ADAPTER_RULES_NOT_YET_SHORT: &str = "Adapter rules are saved, not applied yet";
pub const ADAPTERS_EMPTY_TITLE: &str = "No Adapters Found";
pub const ADAPTER_AUTOMATIC: &str = "Automatic";
pub const ADAPTER_PREFERRED: &str = "Preferred";
pub const ADAPTER_NEVER: &str = "Never";
pub const ADAPTER_ABSENT: &str = "Not connected now";
pub const ADAPTER_READY: &str = "Ready";
pub const ADAPTER_IN_USE_BOTH: &str = "In use: tunnel and direct traffic";
pub const ADAPTER_IN_USE_TUNNEL: &str = "In use: tunnel";
pub const ADAPTER_IN_USE_DIRECT: &str = "In use: direct traffic";
pub const SKIPPED_LINK_DOWN: &str = "Skipped: no cable or network";
pub const SKIPPED_NO_ADDRESS: &str = "Skipped: no address yet";
pub const SKIPPED_NO_ROUTE: &str = "Skipped: no internet route";
pub const SKIPPED_LOOPBACK: &str = "Skipped: loopback";
pub const SKIPPED_TAILSCALE: &str = "Skipped: Tailscale. Choose Preferred to use it.";
pub const SKIPPED_VPN: &str = "Skipped: another VPN. Choose Preferred to use it.";
pub const SKIPPED_VIRTUAL: &str = "Skipped: virtual adapter. Choose Preferred to use it.";
pub const SKIPPED_NEVER: &str = "Skipped: set to never";
pub const SKIPPED_FAILING: &str = "Passed over: the server did not answer through it";
pub const KIND_ETHERNET: &str = "Ethernet";
pub const KIND_WIFI: &str = "Wi-Fi";
pub const MOVE_UP: &str = "Move Up";
pub const MOVE_DOWN: &str = "Move Down";
pub const SKIP_APP: &str = "not a valid app";
pub const SKIP_ADAPTER: &str = "not a valid adapter";

pub fn adapters_intro() -> String {
    format!(
        "{PRODUCT_NAME} tries these in order. The first one that works carries the tunnel and \
         direct traffic."
    )
}

pub fn adapter_rules_exact() -> String {
    format!("{PRODUCT_NAME} keeps its traffic on the adapter these rules choose.")
}

pub fn adapter_rules_best_effort() -> String {
    format!(
        "{PRODUCT_NAME} keeps its own connections on the adapter these rules choose. The system \
         may still send some traffic another way."
    )
}

pub const ADAPTER_RULES_NOT_YET: &str = "Rules are saved, but this device does not apply them \
                                         yet. They take effect after an update that adds \
                                         adapter support here.";

pub fn adapters_empty_body() -> String {
    format!(
        "This device does not list its network adapters to {PRODUCT_NAME} yet. Rules imported \
         from a rules file still show here."
    )
}

pub fn adapter_list_name() -> String {
    format!("Adapters, in the order {PRODUCT_NAME} tries them")
}

pub fn skipped_own_tunnel() -> String {
    format!("Skipped: {PRODUCT_NAME}'s own tunnel")
}

/// "Tunnel on Wi-Fi, direct traffic on Ethernet".
pub fn network_split(tunnel: &str, direct: &str) -> String {
    format!("Tunnel on {tunnel}, direct traffic on {direct}")
}

/// "Ethernet is preferred, but the server did not answer through it".
pub fn network_preferred_skipped(name: &str, why: &str) -> String {
    format!("{name} is preferred, but {why}")
}

/// "Preferred, 1st".
pub fn adapter_preferred_place(place: &str) -> String {
    format!("Preferred, {place}")
}

/// The row's menu button: "Rule for Wi-Fi".
pub fn adapter_rule_for(name: &str) -> String {
    format!("Rule for {name}")
}

/// Announced after a rule change or a move: "Wi-Fi: Preferred, 1st".
pub fn adapter_changed(name: &str, rule: &str) -> String {
    format!("{name}: {rule}")
}

/// Announced when another adapter carries the traffic: "Network: Wi-Fi, Carries the tunnel".
pub fn network_changed(value: &str) -> String {
    format!("{NETWORK_LABEL}: {value}")
}

/// An adapter whose name another one has too: "Ethernet (enp0s6)".
pub fn adapter_with_system_name(name: &str, system: &str) -> String {
    format!("{name} ({system})")
}

// Adapters for apps
pub const APP_ADAPTERS_TITLE: &str = "Adapters for Apps";
pub const APP_ADAPTERS_INTRO: &str = "An app can prefer adapters of its own, such as Wi-Fi for \
                                      one program. Everything else keeps the device's order.";
pub const APP_ADAPTERS_ADD: &str = "Add App…";
pub const APP_ADAPTERS_CHANGE: &str = "Change Adapters…";
pub const APP_ADAPTERS_OF_RULE: &str = "Adapters for This App…";
pub const APP_ADAPTERS_CHOOSE: &str = "Choose an App";
pub const APP_ADAPTERS_NEXT: &str = "Next";
pub const APP_ADAPTERS_SAVE: &str = "Save Changes";
pub const APP_ADAPTERS_ADD_ONE: &str = "Add Adapter";
pub const APP_ADAPTERS_NONE: &str = "Choose at least one adapter.";
pub const APP_ADAPTERS_TAKEN: &str = "Has its own adapters already";
pub const APP_ADAPTERS_SNAP: &str = "Snap apps can't have adapters of their own yet";
pub const APP_ADAPTERS_NOT_ENFORCEABLE: &str = "This device can't choose an adapter for this app";
pub const APP_ADAPTERS_RUNNING_NOW: &str =
    "Running now. Quit it and open it again so this applies.";
pub const APP_ADAPTERS_WRAPPER_FAILED: &str = "An app menu entry couldn't be written. Open the \
                                               app with groupn run instead.";
pub const APP_USES_DEVICE_ORDER: &str = "Uses the device's order now";
pub const APP_ADAPTER_NEVER: &str = "Ready. Set to never for everything else";
pub const APP_ADAPTER_VPN: &str = "Another VPN";
pub const APP_ADAPTER_VIRTUAL: &str = "Virtual adapter";
pub const APP_ADAPTER_LINK_DOWN: &str = "No cable or network";
pub const APP_ADAPTER_NO_ADDRESS: &str = "No address yet";
pub const APP_ADAPTER_NO_ROUTE: &str = "No internet route";
pub const APP_ADAPTER_UNUSABLE: &str = "Can't be used now";
pub const APPS_HAVE_ADAPTERS_ONE: &str = "1 app has its own adapters";
pub const APP_ADAPTERS_ACTIVE_ONE: &str = "1 app adapter active";

/// "Prefers Wi-Fi, then Ethernet 2".
pub fn app_prefers(adapters: &[String]) -> String {
    format!("Prefers {}", adapters.join(", then "))
}

/// "Uses Wi-Fi now".
pub fn app_uses(adapter: &str) -> String {
    format!("Uses {adapter} now")
}

pub fn app_adapter_absent(adapter: &str) -> String {
    format!("{adapter} isn't connected")
}

pub fn app_adapter_link_down(adapter: &str) -> String {
    format!("{adapter} has no cable or network")
}

pub fn app_adapter_no_address(adapter: &str) -> String {
    format!("{adapter} has no address yet")
}

pub fn app_adapter_no_route(adapter: &str) -> String {
    format!("{adapter} has no internet route")
}

pub fn app_adapter_unusable(adapter: &str) -> String {
    format!("{adapter} can't be used now")
}

pub fn app_adapter_failing(adapter: &str) -> String {
    format!("{adapter} is passed over for now: a connection failed through it")
}

pub fn app_hub_blocked(hub: &str, adapter: &str) -> String {
    format!(
        "{hub} doesn't answer through {adapter}, so connections through {hub} use the next adapter"
    )
}

/// [`app_hub_blocked`] for several hubs, `names` joining them.
pub fn app_hubs_blocked(names: &str, adapter: &str) -> String {
    format!(
        "{names} don't answer through {adapter}, so connections through them use the next adapter"
    )
}

/// The row's menu button: "More for Firefox".
pub fn app_adapters_more(app: &str) -> String {
    format!("More for {app}")
}

pub fn app_adapters_remove(app: &str) -> String {
    format!("Remove {app}")
}

pub fn app_adapters_for(app: &str) -> String {
    format!("Adapters for {app}")
}

pub fn app_adapters_order(app: &str) -> String {
    format!("Tried in this order. While none works, {app} follows the device's order.")
}

/// The chosen adapters' list as a screen reader names it.
pub fn app_adapters_list(app: &str) -> String {
    format!("Adapters for {app}, first one first")
}

pub fn app_adapters_limit(count: usize) -> String {
    format!("An app can prefer {count} adapters at most. Remove one to add another.")
}

pub fn app_adapters_restart(app: &str) -> String {
    format!("Quit {app} and open it again so this applies.")
}

/// Browse picked an app that has its own adapters.
pub fn app_adapters_taken(app: &str) -> String {
    format!("{app} has its own adapters already.")
}

pub fn app_adapter_move_up(adapter: &str) -> String {
    format!("Move {adapter} Up")
}

pub fn app_adapter_move_down(adapter: &str) -> String {
    format!("Move {adapter} Down")
}

pub fn app_adapter_remove(adapter: &str) -> String {
    format!("Remove {adapter}")
}

/// A chosen adapter's place, as a screen reader says it: "1 of 2".
pub fn app_adapter_place(place: usize, count: usize) -> String {
    format!("{place} of {count}")
}

/// Announced after a move or an addition: "Wi-Fi: 1st of 2".
pub fn app_adapter_moved(adapter: &str, place: &str, count: usize) -> String {
    format!("{adapter}: {place} of {count}")
}

pub fn app_adapter_removed(adapter: &str) -> String {
    format!("{adapter} removed")
}

/// Announced once the agent kept an app's adapters: "Firefox: Prefers Wi-Fi".
pub fn app_adapters_kept(app: &str, prefers: &str) -> String {
    format!("{app}: {prefers}")
}

pub fn app_adapters_cleared(app: &str) -> String {
    format!("{app} follows the device's order")
}

/// Status's Network row and the tray: "2 apps have their own adapters".
pub fn apps_have_adapters_many(count: u32) -> String {
    format!("{count} apps have their own adapters")
}

pub fn app_adapters_active_many(count: u32) -> String {
    format!("{count} app adapters active")
}

/// Status's title and the tray's line while off: "Off · 2 app adapters active".
pub fn off_with(state: &str, active: &str) -> String {
    format!("{state} · {active}")
}

// Importing adapters
pub const IMPORT_NO_NEW_RULES: &str = "There are no new always or never rules in this file.";
pub const IMPORT_ADAPTERS: &str = "Import Adapters";
pub const IMPORT_ADAPTER_WAITS: &str =
    "An adapter this device doesn't have waits until it is connected.";

/// "Rules for 2 adapters and the adapters of 1 app will be set."
pub fn import_adapters_set(what: &str) -> String {
    format!("{} will be set.", capitalized(what))
}

/// The notice after an import: "Set rules for 2 adapters and the adapters of 1 app."
pub fn imported_adapters(what: &str) -> String {
    format!("Set {what}.")
}

/// "rules for 2 adapters", "the adapters of 1 app", or both joined.
pub fn import_adapters_what(adapters: u32, apps: u32) -> String {
    let rules = match adapters {
        1 => "a rule for 1 adapter".to_owned(),
        _ => format!("rules for {adapters} adapters"),
    };
    let of_apps = match apps {
        1 => "the adapters of 1 app".to_owned(),
        _ => format!("the adapters of {apps} apps"),
    };
    match (adapters, apps) {
        (_, 0) => rules,
        (0, _) => of_apps,
        _ => format!("{rules} and {of_apps}"),
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

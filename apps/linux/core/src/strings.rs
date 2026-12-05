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
pub const NOT_YET_TITLE: &str = "Not Available Yet";
pub const NOT_YET_BODY: &str = "This view comes in a later version.";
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
        "This bundle is for a phone. Import it in the sing-box app on {name}, and choose the \
         bundle made for this computer here."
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

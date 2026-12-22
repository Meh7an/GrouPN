//! The Change My Address dialog (design/screens/ScreenRouting.dc.html): the overlay's prefix, a
//! host number typed or picked from the server's free ones, and the agent's answer. A number
//! another peer holds is sent anyway, so the server names that peer; it refuses before anything
//! on this device changes.

use std::net::Ipv4Addr;

use contract::Error;
use shared::{
    AddressLease, HostNumber, Overlay,
    api::{ApiError, FreeAddresses},
};

use crate::{CallFailure, names, strings};

/// How many free numbers the dialog suggests at once.
pub const MAX_SUGGESTIONS: usize = 8;

/// Reads a typed host number: digits only, 2 to 254.
pub fn parse_host(text: &str) -> Option<HostNumber> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u8>()
        .ok()
        .and_then(|number| HostNumber::new(number).ok())
}

/// Free numbers that start with what is typed, in the order given, leaving out the typed one.
pub fn suggest(free: &[HostNumber], text: &str) -> Vec<String> {
    let typed = text.trim();
    free.iter()
        .map(|host| host.get().to_string())
        .filter(|number| number.starts_with(typed) && number != typed)
        .take(MAX_SUGGESTIONS)
        .collect()
}

/// The dialog's state. The app reads the free numbers and sends the change; this holds what
/// the dialog shows in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressChange {
    current: Ipv4Addr,
    free: Vec<HostNumber>,
    input: String,
    host: Option<HostNumber>,
    field_error: Option<String>,
    error: Option<String>,
    changing: bool,
    moved: Option<Ipv4Addr>,
}

impl AddressChange {
    /// The dialog for a device at `current`.
    pub fn new(current: Ipv4Addr) -> Self {
        Self {
            current,
            free: Vec::new(),
            input: String::new(),
            host: None,
            field_error: None,
            error: None,
            changing: false,
            moved: None,
        }
    }

    /// "10.66.0.", shown before the field.
    pub fn prefix(&self) -> String {
        let [a, b, c, _] = self.current.octets();
        format!("{a}.{b}.{c}.")
    }

    /// The hub's overlay: the /24 of this device's address.
    fn overlay(&self) -> Overlay {
        Overlay::containing(self.current)
    }

    pub fn intro(&self) -> String {
        strings::address_change_now(&self.current.to_string())
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    /// Takes what the field holds now.
    pub fn set_input(&mut self, text: &str) {
        self.input = text.to_owned();
        if text.trim().is_empty() {
            self.host = None;
            self.field_error = None;
            return;
        }
        self.host = parse_host(text);
        self.field_error = match self.host {
            None => Some(strings::ADDRESS_NOT_A_NUMBER.to_owned()),
            Some(host) if host.address(self.overlay()) == self.current => {
                Some(strings::address_is_current(&self.current.to_string()))
            }
            Some(_) => None,
        };
    }

    /// The number to move to; `None` while the field is empty or not valid.
    pub fn host(&self) -> Option<HostNumber> {
        self.host
    }

    /// Why the number cannot be used; `None` while it can or the field is empty.
    pub fn field_error(&self) -> Option<&str> {
        self.field_error.as_deref()
    }

    /// A refusal not about the number, or a failed read of the free ones.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_changing(&self) -> bool {
        self.changing
    }

    pub fn can_edit(&self) -> bool {
        !self.changing
    }

    pub fn can_change(&self) -> bool {
        !self.changing && self.host.is_some() && self.field_error.is_none()
    }

    /// Free host numbers that start with what is typed, lowest first.
    pub fn suggestions(&self) -> Vec<String> {
        suggest(&self.free, &self.input)
    }

    /// The address the agent moved this device to; `None` until it did.
    pub fn moved(&self) -> Option<Ipv4Addr> {
        self.moved
    }

    /// Takes the server's free numbers, for the suggestions.
    pub fn finish_load(&mut self, answer: Result<FreeAddresses, CallFailure>) {
        match answer {
            Ok(free) => {
                self.free = free.hosts;
                self.error = self
                    .free
                    .is_empty()
                    .then(|| strings::ERROR_POOL_FULL.to_owned());
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    /// Starts the change: returns the number for the app to send, or `None` while it cannot.
    pub fn begin_change(&mut self) -> Option<HostNumber> {
        if !self.can_change() {
            return None;
        }
        self.changing = true;
        self.error = None;
        self.host
    }

    /// Takes the agent's answer. Returns true once this device moved; otherwise the reason
    /// shows on the field (the address is taken) or above it.
    pub fn finish_change(&mut self, answer: Result<AddressLease, CallFailure>) -> bool {
        self.changing = false;
        match answer {
            Ok(lease) => {
                self.moved = Some(lease.address(self.overlay()));
                true
            }
            Err(CallFailure::Refused(Error::Server(taken @ ApiError::AddressTaken { .. }))) => {
                self.field_error = Some(names::describe_refusal_in(
                    &Error::Server(taken),
                    self.overlay(),
                ));
                false
            }
            Err(CallFailure::Unavailable) => {
                // A deadline or a lost agent can come after the server moved this device.
                self.error = Some(strings::address_change_unknown());
                false
            }
            Err(failure) => {
                self.error = Some(names::describe(&failure));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use contract::AgentError;
    use shared::{Profile, Timestamp};

    use super::*;
    use crate::status::{
        StatusModel,
        tests::{FULL, FixedTime, SINCE, status},
    };

    fn host(number: u8) -> HostNumber {
        HostNumber::new(number).unwrap()
    }

    fn free(numbers: &[u8]) -> FreeAddresses {
        FreeAddresses {
            hosts: numbers.iter().copied().map(host).collect(),
        }
    }

    fn change() -> AddressChange {
        AddressChange::new(Ipv4Addr::new(10, 66, 0, 21))
    }

    fn lease(number: u8) -> AddressLease {
        AddressLease {
            peer: "laptop-07".parse().unwrap(),
            host: host(number),
            since: SINCE,
        }
    }

    fn model(connection: shared::ConnectionState, profile: Profile) -> StatusModel {
        let mut status = status(connection, shared::Routes::default());
        status.selection = Some(shared::Selection { profile, ..FULL });
        let mut model = StatusModel::new(Box::new(FixedTime));
        model.apply(status);
        model
    }

    fn connected(profile: Profile) -> shared::ConnectionState {
        shared::ConnectionState::Connected {
            selection: shared::Selection { profile, ..FULL },
            since: SINCE,
        }
    }

    #[test]
    fn test_the_change_is_offered_only_while_connected_in_lan_or_full() {
        let mut full = model(connected(Profile::Full), Profile::Full);
        assert!(full.can_change_address());
        assert_eq!(full.change_address_label(), "Change My Address…");
        assert!(full.address_change().is_some());

        assert!(model(connected(Profile::Lan), Profile::Lan).can_change_address());

        let internet = model(connected(Profile::Internet), Profile::Internet);
        assert!(!internet.can_change_address());
        assert_eq!(
            internet.change_address_label(),
            "Change My Address (Not in the Internet Profile)"
        );
        assert_eq!(internet.address_change(), None);

        let at = Timestamp::from_unix_seconds(0);
        for not_up in [
            shared::ConnectionState::Off,
            shared::ConnectionState::Connecting { selection: FULL },
            shared::ConnectionState::Reconnecting {
                selection: FULL,
                since: at,
                cause: None,
            },
            shared::ConnectionState::Down {
                selection: FULL,
                since: at,
            },
        ] {
            let model = model(not_up, Profile::Full);
            assert!(!model.can_change_address());
            assert_eq!(
                model.change_address_label(),
                "Change My Address (Once the Tunnel Is Up)"
            );
        }

        full.set_unreachable();
        assert!(!full.can_change_address());
    }

    #[test]
    fn test_the_dialog_shows_the_prefix_and_the_current_address() {
        let change = change();

        assert_eq!(change.prefix(), "10.66.0.");
        assert_eq!(
            change.intro(),
            "Now 10.66.0.21. Peers reach this device at the new address within a minute."
        );
        assert!(!change.can_change());
        assert_eq!(change.field_error(), None);
    }

    #[test]
    fn test_a_number_outside_the_pool_or_the_current_one_cannot_be_sent() {
        let mut change = change();

        for input in ["1", "255", "0", "abc", "2.5", "-3", "99999999999"] {
            change.set_input(input);
            assert_eq!(
                change.field_error(),
                Some("Enter a number from 2 to 254."),
                "{input}"
            );
            assert!(!change.can_change(), "{input}");
        }

        change.set_input("21");
        assert_eq!(
            change.field_error(),
            Some("This device has 10.66.0.21 now. Pick another address.")
        );
        assert!(!change.can_change());

        change.set_input(" 30 ");
        assert_eq!(change.field_error(), None);
        assert_eq!(change.host(), Some(host(30)));
        assert!(change.can_change());

        change.set_input("");
        assert_eq!(change.field_error(), None);
        assert!(!change.can_change());
    }

    #[test]
    fn test_the_free_addresses_are_suggested_as_typed() {
        let mut change = change();

        change.finish_load(Ok(free(&[2, 3, 30, 31])));

        assert_eq!(change.suggestions(), ["2", "3", "30", "31"]);
        change.set_input("3");
        assert_eq!(change.suggestions(), ["30", "31"]);
        change.set_input("30");
        assert!(change.suggestions().is_empty());
        assert_eq!(change.error(), None);
    }

    #[test]
    fn test_suggestions_stop_at_eight() {
        let mut change = change();

        change.finish_load(Ok(free(&(2..=20).collect::<Vec<u8>>())));

        assert_eq!(
            change.suggestions(),
            ["2", "3", "4", "5", "6", "7", "8", "9"]
        );
    }

    #[test]
    fn test_an_empty_pool_or_a_failed_read_says_so_and_typing_still_works() {
        let mut change = change();
        change.finish_load(Ok(free(&[])));
        assert_eq!(
            change.error(),
            Some("No free address is left. Ask an admin to free one.")
        );

        let mut change = self::change();
        change.finish_load(Err(CallFailure::Refused(Error::Agent(
            AgentError::ServerUnreachable,
        ))));
        assert!(change.error().is_some());
        change.set_input("40");
        assert!(change.can_change());
    }

    #[test]
    fn test_a_change_sends_the_number_and_reports_the_new_address() {
        let mut change = change();
        change.set_input("30");

        assert_eq!(change.begin_change(), Some(host(30)));
        assert!(change.finish_change(Ok(lease(30))));

        assert_eq!(change.moved(), Some(Ipv4Addr::new(10, 66, 0, 30)));
        assert!(!change.is_changing());
    }

    #[test]
    fn test_a_taken_address_names_the_peer_on_the_field() {
        let mut change = change();
        change.set_input("22");
        change.begin_change();

        let taken = Error::Server(ApiError::AddressTaken {
            host: host(22),
            by: "desk-01".parse().unwrap(),
        });
        assert!(!change.finish_change(Err(CallFailure::Refused(taken))));

        assert_eq!(
            change.field_error(),
            Some("10.66.0.22 is used by desk-01. Pick a free address.")
        );
        assert_eq!(change.error(), None);
        assert!(!change.can_change());
        change.set_input("30");
        assert_eq!(change.field_error(), None);
        assert!(change.can_change());
    }

    #[test]
    fn test_other_refusals_show_above_the_field() {
        let mut change = change();
        change.set_input("30");
        change.begin_change();

        let busy = CallFailure::Refused(Error::Agent(AgentError::Busy));
        assert!(!change.finish_change(Err(busy)));

        assert_eq!(
            change.error(),
            Some("GrouPN is busy with another change. Try again in a moment.")
        );
        assert_eq!(change.field_error(), None);
        assert!(change.can_change());
    }

    #[test]
    fn test_a_lost_answer_says_the_change_may_have_happened() {
        let mut change = change();
        change.set_input("30");
        change.begin_change();

        assert!(!change.finish_change(Err(CallFailure::Unavailable)));

        assert_eq!(
            change.error(),
            Some("GrouPN can't tell whether the address changed. Check My Address on Status.")
        );
    }

    #[test]
    fn test_nothing_is_sent_twice_while_a_change_is_in_flight() {
        let mut change = change();
        change.set_input("30");

        assert_eq!(change.begin_change(), Some(host(30)));
        assert!(!change.can_change());
        assert!(!change.can_edit());
        assert_eq!(change.begin_change(), None);

        assert!(change.finish_change(Ok(lease(30))));
    }
}

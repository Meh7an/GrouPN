//! Admin's Server Settings area: the site REALITY borrows and the CDN fallback, read from the
//! server as they are now. Each change is signed and audited and changes every device's
//! transport, so its dialog says what it does first. Turning the CDN fallback on or off leaves a
//! root step on the server, which the page shows with Copy Command until it is closed or the
//! page is left.

use shared::{AdminAction, CdnPort, CdnSettings, DomainName, Host, api::AdminSettings};

use crate::{CallFailure, names, strings};

/// The domain the field holds, as the agent reads it; `None` when it is not one.
fn parse_domain(input: &str) -> Option<DomainName> {
    input.trim().parse().ok()
}

fn is_blank(input: &str) -> bool {
    input.trim().is_empty()
}

/// The Change the REALITY SNI dialog: one domain name, other than the current one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SniForm {
    current: String,
    input: String,
    error: Option<String>,
    busy: bool,
}

impl SniForm {
    fn new(current: &str) -> Self {
        Self {
            current: current.to_owned(),
            input: String::new(),
            error: None,
            busy: false,
        }
    }

    /// "Now www.example.com."
    pub fn now(&self) -> String {
        strings::admin_sni_now(&self.current)
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn set_input(&mut self, input: &str) {
        self.input = input.to_owned();
    }

    /// What is wrong with the field; nothing while it is empty.
    pub fn input_error(&self) -> Option<&'static str> {
        if is_blank(&self.input) {
            return None;
        }
        match parse_domain(&self.input) {
            None => Some(strings::ADMIN_DOMAIN_INVALID),
            Some(name) if name.as_str() == self.current => Some(strings::ADMIN_SNI_SAME),
            Some(_) => None,
        }
    }

    /// The name to send; `None` while the field is empty or not valid.
    pub fn sni(&self) -> Option<DomainName> {
        parse_domain(&self.input).filter(|name| name.as_str() != self.current)
    }

    /// The server's refusal, shown above the field.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn can_save(&self) -> bool {
        self.sni().is_some() && !self.busy
    }
}

/// The Turn On and Change dialogs of the CDN fallback: its proxied domain, the origin port
/// Cloudflare connects to, and an optional clean address for devices to dial. A running
/// fallback keeps its port; moving it means turning it off first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdnForm {
    current: Option<CdnSettings>,
    domain: String,
    port: u16,
    edge: String,
    error: Option<String>,
    busy: bool,
}

impl CdnForm {
    fn new(current: Option<&CdnSettings>) -> Self {
        Self {
            current: current.cloned(),
            domain: current.map_or_else(String::new, |cdn| cdn.domain.to_string()),
            port: current.map_or(CdnPort::ALLOWED[0], |cdn| cdn.origin_port.get()),
            edge: current
                .and_then(|cdn| cdn.edge.as_ref())
                .map_or_else(String::new, ToString::to_string),
            error: None,
            busy: false,
        }
    }

    pub fn is_new(&self) -> bool {
        self.current.is_none()
    }

    pub fn title(&self) -> &'static str {
        if self.is_new() {
            strings::ADMIN_CDN_ON_TITLE
        } else {
            strings::ADMIN_CDN_CHANGE_TITLE
        }
    }

    pub fn save_label(&self) -> &'static str {
        if self.is_new() {
            strings::ADMIN_CDN_ON_BUTTON
        } else {
            strings::SAVE
        }
    }

    pub fn domain(&self) -> &str {
        &self.domain
    }

    pub fn set_domain(&mut self, domain: &str) {
        self.domain = domain.to_owned();
    }

    pub fn domain_error(&self) -> Option<&'static str> {
        (!is_blank(&self.domain) && parse_domain(&self.domain).is_none())
            .then_some(strings::ADMIN_DOMAIN_INVALID)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Picks the origin port; a running fallback keeps its own.
    pub fn set_port(&mut self, port: u16) {
        if self.can_pick_port() && CdnPort::ALLOWED.contains(&port) {
            self.port = port;
        }
    }

    pub fn can_pick_port(&self) -> bool {
        self.is_new() && !self.busy
    }

    /// The port picker is off with "turn it off first" under it.
    pub fn is_port_locked(&self) -> bool {
        !self.is_new()
    }

    pub fn edge(&self) -> &str {
        &self.edge
    }

    pub fn set_edge(&mut self, edge: &str) {
        self.edge = edge.to_owned();
    }

    pub fn edge_error(&self) -> Option<&'static str> {
        (!is_blank(&self.edge) && self.edge.trim().parse::<Host>().is_err())
            .then_some(strings::ADMIN_EDGE_INVALID)
    }

    /// The server's refusal, shown above the fields.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Something valid that differs from what runs now.
    pub fn can_save(&self) -> bool {
        !self.busy
            && self
                .to_settings()
                .is_some_and(|settings| Some(&settings) != self.current.as_ref())
    }

    /// The settings to send; `None` while a field is not valid.
    pub fn to_settings(&self) -> Option<CdnSettings> {
        let edge = if is_blank(&self.edge) {
            None
        } else {
            Some(self.edge.trim().parse().ok()?)
        };
        Some(CdnSettings {
            domain: parse_domain(&self.domain)?,
            origin_port: CdnPort::new(self.port).ok()?,
            edge,
        })
    }
}

/// What a signed change does, for the notice once it went through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    Sni(String),
    CdnOn(String),
    CdnChanged(String),
    CdnOff,
}

impl Change {
    fn notice(&self) -> String {
        match self {
            Self::Sni(sni) => strings::admin_sni_changed(sni),
            Self::CdnOn(domain) => strings::admin_cdn_turned_on(domain),
            Self::CdnChanged(domain) => strings::admin_cdn_changed(domain),
            Self::CdnOff => strings::ADMIN_CDN_TURNED_OFF.to_owned(),
        }
    }
}

/// The area's state: the settings as last read, the open dialog and the change in flight.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerSettings {
    settings: Option<AdminSettings>,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    root_step: Option<String>,
    change: Option<Change>,
    /// The Change the REALITY SNI dialog while it is open.
    pub sni_form: Option<SniForm>,
    /// The Turn On or Change dialog of the CDN fallback while it is open.
    pub cdn_form: Option<CdnForm>,
    turning_off: bool,
}

impl ServerSettings {
    pub fn is_loaded(&self) -> bool {
        self.settings.is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    /// A first read failed: the page shows why with Try Again in place of the values.
    pub fn is_load_failed(&self) -> bool {
        !self.is_loaded() && !self.loading && self.error.is_some()
    }

    pub fn sni(&self) -> &str {
        self.settings
            .as_ref()
            .map_or("", |settings| settings.reality_sni.as_str())
    }

    fn cdn(&self) -> Option<&CdnSettings> {
        self.settings.as_ref()?.cdn.as_ref()
    }

    pub fn is_cdn_on(&self) -> bool {
        self.cdn().is_some()
    }

    /// "Turn On…" while off, "Change…" while on.
    pub fn cdn_set_label(&self) -> &'static str {
        if self.is_cdn_on() {
            strings::ADMIN_CDN_CHANGE
        } else {
            strings::ADMIN_CDN_TURN_ON
        }
    }

    /// "cdn.example.com", or "Off".
    pub fn cdn_summary(&self) -> String {
        self.cdn().map_or_else(
            || strings::ADMIN_CDN_OFF.to_owned(),
            |cdn| cdn.domain.to_string(),
        )
    }

    /// "Port 2053 · edge 198.51.100.7"; empty while off.
    pub fn cdn_detail(&self) -> String {
        let Some(cdn) = self.cdn() else {
            return String::new();
        };
        let port = strings::admin_cdn_port(cdn.origin_port.get());
        match &cdn.edge {
            Some(edge) => {
                [port, strings::admin_cdn_edge(&edge.to_string())].join(strings::LINE_SEPARATOR)
            }
            None => port,
        }
    }

    /// What an SNI change does to devices, by whether the CDN can carry them.
    pub fn sni_impact(&self) -> &'static str {
        if self.is_cdn_on() {
            strings::ADMIN_SNI_IMPACT_CDN
        } else {
            strings::ADMIN_SNI_IMPACT_NO_CDN
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What the last change did, such as "Changed the SNI to www.example.org".
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The root command the server needs next; `None` when none is waiting.
    pub fn root_step(&self) -> Option<&str> {
        self.root_step.as_deref()
    }

    pub fn dismiss_root_step(&mut self) {
        self.root_step = None;
    }

    /// The Turn Off confirmation is open.
    pub fn is_turning_off(&self) -> bool {
        self.turning_off
    }

    pub fn open_sni(&mut self) {
        if self.is_loaded() {
            self.sni_form = Some(SniForm::new(self.sni()));
        }
    }

    pub fn open_cdn(&mut self) {
        if self.is_loaded() {
            self.cdn_form = Some(CdnForm::new(self.cdn()));
        }
    }

    pub fn ask_turn_off(&mut self) {
        self.turning_off = self.is_cdn_on();
    }

    pub fn close_turn_off(&mut self) {
        self.turning_off = false;
    }

    pub(crate) fn begin_load(&mut self) -> bool {
        if self.loading {
            return false;
        }
        self.loading = true;
        true
    }

    pub(crate) fn finish_load(&mut self, answer: Result<AdminSettings, CallFailure>) {
        self.loading = false;
        match answer {
            Ok(settings) => {
                self.settings = Some(settings);
                self.error = None;
            }
            Err(failure) => self.error = Some(names::describe(&failure)),
        }
    }

    /// The read failed because admin locked.
    pub(crate) fn fail_load(&mut self, reason: String) {
        self.loading = false;
        self.error = Some(reason);
    }

    /// A new visit from the hub: the last visit's notice and root step stay behind.
    pub(crate) fn show(&mut self) {
        self.notice = None;
        self.root_step = None;
        self.close_dialogs();
    }

    pub(crate) fn close_dialogs(&mut self) {
        self.sni_form = None;
        self.cdn_form = None;
        self.turning_off = false;
    }

    pub(crate) fn sni_action(&self) -> Option<(AdminAction, Change)> {
        let form = self.sni_form.as_ref().filter(|form| !form.busy)?;
        let sni = form.sni()?;
        let change = Change::Sni(sni.to_string());
        Some((AdminAction::SetRealitySni { sni }, change))
    }

    pub(crate) fn cdn_action(&self) -> Option<(AdminAction, Change)> {
        let form = self.cdn_form.as_ref().filter(|form| form.can_save())?;
        let cdn = form.to_settings()?;
        let domain = cdn.domain.to_string();
        let change = if form.is_new() {
            Change::CdnOn(domain)
        } else {
            Change::CdnChanged(domain)
        };
        Some((AdminAction::SetCdn { cdn: Some(cdn) }, change))
    }

    pub(crate) fn turn_off_action(&mut self) -> Option<(AdminAction, Change)> {
        self.turning_off = false;
        self.is_cdn_on()
            .then_some((AdminAction::SetCdn { cdn: None }, Change::CdnOff))
    }

    /// A change was handed to the SSH agent.
    pub(crate) fn start(&mut self, change: Change) {
        self.change = Some(change);
        self.notice = None;
        self.error = None;
        self.set_busy(true);
    }

    /// Shows why a change did not go through: on the open dialog, else above the values.
    pub(crate) fn refuse(&mut self, reason: String) {
        self.set_busy(false);
        if let Some(form) = &mut self.sni_form {
            form.error = Some(reason);
        } else if let Some(form) = &mut self.cdn_form {
            form.error = Some(reason);
        } else {
            self.error = Some(reason);
        }
    }

    /// Ends a change: on success the dialog closes, the page says what changed, and a root
    /// step the server asks for shows.
    pub(crate) fn finish(&mut self, result: Result<Option<String>, String>) {
        let change = self.change.take();
        match result {
            Ok(root_step) => {
                self.sni_form = None;
                self.cdn_form = None;
                self.notice = change.as_ref().map(Change::notice);
                if root_step.is_some() {
                    self.root_step = root_step;
                }
            }
            Err(reason) => self.refuse(reason),
        }
    }

    fn set_busy(&mut self, busy: bool) {
        if let Some(form) = &mut self.sni_form {
            form.busy = busy;
        }
        if let Some(form) = &mut self.cdn_form {
            form.busy = busy;
        }
    }
}

#[cfg(test)]
mod tests {
    use contract::Error;
    use shared::api::{ApiError, CDN_ON_STEP};

    use super::{
        super::{
            AdminDone, AdminRead, AdminRequest, Section,
            tests::{Fixture, refused},
        },
        *,
    };

    const IMPACT_CDN: &str = "Every node and phone gets the new site. Nodes connected over \
                              REALITY lose the server until they read it over the CDN fallback \
                              or import a new bundle; phones need new profiles.";
    const IMPACT_NO_CDN: &str = "Every node and phone gets the new site. The CDN fallback is off, \
                                 so every node connected over REALITY loses the server until it \
                                 imports a new bundle, and phones need new profiles.";
    const DOMAIN_INVALID: &str = "Enter a domain name such as www.example.org.";

    fn cdn() -> CdnSettings {
        CdnSettings {
            domain: "cdn.example.com".parse().unwrap(),
            origin_port: CdnPort::new(2053).unwrap(),
            edge: Some("198.51.100.7".parse().unwrap()),
        }
    }

    /// Unlocked, on Server Settings with the settings read.
    fn on_settings(cdn: Option<CdnSettings>) -> Fixture {
        let mut fixture = Fixture::unlocked();
        let admin = &mut fixture.admin;
        admin.open_section(Section::Settings);
        assert_eq!(admin.take_reads(), vec![AdminRead::Settings]);
        assert!(admin.begin_load_settings());
        admin.finish_load_settings(Ok(AdminSettings {
            reality_sni: "www.example.com".parse().unwrap(),
            cdn,
        }));
        fixture
    }

    fn sent_cdn(request: &AdminRequest) -> Option<CdnSettings> {
        let AdminAction::SetCdn { cdn } = &request.action else {
            panic!("not a CDN change: {:?}", request.action);
        };
        cdn.clone()
    }

    fn root_step(step: &str) -> AdminDone {
        AdminDone::SettingsChanged(Some(step.to_owned()))
    }

    #[test]
    fn test_the_page_shows_the_servers_current_values() {
        let fixture = on_settings(Some(cdn()));
        let admin = &fixture.admin;
        let settings = &admin.settings;

        assert_eq!(admin.title(), "Admin · Server Settings");
        assert_eq!(settings.sni(), "www.example.com");
        assert!(settings.is_cdn_on());
        assert_eq!(settings.cdn_summary(), "cdn.example.com");
        assert_eq!(settings.cdn_detail(), "Port 2053 · edge 198.51.100.7");
        assert_eq!(settings.cdn_set_label(), "Change…");
        assert_eq!(settings.sni_impact(), IMPACT_CDN);
        assert!(admin.can_change_settings());
    }

    #[test]
    fn test_a_page_with_the_cdn_off_says_so() {
        let fixture = on_settings(None);
        let settings = &fixture.admin.settings;

        assert!(!settings.is_cdn_on());
        assert_eq!(settings.cdn_summary(), "Off");
        assert_eq!(settings.cdn_detail(), "");
        assert_eq!(settings.cdn_set_label(), "Turn On…");
        assert_eq!(settings.sni_impact(), IMPACT_NO_CDN);
    }

    #[test]
    fn test_a_read_after_the_servers_unlock_window_locks_admin() {
        let mut fixture = on_settings(None);
        let admin = &mut fixture.admin;
        assert_eq!(admin.refresh(), Some(AdminRead::Settings));
        assert!(admin.begin_load_settings());

        admin.finish_load_settings(Err(CallFailure::Refused(Error::Server(
            ApiError::AdminOnly,
        ))));

        assert_eq!(admin.settings.error(), Some(strings::ADMIN_LOCKED_EXPIRED));
        assert!(!admin.is_unlocked());
        assert_eq!(admin.section(), Section::Unlock);
    }

    #[test]
    fn test_the_sni_is_checked_then_signed_and_read_again() {
        let mut fixture = on_settings(None);
        let admin = &mut fixture.admin;
        admin.open_sni();
        let form = admin.settings.sni_form.as_mut().unwrap();
        assert_eq!(form.now(), "Now www.example.com.");

        form.set_input("www.example.com");
        assert_eq!(
            form.input_error(),
            Some("The server uses this SNI already.")
        );
        form.set_input("not a domain");
        assert_eq!(form.input_error(), Some(DOMAIN_INVALID));
        assert!(!form.can_save());
        form.set_input(" WWW.Example.org. ");
        assert_eq!(form.input_error(), None);
        assert_eq!(form.sni().unwrap().as_str(), "www.example.org");

        let request = admin.begin_change_sni().unwrap();
        assert!(admin.settings.sni_form.as_ref().unwrap().is_busy());
        assert_eq!(
            request.action,
            AdminAction::SetRealitySni {
                sni: "www.example.org".parse().unwrap()
            }
        );
        admin.finish_settings_change(&Ok(AdminDone::SettingsChanged(None)));

        assert_eq!(admin.settings.sni_form, None, "the dialog closes");
        assert_eq!(
            admin.settings.notice(),
            Some("Changed the SNI to www.example.org")
        );
        assert_eq!(admin.settings.root_step(), None);
        assert_eq!(admin.take_reads(), vec![AdminRead::Settings]);
    }

    #[test]
    fn test_turning_the_cdn_on_shows_the_root_step() {
        let mut fixture = on_settings(None);
        let admin = &mut fixture.admin;
        admin.open_cdn();
        let form = admin.settings.cdn_form.as_mut().unwrap();
        assert!(form.is_new());
        assert_eq!(form.title(), "Turn On the CDN Fallback");
        assert!(form.can_pick_port());
        form.set_domain("cdn.example.com");
        form.set_port(8443);

        let request = admin.begin_set_cdn().unwrap();
        let sent = sent_cdn(&request).unwrap();
        assert_eq!(sent.domain.as_str(), "cdn.example.com");
        assert_eq!(sent.origin_port.get(), 8443);
        assert_eq!(sent.edge, None);
        admin.finish_settings_change(&Ok(root_step(CDN_ON_STEP)));

        assert_eq!(
            admin.settings.notice(),
            Some("Turned on the CDN fallback at cdn.example.com")
        );
        assert_eq!(admin.settings.root_step(), Some(CDN_ON_STEP));
        admin.settings.dismiss_root_step();
        assert_eq!(admin.settings.root_step(), None);
    }

    #[test]
    fn test_leaving_the_page_drops_the_root_step() {
        let mut fixture = on_settings(None);
        let admin = &mut fixture.admin;
        admin.open_cdn();
        admin
            .settings
            .cdn_form
            .as_mut()
            .unwrap()
            .set_domain("cdn.example.com");
        admin.begin_set_cdn().unwrap();
        admin.finish_settings_change(&Ok(root_step(CDN_ON_STEP)));
        assert!(admin.settings.root_step().is_some());

        assert!(admin.back());
        admin.open_section(Section::Settings);

        assert_eq!(admin.settings.root_step(), None);
        assert_eq!(admin.settings.notice(), None);
    }

    #[test]
    fn test_a_running_cdn_keeps_its_port_and_an_unchanged_form_sends_nothing() {
        let mut fixture = on_settings(Some(cdn()));
        let admin = &mut fixture.admin;
        admin.open_cdn();
        let form = admin.settings.cdn_form.as_mut().unwrap();

        assert_eq!(form.title(), "Change the CDN Fallback");
        assert!(form.is_port_locked());
        assert!(!form.can_pick_port());
        form.set_port(8443);
        assert_eq!(form.port(), 2053);
        assert!(!form.can_save(), "nothing changed");
        assert_eq!(admin.begin_set_cdn(), None);

        let form = admin.settings.cdn_form.as_mut().unwrap();
        form.set_edge("1.2.3");
        assert_eq!(
            form.edge_error(),
            Some("Enter an IPv4 address or a domain name.")
        );
        assert!(!form.can_save());
        form.set_edge("edge.example.net");
        assert_eq!(form.edge_error(), None);
        assert!(form.can_save());
        let request = admin.begin_set_cdn().unwrap();
        admin.finish_settings_change(&Ok(AdminDone::SettingsChanged(None)));
        assert_eq!(
            sent_cdn(&request).unwrap().edge.unwrap().to_string(),
            "edge.example.net"
        );
        assert_eq!(
            admin.settings.notice(),
            Some("Changed the CDN fallback to cdn.example.com")
        );
        assert_eq!(
            admin.settings.root_step(),
            None,
            "no step while it stays on"
        );
    }

    #[test]
    fn test_turning_the_cdn_off_asks_first_and_sends_no_settings() {
        let mut fixture = on_settings(Some(cdn()));
        let admin = &mut fixture.admin;
        admin.ask_turn_off_cdn();
        assert!(admin.settings.is_turning_off());

        let request = admin.begin_turn_off_cdn().unwrap();

        assert!(!admin.settings.is_turning_off());
        assert_eq!(sent_cdn(&request), None);
        admin.finish_settings_change(&Ok(root_step("sudo systemctl disable")));
        assert_eq!(admin.settings.notice(), Some("Turned off the CDN fallback"));
        assert_eq!(admin.settings.root_step(), Some("sudo systemctl disable"));
    }

    #[test]
    fn test_a_refused_change_shows_on_its_form() {
        let mut fixture = on_settings(Some(cdn()));
        let admin = &mut fixture.admin;
        admin.open_cdn();
        admin
            .settings
            .cdn_form
            .as_mut()
            .unwrap()
            .set_domain("cdn2.example.com");
        admin.begin_set_cdn().unwrap();

        admin.finish_settings_change(&refused(ApiError::Invalid {
            message: "turn it off first".to_owned(),
        }));

        let form = admin.settings.cdn_form.as_ref().unwrap();
        assert!(form.error().unwrap().contains("turn it off first"));
        assert!(!form.is_busy());
        assert_eq!(admin.settings.notice(), None);
        assert!(admin.can_change_settings());
    }

    #[test]
    fn test_domain_names_and_edges_follow_the_agents_rules() {
        let domain_ok = |input: &str| parse_domain(input).map(|name| name.to_string());
        assert_eq!(
            domain_ok(" WWW.example.org. ").as_deref(),
            Some("www.example.org")
        );
        for bad in [
            "",
            "-bad.example.com",
            "bad..example.com",
            "under_score.example.com",
            "example.123",
            "b\u{fc}cher.example",
        ] {
            assert_eq!(domain_ok(bad), None, "{bad}");
        }
        assert_eq!(domain_ok(&format!("{}.com", "a".repeat(64))), None);

        let mut form = CdnForm::new(None);
        for (edge, valid) in [
            ("104.16.0.1", true),
            ("104.16.0", false),
            ("104.016.0.1", false),
            ("edge.example.net", true),
        ] {
            form.set_edge(edge);
            assert_eq!(form.edge_error().is_none(), valid, "{edge}");
        }
    }
}

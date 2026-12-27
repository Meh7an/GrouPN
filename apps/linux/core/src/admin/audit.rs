//! The audit log's wording (design/screens/ScreenAdmin.dc.html): every admin change, who signed
//! it, and the result, newest first.

use shared::{
    AdminAction, AdminKeyRef, AuditOutcome, LoggedEntry, NewerOutcome, Overlay, PhoneApp,
    Timestamp, api::ApiError,
};

use crate::strings;

/// The device's clock and calendar as admin mode reads them. The app formats with GLib in this
/// device's time zone and locale; tests use fixed values.
pub trait AdminClock {
    fn now(&self) -> Timestamp;

    /// Calendar days from `at` to today in this device's time zone: 0 today, 1 yesterday.
    fn days_ago(&self, at: Timestamp) -> i64;

    /// The clock time, "10:42", in the locale.
    fn time(&self, at: Timestamp) -> String;

    /// The date and time, for lines older than yesterday.
    fn date_time(&self, at: Timestamp) -> String;
}

/// One line of the audit log as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    /// "Revoked laptop-02", or "Unlock refused" for a refused action.
    pub title: String,
    /// "Today 10:42 · signed by you@laptop-07 · done".
    pub detail: String,
    /// Refused lines carry an icon besides their word.
    pub refused: bool,
}

impl AuditRow {
    /// The line of `entry`, its addresses in the hub's `overlay`. One a newer hub wrote says so and
    /// keeps what can be read of it.
    pub fn from_entry(entry: &LoggedEntry, overlay: Overlay, clock: &dyn AdminClock) -> Self {
        match entry {
            LoggedEntry::Known(entry) => {
                let describe = |done| describe(&entry.action, overlay, done);
                let (title, reason) = match &entry.outcome {
                    AuditOutcome::Done => (describe(true), None),
                    AuditOutcome::Refused { reason } => {
                        let title = strings::audit_refused(&describe(false));
                        (title, Some(refusal(reason)))
                    }
                };
                Self::new(title, entry.at, entry.signer.as_ref(), reason, clock)
            }
            LoggedEntry::Newer(entry) => {
                let reason = match entry.outcome {
                    NewerOutcome::Done => None,
                    NewerOutcome::Refused => Some(strings::AUDIT_REASON_OTHER),
                };
                let title = strings::AUDIT_UNKNOWN_ACTION.to_owned();
                Self::new(title, entry.at, entry.signer.as_ref(), reason, clock)
            }
        }
    }

    /// A line with `title`, refused when there is a `reason`.
    fn new(
        title: String,
        at: Timestamp,
        signer: Option<&AdminKeyRef>,
        reason: Option<&str>,
        clock: &dyn AdminClock,
    ) -> Self {
        let mut parts = vec![when(at, clock)];
        if let Some(signer) = signer {
            let name = if signer.comment.is_empty() {
                signer.fingerprint.to_string()
            } else {
                signer.comment.clone()
            };
            parts.push(strings::audit_signed_by(&name));
        }
        if let Some(reason) = reason {
            parts.push(reason.to_owned());
        }
        parts.push(
            if reason.is_some() {
                strings::AUDIT_OUTCOME_REFUSED
            } else {
                strings::AUDIT_OUTCOME_DONE
            }
            .to_owned(),
        );
        Self {
            title,
            detail: parts.join(" · "),
            refused: reason.is_some(),
        }
    }

    pub fn accessible_name(&self) -> String {
        format!("{}. {}", self.title, self.detail)
    }
}

/// "Today 10:42", "Yesterday 18:02", then the date and time.
pub fn when(at: Timestamp, clock: &dyn AdminClock) -> String {
    match clock.days_ago(at) {
        0 => strings::audit_today(&clock.time(at)),
        1 => strings::audit_yesterday(&clock.time(at)),
        _ => clock.date_time(at),
    }
}

/// "Revoked laptop-02" when `done`, else "Revoke laptop-02". A move names only the new
/// address, in the hub's `overlay`: the log does not keep the old one.
pub fn describe(action: &AdminAction, overlay: Overlay, done: bool) -> String {
    let pick = |done_text: String, asked_text: String| if done { done_text } else { asked_text };
    match action {
        AdminAction::Unlock => if done {
            strings::AUDIT_UNLOCKED
        } else {
            strings::AUDIT_UNLOCK
        }
        .to_owned(),
        AdminAction::AddPeer { peer } => {
            let (name, address) = (peer.name().as_str(), peer.address(overlay).to_string());
            pick(
                strings::audit_added(name, &address),
                strings::audit_add(name, &address),
            )
        }
        AdminAction::RevokePeer { name } => pick(
            strings::audit_revoked(name.as_str()),
            strings::audit_revoke(name.as_str()),
        ),
        AdminAction::ReaddressPeer { name, host } => {
            let address = host.address(overlay).to_string();
            pick(
                strings::audit_moved(name.as_str(), &address),
                strings::audit_move(name.as_str(), &address),
            )
        }
        AdminAction::ExportBundle { name } => pick(
            strings::audit_exported(name.as_str()),
            strings::audit_export(name.as_str()),
        ),
        AdminAction::SetPeerServices { name, .. } => pick(
            strings::audit_services_changed(name.as_str()),
            strings::audit_services_change(name.as_str()),
        ),
        AdminAction::SetPeerNames { name, .. } => pick(
            strings::audit_names_changed(name.as_str()),
            strings::audit_names_change(name.as_str()),
        ),
        AdminAction::SetPhoneApp { name, app } => {
            let app = match app {
                PhoneApp::Groupn => strings::AUDIT_APP_GROUPN,
                PhoneApp::SingBox => strings::AUDIT_APP_SING_BOX,
            };
            pick(
                strings::audit_app_switched(name.as_str(), app),
                strings::audit_app_switch(name.as_str(), app),
            )
        }
        AdminAction::SetRealitySni { sni } => pick(
            strings::audit_sni_changed(sni.as_str()),
            strings::audit_sni_change(sni.as_str()),
        ),
        AdminAction::SetCdn { cdn: Some(_) } => strings::AUDIT_CDN_CHANGED.to_owned(),
        AdminAction::SetCdn { cdn: None } => if done {
            strings::AUDIT_CDN_REMOVED
        } else {
            strings::AUDIT_CDN_REMOVE
        }
        .to_owned(),
    }
}

/// Why the server refused an action, in a few words.
pub fn refusal(reason: &ApiError) -> &'static str {
    match reason {
        ApiError::KeyNotAdmin => strings::AUDIT_REASON_KEY_NOT_ADMIN,
        ApiError::SignatureInvalid => strings::AUDIT_REASON_SIGNATURE,
        ApiError::ChallengeExpired => strings::AUDIT_REASON_EXPIRED,
        ApiError::ChallengeUsed => strings::AUDIT_REASON_USED,
        ApiError::ChallengeUnknown => strings::AUDIT_REASON_UNKNOWN_CHALLENGE,
        ApiError::NameTaken { .. } => strings::AUDIT_REASON_NAME_TAKEN,
        ApiError::AddressTaken { .. } => strings::AUDIT_REASON_ADDRESS_TAKEN,
        ApiError::PeerNotFound { .. } => strings::AUDIT_REASON_PEER_NOT_FOUND,
        ApiError::PoolFull => strings::AUDIT_REASON_POOL_FULL,
        ApiError::Invalid { .. } => strings::AUDIT_REASON_INVALID,
        ApiError::Internal => strings::AUDIT_REASON_SERVER_FAILURE,
        ApiError::NotAPeer | ApiError::AdminOnly => strings::AUDIT_REASON_OTHER,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{cell::Cell, rc::Rc};

    use shared::{AdminKeyAlgorithm, AuditEntry, HostNumber, NewerEntry};

    use super::*;

    /// 2026-12-07 10:00 UTC; days count in UTC.
    pub(crate) const NOW: i64 = 1_796_637_600;
    const DAY: i64 = 86_400;

    /// A clock the tests move by hand.
    #[derive(Debug, Clone, Default)]
    pub(crate) struct MovableClock(pub(crate) Rc<Cell<i64>>);

    impl MovableClock {
        pub(crate) fn new() -> Self {
            Self(Rc::new(Cell::new(NOW)))
        }

        pub(crate) fn advance(&self, seconds: i64) {
            self.0.set(self.0.get() + seconds);
        }
    }

    impl AdminClock for MovableClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_unix_seconds(self.0.get())
        }

        fn days_ago(&self, at: Timestamp) -> i64 {
            self.0.get().div_euclid(DAY) - at.unix_seconds().div_euclid(DAY)
        }

        fn time(&self, at: Timestamp) -> String {
            let seconds = at.unix_seconds().rem_euclid(DAY);
            format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
        }

        fn date_time(&self, _at: Timestamp) -> String {
            "12/1/26, 09:00".to_owned()
        }
    }

    #[test]
    fn test_audit_lines_read_as_the_design_shows_them() {
        let clock = MovableClock::new();
        let revoked = AuditEntry {
            at: Timestamp::from_unix_seconds(NOW - 600),
            action: AdminAction::RevokePeer {
                name: "laptop-02".parse().unwrap(),
            },
            signer: Some(AdminKeyRef {
                fingerprint: format!("SHA256:{}8", "/".repeat(42)).parse().unwrap(),
                algorithm: AdminKeyAlgorithm::Ed25519,
                comment: "you@laptop-07".to_owned(),
            }),
            outcome: AuditOutcome::Done,
        };
        let revoked = LoggedEntry::Known(revoked);
        let row = AuditRow::from_entry(&revoked, Overlay::DEFAULT, &clock);
        assert_eq!(row.title, "Revoked laptop-02");
        assert_eq!(row.detail, "Today 09:50 · signed by you@laptop-07 · done");
        assert!(!row.refused);

        let refused = AuditEntry {
            at: Timestamp::from_unix_seconds(NOW - DAY),
            action: AdminAction::Unlock,
            signer: None,
            outcome: AuditOutcome::Refused {
                reason: ApiError::KeyNotAdmin,
            },
        };
        let refused = LoggedEntry::Known(refused);
        let row = AuditRow::from_entry(&refused, Overlay::DEFAULT, &clock);
        assert_eq!(row.title, "Unlock refused");
        assert_eq!(
            row.detail,
            "Yesterday 10:00 · key not on the admin list · refused"
        );
        assert!(row.refused);
        assert_eq!(
            row.accessible_name(),
            "Unlock refused. Yesterday 10:00 · key not on the admin list · refused"
        );

        let moved = AdminAction::ReaddressPeer {
            name: "nas-04".parse().unwrap(),
            host: HostNumber::new(24).unwrap(),
        };
        assert_eq!(
            describe(&moved, Overlay::DEFAULT, true),
            "Moved nas-04 to 10.66.0.24"
        );
        assert_eq!(
            describe(&moved, Overlay::DEFAULT, false),
            "Move nas-04 to 10.66.0.24"
        );
        assert_eq!(
            describe(&moved, "10.67.0.0/24".parse().unwrap(), true),
            "Moved nas-04 to 10.67.0.24"
        );
        let switched = AdminAction::SetPhoneApp {
            name: "phone-03".parse().unwrap(),
            app: PhoneApp::Groupn,
        };
        assert_eq!(
            describe(&switched, Overlay::DEFAULT, true),
            "Switched phone-03 to GrouPN"
        );
        let back = AdminAction::SetPhoneApp {
            name: "phone-03".parse().unwrap(),
            app: PhoneApp::SingBox,
        };
        assert_eq!(
            describe(&back, Overlay::DEFAULT, false),
            "Switch phone-03 to the sing-box app"
        );
        let named = AdminAction::SetPeerNames {
            name: "nas-04".parse().unwrap(),
            names: vec!["bank".parse().unwrap()],
        };
        assert_eq!(
            describe(&named, Overlay::DEFAULT, true),
            "Changed the names of nas-04"
        );
        let newer = LoggedEntry::Newer(NewerEntry {
            at: Timestamp::from_unix_seconds(NOW - 600),
            signer: None,
            outcome: NewerOutcome::Refused,
        });
        let row = AuditRow::from_entry(&newer, Overlay::DEFAULT, &clock);
        assert_eq!(row.title, "An admin change this app doesn't know");
        assert_eq!(row.detail, "Today 09:50 · refused by the server · refused");
        assert!(row.refused);
        assert_eq!(
            when(Timestamp::from_unix_seconds(NOW - 3 * DAY), &clock),
            "12/1/26, 09:00"
        );
    }
}

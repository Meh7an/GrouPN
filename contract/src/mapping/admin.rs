//! Admin actions, challenges, outcomes, the audit log and the server settings.

use shared::{
    AdminAction, AdminKeyAlgorithm, AdminKeyRef, AdminOutcome, AuditEntry, AuditOutcome,
    CdnSettings, ClientProfile, LoggedEntry, NewerEntry, NewerOutcome, Overlay, PhoneApp,
    api::{
        AdminChallenge, AdminChallengeRequest, AdminSettings, ApiError, AuditLog, SignedAdminAction,
    },
};

use super::{
    EnumField, InOverlay, convert, convert_all, convert_optional, encode_all, number, parse,
    parse_all, required, required_timestamp, timestamp,
};
use crate::{
    MappingError,
    v1::{self, admin_action, admin_outcome, audit_outcome},
};

enum_mapping!(AdminKeyAlgorithm <=> AdminKeyAlgorithm {
    Ed25519 <=> Ed25519,
    SkEd25519 <=> SkEd25519,
});

impl From<CdnSettings> for v1::CdnSettings {
    fn from(cdn: CdnSettings) -> Self {
        Self {
            domain: cdn.domain.to_string(),
            origin_port: u32::from(cdn.origin_port.get()),
            edge: cdn.edge.map(|edge| edge.to_string()),
        }
    }
}

impl TryFrom<v1::CdnSettings> for CdnSettings {
    type Error = MappingError;

    fn try_from(cdn: v1::CdnSettings) -> Result<Self, Self::Error> {
        const PORT: &str = "CdnSettings.origin_port";
        let origin_port =
            shared::CdnPort::new(number(cdn.origin_port, PORT)?).map_err(|source| {
                MappingError::Invalid {
                    field: PORT,
                    source,
                }
            })?;
        Ok(Self {
            domain: parse(&cdn.domain, "CdnSettings.domain")?,
            origin_port,
            edge: cdn
                .edge
                .map(|edge| parse(&edge, "CdnSettings.edge"))
                .transpose()?,
        })
    }
}

impl From<InOverlay<AdminAction>> for v1::AdminAction {
    fn from(action: InOverlay<AdminAction>) -> Self {
        use admin_action::{
            Action, AddPeer, ExportBundle, ReaddressPeer, RevokePeer, SetCdn, SetPeerNames,
            SetPeerServices, SetPhoneApp, SetRealitySni, Unlock,
        };

        let overlay = action.overlay;
        let action = match action.value {
            AdminAction::Unlock => Action::Unlock(Unlock {}),
            AdminAction::AddPeer { peer } => Action::AddPeer(AddPeer {
                peer: Some(InOverlay::new(peer, overlay).into()),
            }),
            AdminAction::RevokePeer { name } => Action::RevokePeer(RevokePeer {
                name: name.to_string(),
            }),
            AdminAction::ReaddressPeer { name, host } => Action::ReaddressPeer(ReaddressPeer {
                name: name.to_string(),
                host: Some(InOverlay::new(host, overlay).into()),
            }),
            AdminAction::ExportBundle { name } => Action::ExportBundle(ExportBundle {
                name: name.to_string(),
            }),
            AdminAction::SetPeerServices { name, services } => {
                Action::SetPeerServices(SetPeerServices {
                    name: name.to_string(),
                    services: encode_all(services),
                })
            }
            AdminAction::SetRealitySni { sni } => Action::SetRealitySni(SetRealitySni {
                sni: sni.to_string(),
            }),
            AdminAction::SetCdn { cdn } => Action::SetCdn(SetCdn {
                cdn: cdn.map(Into::into),
            }),
            AdminAction::SetPhoneApp { name, app } => Action::SetPhoneApp(SetPhoneApp {
                name: name.to_string(),
                groupn_app: app == PhoneApp::Groupn,
            }),
            AdminAction::SetPeerNames { name, names } => Action::SetPeerNames(SetPeerNames {
                name: name.to_string(),
                names: names.iter().map(ToString::to_string).collect(),
            }),
        };
        Self {
            action: Some(action),
        }
    }
}

impl TryFrom<v1::AdminAction> for AdminAction {
    type Error = MappingError;

    fn try_from(action: v1::AdminAction) -> Result<Self, Self::Error> {
        use admin_action::Action;

        const NAME: &str = "AdminAction.name";
        Ok(match required(action.action, "AdminAction.action")? {
            Action::Unlock(_) => Self::Unlock,
            Action::AddPeer(add) => Self::AddPeer {
                peer: convert(add.peer, "AdminAction.AddPeer.peer")?,
            },
            Action::RevokePeer(revoke) => Self::RevokePeer {
                name: parse(&revoke.name, NAME)?,
            },
            Action::ReaddressPeer(readdress) => Self::ReaddressPeer {
                name: parse(&readdress.name, NAME)?,
                host: convert(readdress.host, "AdminAction.ReaddressPeer.host")?,
            },
            Action::ExportBundle(export) => Self::ExportBundle {
                name: parse(&export.name, NAME)?,
            },
            Action::SetPeerServices(set) => Self::SetPeerServices {
                name: parse(&set.name, NAME)?,
                services: convert_all(set.services)?,
            },
            Action::SetRealitySni(set) => Self::SetRealitySni {
                sni: parse(&set.sni, "AdminAction.SetRealitySni.sni")?,
            },
            Action::SetCdn(set) => Self::SetCdn {
                cdn: convert_optional(set.cdn)?,
            },
            Action::SetPhoneApp(set) => Self::SetPhoneApp {
                name: parse(&set.name, NAME)?,
                app: if set.groupn_app {
                    PhoneApp::Groupn
                } else {
                    PhoneApp::SingBox
                },
            },
            Action::SetPeerNames(set) => Self::SetPeerNames {
                name: parse(&set.name, NAME)?,
                names: parse_all(&set.names, "AdminAction.SetPeerNames.names")?,
            },
        })
    }
}

impl From<InOverlay<AdminChallengeRequest>> for v1::CreateAdminChallengeRequest {
    fn from(request: InOverlay<AdminChallengeRequest>) -> Self {
        Self {
            action: Some(request.with(request.value.action.clone()).into()),
        }
    }
}

impl TryFrom<v1::CreateAdminChallengeRequest> for AdminChallengeRequest {
    type Error = MappingError;

    fn try_from(request: v1::CreateAdminChallengeRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            action: convert(request.action, "CreateAdminChallengeRequest.action")?,
        })
    }
}

impl From<InOverlay<AdminChallenge>> for v1::AdminChallenge {
    fn from(challenge: InOverlay<AdminChallenge>) -> Self {
        let InOverlay {
            value: challenge,
            overlay,
        } = challenge;
        let action = InOverlay::new(challenge.action, overlay);
        Self {
            nonce: challenge.nonce.to_string(),
            action: Some(action.into()),
            issued_at: Some(timestamp(challenge.issued_at)),
            expires_at: Some(timestamp(challenge.expires_at)),
            message: challenge.message,
        }
    }
}

impl TryFrom<v1::AdminChallenge> for AdminChallenge {
    type Error = MappingError;

    fn try_from(challenge: v1::AdminChallenge) -> Result<Self, Self::Error> {
        if challenge.message.is_empty() {
            return Err(MappingError::Missing {
                field: "AdminChallenge.message",
            });
        }
        Ok(Self {
            nonce: parse(&challenge.nonce, "AdminChallenge.nonce")?,
            action: convert(challenge.action, "AdminChallenge.action")?,
            issued_at: required_timestamp(challenge.issued_at, "AdminChallenge.issued_at")?,
            expires_at: required_timestamp(challenge.expires_at, "AdminChallenge.expires_at")?,
            message: challenge.message,
        })
    }
}

impl From<SignedAdminAction> for v1::RunAdminActionRequest {
    fn from(signed: SignedAdminAction) -> Self {
        Self {
            nonce: signed.nonce.to_string(),
            signature: signed.signature.as_str().to_owned(),
        }
    }
}

impl TryFrom<v1::RunAdminActionRequest> for SignedAdminAction {
    type Error = MappingError;

    fn try_from(request: v1::RunAdminActionRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            nonce: parse(&request.nonce, "RunAdminActionRequest.nonce")?,
            signature: parse(&request.signature, "RunAdminActionRequest.signature")?,
        })
    }
}

/// Turns what an admin action did into its message.
///
/// The server answers an exported bundle with the peer's whole profile, private key included.
/// `export` renders it as the files the app saves (a node bundle, or a phone's sing-box
/// profiles), so no key ever appears as a typed field. A single file also fills
/// `BundleExported.file`. The other outcomes ignore `export`.
pub fn admin_outcome_to_proto(
    outcome: AdminOutcome,
    overlay: Overlay,
    export: impl FnOnce(ClientProfile) -> Vec<v1::ExportedFile>,
) -> v1::AdminOutcome {
    use admin_outcome::{
        BundleExported, Outcome, PeerAdded, PeerNamesSet, PeerReaddressed, PeerRevoked,
        PeerServicesSet, PhoneAppSet, SettingsChanged, Unlocked,
    };

    let outcome = match outcome {
        AdminOutcome::Unlocked => Outcome::Unlocked(Unlocked {}),
        AdminOutcome::PeerAdded { peer } => Outcome::PeerAdded(PeerAdded {
            peer: Some(InOverlay::new(peer, overlay).into()),
        }),
        AdminOutcome::PeerRevoked { name } => Outcome::PeerRevoked(PeerRevoked {
            name: name.to_string(),
        }),
        AdminOutcome::PeerReaddressed { lease } => Outcome::PeerReaddressed(PeerReaddressed {
            lease: Some(InOverlay::new(lease, overlay).into()),
        }),
        AdminOutcome::BundleExported { profile } => {
            let files = export(*profile);
            let file = match files.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            };
            Outcome::BundleExported(BundleExported {
                file,
                files,
                qr: None,
            })
        }
        AdminOutcome::PeerServicesSet { name } => Outcome::PeerServicesSet(PeerServicesSet {
            name: name.to_string(),
        }),
        AdminOutcome::SettingsChanged { root_step } => {
            Outcome::SettingsChanged(SettingsChanged { root_step })
        }
        AdminOutcome::PhoneAppSet { name, app } => Outcome::PhoneAppSet(PhoneAppSet {
            name: name.to_string(),
            groupn_app: app == PhoneApp::Groupn,
        }),
        AdminOutcome::PeerNamesSet { name } => Outcome::PeerNamesSet(PeerNamesSet {
            name: name.to_string(),
        }),
    };
    v1::AdminOutcome {
        outcome: Some(outcome),
    }
}

impl From<AdminKeyRef> for v1::AdminKeyRef {
    fn from(key: AdminKeyRef) -> Self {
        Self {
            fingerprint: key.fingerprint.to_string(),
            algorithm: key.algorithm.encode(),
            comment: key.comment,
        }
    }
}

impl TryFrom<v1::AdminKeyRef> for AdminKeyRef {
    type Error = MappingError;

    fn try_from(key: v1::AdminKeyRef) -> Result<Self, Self::Error> {
        Ok(Self {
            fingerprint: parse(&key.fingerprint, "AdminKeyRef.fingerprint")?,
            algorithm: AdminKeyAlgorithm::decode(key.algorithm, "AdminKeyRef.algorithm")?,
            comment: key.comment,
        })
    }
}

impl From<InOverlay<AuditOutcome>> for v1::AuditOutcome {
    fn from(outcome: InOverlay<AuditOutcome>) -> Self {
        use audit_outcome::{Refused, Result as Case};

        let overlay = outcome.overlay;
        let result = match outcome.value {
            AuditOutcome::Done => Case::Done(v1::Done {}),
            AuditOutcome::Refused { reason } => Case::Refused(Refused {
                reason: Some(InOverlay::new(reason, overlay).into()),
            }),
        };
        Self {
            result: Some(result),
        }
    }
}

impl TryFrom<v1::AuditOutcome> for AuditOutcome {
    type Error = MappingError;

    fn try_from(outcome: v1::AuditOutcome) -> Result<Self, Self::Error> {
        use audit_outcome::Result as Case;

        Ok(match required(outcome.result, "AuditOutcome.result")? {
            Case::Done(_) => Self::Done,
            Case::Refused(refused) => Self::Refused {
                reason: convert::<_, ApiError>(refused.reason, "AuditOutcome.Refused.reason")?,
            },
        })
    }
}

impl From<InOverlay<AuditEntry>> for v1::AuditEntry {
    fn from(entry: InOverlay<AuditEntry>) -> Self {
        let overlay = entry.overlay;
        let entry = entry.value;
        Self {
            at: Some(timestamp(entry.at)),
            action: Some(InOverlay::new(entry.action, overlay).into()),
            signer: entry.signer.map(Into::into),
            outcome: Some(InOverlay::new(entry.outcome, overlay).into()),
        }
    }
}

impl TryFrom<v1::AuditEntry> for AuditEntry {
    type Error = MappingError;

    fn try_from(entry: v1::AuditEntry) -> Result<Self, Self::Error> {
        Ok(Self {
            at: required_timestamp(entry.at, "AuditEntry.at")?,
            action: convert(entry.action, "AuditEntry.action")?,
            signer: convert_optional(entry.signer)?,
            outcome: convert(entry.outcome, "AuditEntry.outcome")?,
        })
    }
}

impl From<InOverlay<LoggedEntry>> for v1::AuditEntry {
    fn from(entry: InOverlay<LoggedEntry>) -> Self {
        use audit_outcome::{Refused, Result as Case};

        let overlay = entry.overlay;
        match entry.value {
            LoggedEntry::Known(entry) => InOverlay::new(entry, overlay).into(),
            LoggedEntry::Newer(entry) => Self {
                at: Some(timestamp(entry.at)),
                action: None,
                signer: entry.signer.map(Into::into),
                outcome: Some(v1::AuditOutcome {
                    result: Some(match entry.outcome {
                        NewerOutcome::Done => Case::Done(v1::Done {}),
                        NewerOutcome::Refused => Case::Refused(Refused { reason: None }),
                    }),
                }),
            },
        }
    }
}

impl TryFrom<v1::AuditEntry> for LoggedEntry {
    type Error = MappingError;

    /// An action or a reason that is unset, or that a newer agent sent and this build does not
    /// know, leaves the rest of the line.
    fn try_from(entry: v1::AuditEntry) -> Result<Self, Self::Error> {
        use audit_outcome::Result as Case;

        let action = entry.action.as_ref();
        let knows_action = action.is_some_and(|action| action.action.is_some());
        let result = entry.outcome.as_ref().and_then(|o| o.result.as_ref());
        let (outcome, knows_reason) = match required(result, "AuditOutcome.result")? {
            Case::Done(_) => (NewerOutcome::Done, true),
            Case::Refused(refused) => {
                let reason = refused.reason.as_ref();
                let known = reason.is_some_and(|reason| reason.code.is_some());
                (NewerOutcome::Refused, known)
            }
        };
        if knows_action && knows_reason {
            return Ok(Self::Known(entry.try_into()?));
        }
        Ok(Self::Newer(NewerEntry {
            at: required_timestamp(entry.at, "AuditEntry.at")?,
            signer: convert_optional(entry.signer)?,
            outcome,
        }))
    }
}

impl From<InOverlay<AuditLog>> for v1::AuditLog {
    fn from(log: InOverlay<AuditLog>) -> Self {
        let overlay = log.overlay;
        Self {
            entries: log
                .value
                .entries
                .into_iter()
                .map(|entry| InOverlay::new(entry, overlay).into())
                .collect(),
        }
    }
}

impl TryFrom<v1::AuditLog> for AuditLog {
    type Error = MappingError;

    fn try_from(log: v1::AuditLog) -> Result<Self, Self::Error> {
        Ok(Self {
            entries: convert_all(log.entries)?,
        })
    }
}

impl From<AdminSettings> for v1::ServerSettings {
    fn from(settings: AdminSettings) -> Self {
        Self {
            reality_sni: settings.reality_sni.to_string(),
            cdn: settings.cdn.map(Into::into),
        }
    }
}

impl TryFrom<v1::ServerSettings> for AdminSettings {
    type Error = MappingError;

    fn try_from(settings: v1::ServerSettings) -> Result<Self, Self::Error> {
        Ok(Self {
            reality_sni: parse(&settings.reality_sni, "ServerSettings.reality_sni")?,
            cdn: convert_optional(settings.cdn)?,
        })
    }
}

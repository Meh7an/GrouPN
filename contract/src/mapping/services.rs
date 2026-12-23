//! Announced services and this device's services.

use shared::{
    AccessLevel, LocalService, Protocol, Reachability, ServiceEntry, ServiceSpec, api::ServiceList,
};

use super::{
    EnumField, convert, convert_all, encode_all, optional_timestamp, parse, required,
    required_timestamp, service_port, timestamp,
};
use crate::{
    MappingError, ServiceLevelChange, ServiceView,
    v1::{self, reachability},
};

enum_mapping!(Protocol <=> Transport {
    Tcp <=> Tcp,
    Udp <=> Udp,
});

impl From<AccessLevel> for v1::AccessLevel {
    fn from(level: AccessLevel) -> Self {
        match level {
            AccessLevel::Lan => Self::Lan,
            AccessLevel::Internet => Self::Internet,
            AccessLevel::Full => Self::Full,
        }
    }
}

/// Unlike the other enums, `_UNSPECIFIED` is not refused: a message from an older peer has no
/// level, and that means LAN.
impl From<v1::AccessLevel> for AccessLevel {
    fn from(level: v1::AccessLevel) -> Self {
        match level {
            v1::AccessLevel::Unspecified | v1::AccessLevel::Lan => Self::Lan,
            v1::AccessLevel::Internet => Self::Internet,
            v1::AccessLevel::Full => Self::Full,
        }
    }
}

impl EnumField for AccessLevel {
    fn decode(value: i32, field: &'static str) -> Result<Self, MappingError> {
        v1::AccessLevel::try_from(value)
            .map(Self::from)
            .map_err(|_| MappingError::UnknownValue { field, value })
    }

    fn encode(self) -> i32 {
        i32::from(v1::AccessLevel::from(self))
    }
}

impl From<ServiceSpec> for v1::ServiceSpec {
    fn from(spec: ServiceSpec) -> Self {
        Self {
            name: spec.name.to_string(),
            transport: spec.protocol.encode(),
            port: u32::from(spec.port.get()),
            level: spec.level.encode(),
        }
    }
}

impl TryFrom<v1::ServiceSpec> for ServiceSpec {
    type Error = MappingError;

    fn try_from(spec: v1::ServiceSpec) -> Result<Self, Self::Error> {
        Ok(Self {
            name: parse(&spec.name, "ServiceSpec.name")?,
            protocol: Protocol::decode(spec.transport, "ServiceSpec.transport")?,
            port: service_port(spec.port, "ServiceSpec.port")?,
            level: AccessLevel::decode(spec.level, "ServiceSpec.level")?,
        })
    }
}

impl From<Reachability> for v1::Reachability {
    fn from(reachability: Reachability) -> Self {
        use reachability::{Checking, NotChecked, Reachable, State, Unreachable};

        let state = match reachability {
            Reachability::NotChecked => State::NotChecked(NotChecked {}),
            Reachability::Checking => State::Checking(Checking {}),
            Reachability::Reachable { checked_at } => State::Reachable(Reachable {
                checked_at: Some(timestamp(checked_at)),
            }),
            Reachability::Unreachable { checked_at } => State::Unreachable(Unreachable {
                checked_at: Some(timestamp(checked_at)),
            }),
        };
        Self { state: Some(state) }
    }
}

impl TryFrom<v1::Reachability> for Reachability {
    type Error = MappingError;

    fn try_from(reachability: v1::Reachability) -> Result<Self, Self::Error> {
        use reachability::State;

        const CHECKED_AT: &str = "Reachability.checked_at";
        Ok(match required(reachability.state, "Reachability.state")? {
            State::NotChecked(_) => Self::NotChecked,
            State::Checking(_) => Self::Checking,
            State::Reachable(state) => Self::Reachable {
                checked_at: required_timestamp(state.checked_at, CHECKED_AT)?,
            },
            State::Unreachable(state) => Self::Unreachable {
                checked_at: required_timestamp(state.checked_at, CHECKED_AT)?,
            },
        })
    }
}

impl From<ServiceEntry> for ServiceView {
    fn from(entry: ServiceEntry) -> Self {
        Self {
            entry,
            local_level: None,
            local_level_for_profile: false,
        }
    }
}

impl From<ServiceView> for v1::ServiceEntry {
    fn from(view: ServiceView) -> Self {
        let announced_level = view.announced_level().encode();
        let effective_level = view.effective_level().encode();
        let entry = view.entry;
        Self {
            peer: entry.peer.to_string(),
            service: Some(entry.service.into()),
            reachability: Some(entry.reachability.into()),
            announced_level,
            local_level: view.local_level.map(EnumField::encode),
            effective_level,
            local_level_for_profile: view.local_level_for_profile,
        }
    }
}

/// Reads the entry as the server announced it; the local override and the effective level are
/// read through [`ServiceView`].
impl TryFrom<v1::ServiceEntry> for ServiceEntry {
    type Error = MappingError;

    fn try_from(entry: v1::ServiceEntry) -> Result<Self, Self::Error> {
        Ok(Self {
            peer: parse(&entry.peer, "ServiceEntry.peer")?,
            service: convert(entry.service, "ServiceEntry.service")?,
            reachability: convert(entry.reachability, "ServiceEntry.reachability")?,
        })
    }
}

impl From<ServiceEntry> for v1::ServiceEntry {
    fn from(entry: ServiceEntry) -> Self {
        ServiceView::from(entry).into()
    }
}

/// The effective level is worked out from the other two, never read, so a message that gives a
/// different one cannot disagree with itself.
impl TryFrom<v1::ServiceEntry> for ServiceView {
    type Error = MappingError;

    fn try_from(entry: v1::ServiceEntry) -> Result<Self, Self::Error> {
        let local_level = entry
            .local_level
            .map(|level| AccessLevel::decode(level, "ServiceEntry.local_level"))
            .transpose()?;
        Ok(Self {
            local_level_for_profile: entry.local_level_for_profile && local_level.is_some(),
            entry: entry.try_into()?,
            local_level,
        })
    }
}

impl From<ServiceLevelChange> for v1::SetServiceLevelRequest {
    fn from(change: ServiceLevelChange) -> Self {
        Self {
            peer: change.peer.to_string(),
            transport: change.protocol.encode(),
            port: u32::from(change.port.get()),
            level: change.level.map(EnumField::encode),
            profile: change.profile,
        }
    }
}

/// An empty `profile` is read as unset, since both mean every profile.
impl TryFrom<v1::SetServiceLevelRequest> for ServiceLevelChange {
    type Error = MappingError;

    fn try_from(request: v1::SetServiceLevelRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            peer: parse(&request.peer, "SetServiceLevelRequest.peer")?,
            protocol: Protocol::decode(request.transport, "SetServiceLevelRequest.transport")?,
            port: service_port(request.port, "SetServiceLevelRequest.port")?,
            level: request
                .level
                .map(|level| AccessLevel::decode(level, "SetServiceLevelRequest.level"))
                .transpose()?,
            profile: request.profile.filter(|profile| !profile.is_empty()),
        })
    }
}

impl From<ServiceList> for v1::ServiceList {
    fn from(list: ServiceList) -> Self {
        Self {
            services: encode_all(list.services),
            as_of: None,
        }
    }
}

impl TryFrom<v1::ServiceList> for ServiceList {
    type Error = MappingError;

    fn try_from(list: v1::ServiceList) -> Result<Self, Self::Error> {
        Ok(Self {
            services: convert_all(list.services)?,
        })
    }
}

impl From<Vec<ServiceView>> for v1::ServiceList {
    fn from(services: Vec<ServiceView>) -> Self {
        service_list_to_proto(services, None)
    }
}

/// The list as `ListServices` answers it. `as_of` is the time of the sync the list was saved
/// from when it is the saved list; `None` when it was read from the server just now.
pub fn service_list_to_proto(
    services: Vec<ServiceView>,
    as_of: Option<shared::Timestamp>,
) -> v1::ServiceList {
    v1::ServiceList {
        services: encode_all(services),
        as_of: as_of.map(timestamp),
    }
}

/// When the saved list `list` was read from the server; `None` for a list that is live now.
///
/// # Errors
/// A time with a fraction of a second.
pub fn service_list_as_of(
    list: &v1::ServiceList,
) -> Result<Option<shared::Timestamp>, MappingError> {
    optional_timestamp(list.as_of, "ServiceList.as_of")
}

impl TryFrom<v1::ServiceList> for Vec<ServiceView> {
    type Error = MappingError;

    fn try_from(list: v1::ServiceList) -> Result<Self, Self::Error> {
        convert_all(list.services)
    }
}

impl From<LocalService> for v1::LocalService {
    fn from(local: LocalService) -> Self {
        Self {
            service: Some(local.service.into()),
            announced: local.announced,
        }
    }
}

impl TryFrom<v1::LocalService> for LocalService {
    type Error = MappingError;

    fn try_from(local: v1::LocalService) -> Result<Self, Self::Error> {
        Ok(Self {
            service: convert(local.service, "LocalService.service")?,
            announced: local.announced,
        })
    }
}

impl From<Vec<LocalService>> for v1::LocalServiceList {
    fn from(services: Vec<LocalService>) -> Self {
        Self {
            services: encode_all(services),
        }
    }
}

impl TryFrom<v1::LocalServiceList> for Vec<LocalService> {
    type Error = MappingError;

    fn try_from(list: v1::LocalServiceList) -> Result<Self, Self::Error> {
        convert_all(list.services)
    }
}

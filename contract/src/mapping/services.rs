//! Announced services and this device's services.

use std::num::NonZeroU16;

use shared::{LocalService, Protocol, Reachability, ServiceEntry, ServiceSpec, api::ServiceList};

use super::{
    EnumField, convert, convert_all, encode_all, number, parse, required, required_timestamp,
    timestamp,
};
use crate::{
    MappingError,
    v1::{self, reachability},
};

enum_mapping!(Protocol <=> Transport {
    Tcp <=> Tcp,
    Udp <=> Udp,
});

impl From<ServiceSpec> for v1::ServiceSpec {
    fn from(spec: ServiceSpec) -> Self {
        Self {
            name: spec.name.to_string(),
            transport: spec.protocol.encode(),
            port: u32::from(spec.port.get()),
        }
    }
}

impl TryFrom<v1::ServiceSpec> for ServiceSpec {
    type Error = MappingError;

    fn try_from(spec: v1::ServiceSpec) -> Result<Self, Self::Error> {
        const PORT: &str = "ServiceSpec.port";
        let port = NonZeroU16::new(number(spec.port, PORT)?).ok_or(MappingError::OutOfRange {
            field: PORT,
            value: 0,
        })?;
        Ok(Self {
            name: parse(&spec.name, "ServiceSpec.name")?,
            protocol: Protocol::decode(spec.transport, "ServiceSpec.transport")?,
            port,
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

impl From<ServiceEntry> for v1::ServiceEntry {
    fn from(entry: ServiceEntry) -> Self {
        Self {
            peer: entry.peer.to_string(),
            service: Some(entry.service.into()),
            reachability: Some(entry.reachability.into()),
        }
    }
}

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

impl From<ServiceList> for v1::ServiceList {
    fn from(list: ServiceList) -> Self {
        Self {
            services: encode_all(list.services),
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

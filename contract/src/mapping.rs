//! Conversions between the generated messages in [`crate::v1`] and the `shared` types.
//!
//! Toward protobuf is `From` and never fails. Back is `TryFrom`, which checks every field:
//! required messages must be set, enums must hold a known value other than `_UNSPECIFIED`,
//! times must be whole seconds, and every string goes through `shared`'s parsers.
//!
//! The plain `shared` enums also convert from the generated enum types, as prost's getters
//! (such as `profile()`) return them. A getter turns an unknown value into `_UNSPECIFIED`, so it
//! is refused either way.

use std::{net::Ipv4Addr, num::NonZeroU16, str::FromStr};

use shared::{Timestamp, ValidationError};

use crate::MappingError;

/// Maps a plain `shared` enum to its generated enum, variant for variant. Both matches are
/// exhaustive, so a new variant on either side does not compile until it is mapped.
macro_rules! enum_mapping {
    (
        $shared:ident <=> $proto:ident {
            $($variant:ident <=> $proto_variant:ident),+ $(,)?
        }
    ) => {
        impl From<$shared> for crate::v1::$proto {
            fn from(value: $shared) -> Self {
                match value {
                    $($shared::$variant => Self::$proto_variant,)+
                }
            }
        }

        impl TryFrom<crate::v1::$proto> for $shared {
            type Error = crate::MappingError;

            fn try_from(value: crate::v1::$proto) -> Result<Self, Self::Error> {
                <Self as crate::mapping::EnumField>::decode(i32::from(value), stringify!($proto))
            }
        }

        impl crate::mapping::EnumField for $shared {
            fn decode(value: i32, field: &'static str) -> Result<Self, crate::MappingError> {
                let known = crate::v1::$proto::try_from(value)
                    .map_err(|_| crate::MappingError::UnknownValue { field, value })?;
                match known {
                    crate::v1::$proto::Unspecified => {
                        Err(crate::MappingError::Unspecified { field })
                    }
                    $(crate::v1::$proto::$proto_variant => Ok($shared::$variant),)+
                }
            }

            fn encode(self) -> i32 {
                i32::from(crate::v1::$proto::from(self))
            }
        }
    };
}

mod adapters;
mod admin;
mod devices;
mod errors;
mod names;
mod peers;
mod place;
mod rules;
mod services;
mod status;

pub use admin::admin_outcome_to_proto;
pub use peers::InOverlay;
pub use rules::{rule_import_to_proto, rule_to_proto};
pub use services::{service_list_as_of, service_list_to_proto};

/// A `shared` enum that a message stores as the `i32` of its generated enum.
pub(crate) trait EnumField: Sized {
    /// Reads the field, refusing `_UNSPECIFIED` and values this build does not know.
    fn decode(value: i32, field: &'static str) -> Result<Self, MappingError>;

    /// Returns the field's value.
    fn encode(self) -> i32;
}

/// Returns a message field the contract requires.
fn required<T>(value: Option<T>, field: &'static str) -> Result<T, MappingError> {
    value.ok_or(MappingError::Missing { field })
}

/// Reads a message field the contract requires.
fn convert<P, S>(value: Option<P>, field: &'static str) -> Result<S, MappingError>
where
    S: TryFrom<P, Error = MappingError>,
{
    S::try_from(required(value, field)?)
}

/// Reads a message field that may be unset.
fn convert_optional<P, S>(value: Option<P>) -> Result<Option<S>, MappingError>
where
    S: TryFrom<P, Error = MappingError>,
{
    value.map(S::try_from).transpose()
}

/// Reads every element of a repeated message field.
fn convert_all<P, S>(values: Vec<P>) -> Result<Vec<S>, MappingError>
where
    S: TryFrom<P, Error = MappingError>,
{
    values.into_iter().map(S::try_from).collect()
}

/// Turns every element into its message.
fn encode_all<S, P>(values: Vec<S>) -> Vec<P>
where
    P: From<S>,
{
    values.into_iter().map(P::from).collect()
}

/// Reads every element of a repeated enum field.
fn decode_enums<S: EnumField>(
    values: Vec<i32>,
    field: &'static str,
) -> Result<Vec<S>, MappingError> {
    values
        .into_iter()
        .map(|value| S::decode(value, field))
        .collect()
}

/// Turns every element into its enum value.
fn encode_enums<S: EnumField>(values: Vec<S>) -> Vec<i32> {
    values.into_iter().map(S::encode).collect()
}

/// Parses a string field with `shared`'s parser.
fn parse<T>(text: &str, field: &'static str) -> Result<T, MappingError>
where
    T: FromStr<Err = ValidationError>,
{
    text.parse()
        .map_err(|source| MappingError::Invalid { field, source })
}

/// Parses every element of a repeated string field.
fn parse_all<T>(texts: &[String], field: &'static str) -> Result<Vec<T>, MappingError>
where
    T: FromStr<Err = ValidationError>,
{
    texts.iter().map(|text| parse(text, field)).collect()
}

/// Parses an IPv4 address, refused as `shared` refuses one.
fn parse_address(text: &str, field: &'static str) -> Result<Ipv4Addr, MappingError> {
    text.parse().map_err(|_| MappingError::Invalid {
        field,
        source: ValidationError::Address {
            input: text.to_owned(),
        },
    })
}

/// Narrows a number to the type its field holds.
fn number<T: TryFrom<u32>>(value: u32, field: &'static str) -> Result<T, MappingError> {
    T::try_from(value).map_err(|_| MappingError::OutOfRange {
        field,
        value: u64::from(value),
    })
}

/// Narrows a number to a service port, which is never 0.
fn service_port(value: u32, field: &'static str) -> Result<NonZeroU16, MappingError> {
    NonZeroU16::new(number(value, field)?).ok_or(MappingError::OutOfRange { field, value: 0 })
}

/// Turns a time into its message, in whole seconds, for messages built outside this crate.
pub fn timestamp_to_proto(value: Timestamp) -> prost_types::Timestamp {
    timestamp(value)
}

/// Turns a time into its message, in whole seconds.
fn timestamp(value: Timestamp) -> prost_types::Timestamp {
    prost_types::Timestamp {
        seconds: value.unix_seconds(),
        nanos: 0,
    }
}

/// Reads a time, refusing a fraction of a second.
fn read_timestamp(
    value: prost_types::Timestamp,
    field: &'static str,
) -> Result<Timestamp, MappingError> {
    if value.nanos == 0 {
        Ok(Timestamp::from_unix_seconds(value.seconds))
    } else {
        Err(MappingError::FractionalSeconds { field })
    }
}

/// Reads a time the contract requires.
fn required_timestamp(
    value: Option<prost_types::Timestamp>,
    field: &'static str,
) -> Result<Timestamp, MappingError> {
    read_timestamp(required(value, field)?, field)
}

/// Reads a time that may be unset.
fn optional_timestamp(
    value: Option<prost_types::Timestamp>,
    field: &'static str,
) -> Result<Option<Timestamp>, MappingError> {
    value.map(|value| read_timestamp(value, field)).transpose()
}

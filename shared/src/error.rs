use std::{fmt, net::Ipv4Addr};

use crate::net::Ipv4Network;

/// Names a key, ID or other encoded value that failed to parse.
///
/// Errors about secret values name the kind of value only, never the text that was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodedKind {
    WgPrivateKey,
    WgPublicKey,
    RealityPrivateKey,
    RealityPublicKey,
    ShortId,
    VlessUuid,
    TlsPrivateKey,
    Certificate,
    CdnPath,
    KeyFingerprint,
    Nonce,
    SshSignature,
}

impl fmt::Display for EncodedKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WgPrivateKey => "WireGuard private key",
            Self::WgPublicKey => "WireGuard public key",
            Self::RealityPrivateKey => "REALITY private key",
            Self::RealityPublicKey => "REALITY public key",
            Self::ShortId => "REALITY short_id",
            Self::VlessUuid => "VLESS UUID",
            Self::TlsPrivateKey => "TLS private key",
            Self::Certificate => "certificate",
            Self::CdnPath => "CDN path",
            Self::KeyFingerprint => "SSH key fingerprint",
            Self::Nonce => "nonce",
            Self::SshSignature => "SSH signature",
        })
    }
}

/// Why a DNS label (a peer name, or one part of a domain) was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelProblem {
    Empty,
    TooLong,
    Uppercase,
    BadCharacter,
    HyphenAtEdge,
}

impl fmt::Display for LabelProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "it is empty",
            Self::TooLong => "it is longer than 63 characters",
            Self::Uppercase => "it has uppercase letters",
            Self::BadCharacter => "only letters, digits and hyphens are allowed",
            Self::HyphenAtEdge => "it starts or ends with a hyphen",
        })
    }
}

/// Why a domain name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainProblem {
    Empty,
    NotAscii,
    TooLong,
    Label(LabelProblem),
    NumericLastLabel,
}

impl fmt::Display for DomainProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("it is empty"),
            Self::NotAscii => f.write_str("only ASCII is allowed (use the xn-- form)"),
            Self::TooLong => f.write_str("it is longer than 253 characters"),
            Self::Label(problem) => write!(f, "a label is not valid: {problem}"),
            Self::NumericLastLabel => f.write_str("its last label is all digits"),
        }
    }
}

/// Why a free-text value, such as a service name, was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextProblem {
    Empty,
    TooLong,
    ControlCharacter,
    EdgeWhitespace,
}

impl fmt::Display for TextProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "it is empty",
            Self::TooLong => "it is too long",
            Self::ControlCharacter => "it has a control character",
            Self::EdgeWhitespace => "it starts or ends with a space",
        })
    }
}

/// A value that failed validation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("not a valid {0}")]
    Encoding(EncodedKind),
    #[error("peer name {name:?} is not valid: {problem}")]
    PeerName { name: String, problem: LabelProblem },
    #[error("profile name {name:?} is not valid: {problem}")]
    ProfileName { name: String, problem: LabelProblem },
    #[error("slot {0} is outside 0-7")]
    Slot(u8),
    #[error("host number {0} is outside 2-254")]
    HostNumber(u8),
    #[error("{0} is not in the overlay network")]
    NotInOverlay(Ipv4Addr),
    #[error("overlay {0} is not a /24 in 10/8, 172.16/12 or 192.168/16")]
    Overlay(Ipv4Network),
    #[error("{input:?} is not a valid address")]
    Address { input: String },
    #[error("{input:?} has host bits set; the network is {network}")]
    HostBitsSet { input: String, network: Ipv4Network },
    #[error("a range of every address (/0) is not allowed")]
    ZeroPrefix,
    #[error("domain {input:?} is not valid: {problem}")]
    Domain {
        input: String,
        problem: DomainProblem,
    },
    #[error("subnet {0} overlaps the overlay network")]
    SubnetInOverlay(Ipv4Network),
    #[error("subnet {0} is listed twice")]
    DuplicateSubnet(Ipv4Network),
    #[error("a phone (app) peer cannot publish subnets")]
    SubnetsOnApp,
    #[error("port {0} is not a Cloudflare HTTPS port other than 443")]
    CdnPort(u16),
    #[error("service name is not valid: {0}")]
    ServiceName(TextProblem),
    #[error("application is not valid: {0}")]
    AppId(TextProblem),
    #[error("{input:?} is not a protocol and its ports, such as tcp/443 or udp/50000-65535")]
    Ports { input: String },
    #[error("{input:?} is not lan, internet or full")]
    AccessLevel { input: String },
    #[error("adapter is not valid: {0}")]
    AdapterId(TextProblem),
    #[error("{input:?} is not [always], [never], [adapters] or [app adapters]")]
    RuleListHeader { input: String },
    #[error("the rule is not under [always], [never], [adapters] or [app adapters]")]
    RuleOutsideList,
    #[error("{input:?} is not \"prefer NUMBER ADAPTER\" or \"never ADAPTER\"")]
    AdapterLine { input: String },
}

//! Per-application rules on Linux (M3.2): cgroups, an nftables mark, `ip rule` and a lookup of
//! the flows that still reach the TUN.
//!
//! The agent owns one top-level cgroup per rule list, `groupn-never` and `groupn-always`, and one
//! more per hub profile that an *always* rule names (v0.3 M2.2), which shares the *always* mark
//! and differs only in the rule its flows are decided by. A launcher places a process in one
//! before it execs the application, and the process keeps it for its life. An nftables rule
//! marks every packet of a cgroup, and `ip rule` routes the mark:
//! a *never* application's packets keep to the physical link and its masquerade, an *always*
//! application's go into the TUN. Where an application's flow reaches the TUN all the same (a
//! FakeIP flow of a *never* application, every flow of an *always* one), [`CgroupOwners`] names
//! its cgroup by `sock_diag`, and the router decides the flow as it decides the list's rule.
//!
//! What only computes is kept apart from what touches the system, so the tests run on every OS:
//! [`nft`] and [`policy`] render the commands, [`routing`] keeps the state behind a
//! [`CgroupFs`] and a [`Commands`] it is given, [`diag`] parses the kernel's answer and
//! [`owners`] matches flows to it. M0.3 measured each step in a lab.

mod cgroups;
mod diag;
mod nft;
mod owners;
mod policy;
mod routing;

// What the Linux platform uses; the rest is reached through these.
#[cfg(target_os = "linux")]
pub use cgroups::SysCgroups;
#[cfg(target_os = "linux")]
pub use diag::SockDiag;
#[cfg(target_os = "linux")]
pub use owners::{CgroupOwners, SharedGroups};
#[cfg(target_os = "linux")]
pub use policy::Via;
use router::AppGroup;
#[cfg(target_os = "linux")]
pub use routing::{AppRouting, Commands, SysCommands, Want};
use shared::RuleListKind;

/// What the name of every named profile's cgroup starts with.
pub const PROFILE_CGROUPS: &str = "groupn-always-";

/// How many bytes of a hub's key name its cgroup.
const NAMED_BYTES: usize = 8;

/// The top-level cgroup of a group.
pub fn cgroup_name(group: AppGroup) -> String {
    match group {
        AppGroup::Never => "groupn-never".to_owned(),
        AppGroup::Always(None) => "groupn-always".to_owned(),
        AppGroup::Always(Some(profile)) => profile.hub_key().as_bytes()[..NAMED_BYTES]
            .iter()
            .fold(PROFILE_CGROUPS.to_owned(), |name, byte| {
                format!("{name}{byte:02x}")
            }),
    }
}

/// The firewall mark of a rule list's cgroups: "grn" and a byte for the list, apart from the
/// marks WireGuard and other tools use.
pub const fn mark(list: RuleListKind) -> u32 {
    match list {
        RuleListKind::Never => 0x0067_726e,
        RuleListKind::Always => 0x0067_726f,
    }
}

/// The routing table of a rule list's mark.
pub const fn table(list: RuleListKind) -> u32 {
    match list {
        RuleListKind::Never => 4752,
        RuleListKind::Always => 4753,
    }
}

/// Both lists, in the order the ruleset names them.
pub const LISTS: [RuleListKind; 2] = [RuleListKind::Never, RuleListKind::Always];

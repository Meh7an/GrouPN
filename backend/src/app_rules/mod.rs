//! Per-application rules on Linux (M3.2): cgroups, an nftables mark, `ip rule` and a lookup of
//! the flows that still reach the TUN.
//!
//! The agent owns one top-level cgroup per rule list, `groupn-never` and `groupn-always`. A
//! launcher places a process in one before it execs the application, and the process keeps it
//! for its life. An nftables rule marks every packet of a cgroup, and `ip rule` routes the mark:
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
#[cfg(target_os = "linux")]
pub use routing::{AppRouting, SysCommands, Want};
use shared::RuleListKind;

/// The top-level cgroup of a rule list.
pub const fn cgroup_name(list: RuleListKind) -> &'static str {
    match list {
        RuleListKind::Never => "groupn-never",
        RuleListKind::Always => "groupn-always",
    }
}

/// The firewall mark of a rule list's cgroup: "grn" and a byte for the list, apart from the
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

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
//! An application with an adapter exception (v0.3 M4.1) has a cgroup of its own, whatever list it
//! is on, and its internet traffic enters the TUN too, since the router gives one application an
//! adapter. It shares the *always* mark when it has an *always* rule. Otherwise its mark leaves
//! the more specific routes alone, as the *never* mark does, and has no blackhole: with no TUN it
//! goes where it would without the exception.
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
use router::{AppGroup, Marking};
#[cfg(target_os = "linux")]
pub use routing::{AppRouting, Commands, SysCommands, Want};

/// What the name of every named profile's cgroup starts with.
pub const PROFILE_CGROUPS: &str = "groupn-always-";

/// What the name of every cgroup of one application starts with.
pub const APP_CGROUPS: &str = "groupn-app-";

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
        // An application's cgroup is the same with an *always* rule and without one, so a
        // program in it follows a change of its rule.
        AppGroup::Own { app, .. } => format!("{APP_CGROUPS}{app:016x}"),
    }
}

/// The firewall mark of a marking's cgroups: "grn" and a byte for the marking, apart from the
/// marks WireGuard and other tools use.
pub const fn mark(marking: Marking) -> u32 {
    match marking {
        Marking::Direct => 0x0067_726e,
        Marking::Tun => 0x0067_726f,
        Marking::TunWhileUp => 0x0067_7270,
    }
}

/// The routing table of a marking's mark.
pub const fn table(marking: Marking) -> u32 {
    match marking {
        Marking::Direct => 4752,
        Marking::Tun => 4753,
        Marking::TunWhileUp => 4754,
    }
}

/// Every marking, in the order the ruleset names them.
pub const MARKINGS: [Marking; 3] = [Marking::Direct, Marking::Tun, Marking::TunWhileUp];

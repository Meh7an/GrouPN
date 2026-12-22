//! Who owns a flow that reaches the TUN: the cgroup its socket was made in, mapped to the rule
//! list it stands for.
//!
//! The cgroup says which group's launch started the application, not which application it is, so
//! the owner reported for a flow is a rule of that group (the one the router handed the platform
//! in `AppMarks`). The router then decides the flow as it decides that rule, which puts it before
//! the domain and address rules exactly as a rule of any OS does.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use router::{AppGroup, FlowKey, FlowOwners};
use shared::{AppId, Protocol};

use super::diag::Socket;
use crate::batch::{Batched, Table};

/// One group's cgroup and the rule that stands for its applications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: u64,
    pub rule: AppId,
}

/// The marked groups' cgroups, as the agent made them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Groups(BTreeMap<AppGroup, Group>);

impl Groups {
    /// The cgroup of `group`, when it is marked.
    #[cfg(test)]
    pub fn get(&self, group: AppGroup) -> Option<&Group> {
        self.0.get(&group)
    }

    /// Whether no group is marked.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The rule that stands for the applications of the cgroup `id`.
    pub fn owner(&self, id: u64) -> Option<&AppId> {
        self.0
            .values()
            .find(|group| group.id == id)
            .map(|group| &group.rule)
    }
}

impl FromIterator<(AppGroup, Group)> for Groups {
    fn from_iter<I: IntoIterator<Item = (AppGroup, Group)>>(groups: I) -> Self {
        Self(groups.into_iter().collect())
    }
}

/// The groups, shared between the code that makes the cgroups and the lookups.
#[derive(Debug, Default)]
pub struct SharedGroups(Mutex<Groups>);

impl SharedGroups {
    pub fn get(&self) -> Groups {
        lock(&self.0).clone()
    }

    pub fn replace(&self, groups: Groups) {
        *lock(&self.0) = groups;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The cgroup of the socket behind `flow`.
///
/// A flow reaches the TUN in one of two ways. Its socket's local address is the TUN's when
/// the socket's route led into the TUN. A marked *always* packet is routed into the TUN after
/// its socket chose a physical source address, and the masquerade then rewrote it, so the
/// socket's local address is another one with the same port. The remote address is the flow's
/// either way. A match with the TUN's address wins; a flow that two cgroups' sockets match
/// equally is ambiguous and has no owner.
fn cgroup_of(sockets: &[Socket], flow: &FlowKey) -> Option<u64> {
    /// How well sockets match: the remote address equal, then the local one equal; and the
    /// cgroups of all the sockets that match that well.
    type Best = ((bool, bool), Vec<Option<u64>>);
    let mut best: Option<Best> = None;
    for socket in sockets {
        if socket.closed || socket.local.port() != flow.local.port() {
            continue;
        }
        let connected = socket.remote == flow.remote;
        let wildcard = flow.protocol == Protocol::Udp
            && socket.remote.ip().is_unspecified()
            && socket.remote.port() == 0;
        if !connected && !wildcard {
            continue;
        }
        let local = socket.local.ip() == flow.local.ip() || socket.local.ip().is_unspecified();
        let rank = (connected, local);
        match &mut best {
            Some((held, _)) if rank < *held => {}
            Some((held, cgroups)) if rank == *held => cgroups.push(socket.cgroup),
            _ => best = Some((rank, vec![socket.cgroup])),
        }
    }
    let (_, cgroups) = best?;
    let first = *cgroups.first()?;
    if cgroups.iter().all(|&cgroup| cgroup == first) {
        first
    } else {
        None
    }
}

/// Finds the owner of a flow by its socket's cgroup, for [`router::Platform::owners`]. The flows
/// that ask at the same moment share one read of the kernel's table.
#[derive(Debug)]
pub struct CgroupOwners<T: Table<Row = Socket>> {
    groups: Arc<SharedGroups>,
    table: Batched<T>,
}

impl<T: Table<Row = Socket>> CgroupOwners<T> {
    pub fn new(table: T, groups: Arc<SharedGroups>) -> Self {
        Self {
            groups,
            table: Batched::new(table),
        }
    }
}

impl<T: Table<Row = Socket>> FlowOwners for CgroupOwners<T> {
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
        let groups = self.groups.get();
        if groups.is_empty() {
            return vec![None; flows.len()];
        }
        let mut tables: [Option<Arc<Vec<Socket>>>; 2] = [None, None];
        flows
            .iter()
            .map(|flow| {
                let slot = &mut tables[usize::from(flow.protocol == Protocol::Udp)];
                if slot.is_none() {
                    match self.table.rows(flow.protocol) {
                        Ok(sockets) => *slot = Some(sockets),
                        Err(error) => {
                            tracing::debug!(%error, "reading the socket table failed");
                            return None;
                        }
                    }
                }
                let cgroup = cgroup_of(slot.as_deref()?, flow)?;
                groups.owner(cgroup).cloned()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io,
        net::{Ipv4Addr, SocketAddrV4},
        sync::atomic::{AtomicU32, Ordering},
    };

    use shared::{ProfileId, WgPublicKey};

    use super::*;

    const TUN: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    const PHYSICAL: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);
    const REMOTE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
    const NEVER: u64 = 100;
    const ALWAYS: u64 = 200;

    fn flow(protocol: Protocol, port: u16) -> FlowKey {
        FlowKey {
            protocol,
            local: SocketAddrV4::new(TUN, port),
            remote: REMOTE,
        }
    }

    fn socket(local: Ipv4Addr, port: u16, remote: SocketAddrV4, cgroup: Option<u64>) -> Socket {
        Socket {
            local: SocketAddrV4::new(local, port),
            remote,
            cgroup,
            closed: false,
        }
    }

    const WORK: u64 = 300;

    fn groups() -> Arc<SharedGroups> {
        let hub = ProfileId::from_hub_key(WgPublicKey::from_bytes([7; 32]));
        let groups = SharedGroups::default();
        groups.replace(
            [
                (AppGroup::Never, NEVER, "/apps/never"),
                (AppGroup::Always(None), ALWAYS, "/apps/always"),
                (AppGroup::Always(Some(hub)), WORK, "/apps/work"),
            ]
            .into_iter()
            .map(|(group, id, rule)| {
                let rule = rule.parse().unwrap();
                (group, Group { id, rule })
            })
            .collect(),
        );
        Arc::new(groups)
    }

    /// A table of fixed sockets that counts its reads.
    #[derive(Debug, Default)]
    struct Fixed {
        tcp: Vec<Socket>,
        udp: Vec<Socket>,
        reads: Arc<AtomicU32>,
        failing: bool,
    }

    impl Table for Fixed {
        type Row = Socket;

        fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            if self.failing {
                return Err(io::Error::other("refused"));
            }
            Ok(match protocol {
                Protocol::Tcp => self.tcp.clone(),
                Protocol::Udp => self.udp.clone(),
            })
        }
    }

    fn owners(table: Fixed) -> CgroupOwners<Fixed> {
        CgroupOwners::new(table, groups())
    }

    fn id(text: &str) -> Option<AppId> {
        Some(text.parse().unwrap())
    }

    #[test]
    fn test_a_flow_is_owned_by_the_rule_standing_for_its_sockets_cgroup() {
        let owners = owners(Fixed {
            tcp: vec![
                socket(TUN, 40000, REMOTE, Some(NEVER)),
                socket(TUN, 40001, REMOTE, Some(ALWAYS)),
                socket(TUN, 40002, REMOTE, Some(7)),
                socket(TUN, 40004, REMOTE, Some(WORK)),
            ],
            ..Fixed::default()
        });

        let found = owners.owners(&[
            flow(Protocol::Tcp, 40000),
            flow(Protocol::Tcp, 40001),
            flow(Protocol::Tcp, 40002),
            flow(Protocol::Tcp, 40003),
            flow(Protocol::Tcp, 40004),
        ]);

        assert_eq!(
            found,
            [
                id("/apps/never"),
                id("/apps/always"),
                None,
                None,
                id("/apps/work")
            ],
            "a cgroup that is no group's, and a flow with no socket, have no owner"
        );
    }

    #[test]
    fn test_a_flow_the_masquerade_rewrote_matches_by_port_and_remote() {
        let owners = owners(Fixed {
            tcp: vec![socket(PHYSICAL, 40000, REMOTE, Some(ALWAYS))],
            ..Fixed::default()
        });

        assert_eq!(
            owners.owner(&flow(Protocol::Tcp, 40000)),
            id("/apps/always")
        );
    }

    #[test]
    fn test_a_socket_with_the_tuns_address_wins_over_a_translated_one() {
        let owners = owners(Fixed {
            tcp: vec![
                socket(PHYSICAL, 40000, REMOTE, Some(ALWAYS)),
                socket(TUN, 40000, REMOTE, Some(NEVER)),
            ],
            ..Fixed::default()
        });

        assert_eq!(owners.owner(&flow(Protocol::Tcp, 40000)), id("/apps/never"));
    }

    #[test]
    fn test_two_sockets_of_different_cgroups_that_match_equally_have_no_owner() {
        let owners = owners(Fixed {
            tcp: vec![
                socket(PHYSICAL, 40000, REMOTE, Some(ALWAYS)),
                socket(Ipv4Addr::new(10, 0, 0, 9), 40000, REMOTE, Some(NEVER)),
            ],
            ..Fixed::default()
        });

        assert_eq!(owners.owner(&flow(Protocol::Tcp, 40000)), None);
    }

    #[test]
    fn test_other_remotes_closed_sockets_and_other_ports_do_not_match() {
        let other = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 8), 443);
        let mut closed = socket(TUN, 40000, REMOTE, Some(NEVER));
        closed.closed = true;
        let owners = owners(Fixed {
            tcp: vec![
                socket(TUN, 40000, other, Some(NEVER)),
                closed,
                socket(TUN, 40009, REMOTE, Some(NEVER)),
            ],
            ..Fixed::default()
        });

        assert_eq!(owners.owner(&flow(Protocol::Tcp, 40000)), None);
    }

    #[test]
    fn test_an_unconnected_udp_socket_matches_by_its_port_and_a_connected_one_wins() {
        let nowhere = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
        let owners = owners(Fixed {
            udp: vec![
                socket(Ipv4Addr::UNSPECIFIED, 5000, nowhere, Some(NEVER)),
                socket(TUN, 5001, nowhere, Some(NEVER)),
                socket(TUN, 5001, REMOTE, Some(ALWAYS)),
            ],
            ..Fixed::default()
        });

        assert_eq!(owners.owner(&flow(Protocol::Udp, 5000)), id("/apps/never"));
        assert_eq!(owners.owner(&flow(Protocol::Udp, 5001)), id("/apps/always"));
        assert_eq!(owners.owner(&flow(Protocol::Tcp, 5000)), None);
    }

    #[test]
    fn test_a_batch_reads_each_protocols_table_once() {
        let reads = Arc::new(AtomicU32::new(0));
        let owners = owners(Fixed {
            tcp: vec![socket(TUN, 1, REMOTE, Some(NEVER))],
            udp: vec![socket(TUN, 2, REMOTE, Some(ALWAYS))],
            reads: Arc::clone(&reads),
            failing: false,
        });
        let flows: Vec<FlowKey> = (1..=2)
            .flat_map(|port| [flow(Protocol::Tcp, port), flow(Protocol::Udp, port)])
            .collect();

        let found = owners.owners(&flows);

        assert_eq!(reads.load(Ordering::Relaxed), 2);
        assert_eq!(found, [id("/apps/never"), None, None, id("/apps/always")]);
    }

    #[test]
    fn test_no_group_means_no_read_and_no_owner() {
        let reads = Arc::new(AtomicU32::new(0));
        let owners = CgroupOwners::new(
            Fixed {
                reads: Arc::clone(&reads),
                ..Fixed::default()
            },
            Arc::default(),
        );

        assert_eq!(owners.owner(&flow(Protocol::Tcp, 1)), None);
        assert_eq!(reads.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_a_refused_read_leaves_the_flows_without_an_owner() {
        let owners = owners(Fixed {
            failing: true,
            ..Fixed::default()
        });

        assert_eq!(owners.owners(&[flow(Protocol::Tcp, 1)]), [None]);
    }

    #[test]
    fn test_groups_name_the_rule_of_a_cgroup_and_no_other() {
        let groups = groups().get();

        assert_eq!(groups.owner(NEVER), id("/apps/never").as_ref());
        assert_eq!(groups.owner(7), None);
        assert!(!groups.is_empty());
        assert!(Groups::default().is_empty());
    }
}

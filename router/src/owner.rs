//! Who owns a flow (M3.2): the application whose socket the flow came from, for the per-app
//! rules that decide before the domain and address rules.
//!
//! The router has no way to find out by itself. A platform, or the agent, supplies a
//! [`FlowOwners`], which reads the OS's socket table; a flow's owner is `None` while it is not
//! known, and such a flow gets no application rule.

use std::net::SocketAddrV4;

use shared::{AppId, Protocol};

/// A flow as its owner's socket sees it, which is what an OS table is searched by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub protocol: Protocol,
    /// The socket's own address, on the TUN's subnet.
    pub local: SocketAddrV4,
    /// The address the socket connected or sent to: a FakeIP stays one.
    pub remote: SocketAddrV4,
}

/// Finds the application that owns each of some flows.
///
/// A lookup is one read of an OS table, so it may take a moment and must not wait for anything
/// else: the router asks for each new flow once, and a flow it cannot place is routed as if it
/// had no owner. A platform answers several flows from one read when it is asked for several at
/// once.
pub trait FlowOwners: Send + Sync {
    /// Returns the owner of each flow of `flows`, in the same order: `None` for a flow whose
    /// owner was not found or has no identifier a rule can name.
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>>;

    /// Returns the owner of one flow.
    fn owner(&self, flow: &FlowKey) -> Option<AppId> {
        self.owners(std::slice::from_ref(flow)).pop().flatten()
    }
}

/// The default of a platform that cannot find owners yet: every flow's is unknown.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoOwners;

impl FlowOwners for NoOwners {
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
        vec![None; flows.len()]
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn key(port: u16) -> FlowKey {
        FlowKey {
            protocol: Protocol::Tcp,
            local: SocketAddrV4::new(Ipv4Addr::new(198, 19, 0, 1), port),
            remote: SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443),
        }
    }

    #[test]
    fn test_no_owners_knows_nobody_for_one_flow_or_many() {
        assert_eq!(NoOwners.owner(&key(40000)), None);
        assert_eq!(
            NoOwners.owners(&[key(1), key(2), key(3)]),
            [None, None, None]
        );
        assert!(NoOwners.owners(&[]).is_empty());
    }
}

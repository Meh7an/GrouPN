//! Who owns a flow (M3.2): the application whose socket the flow came from, for the per-app
//! rules that decide before the domain and address rules.
//!
//! The router has no way to find out by itself. A platform, or the agent, supplies a
//! [`FlowOwners`], which reads the OS's socket table; a flow's owner is `None` while it is not
//! known, and such a flow gets no application rule.

use std::{net::SocketAddrV4, time::Duration};

use shared::{AppId, Protocol};
use tokio::time::{Instant, sleep_until};

/// A flow as its owner's socket sees it, which is what an OS table is searched by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKey {
    pub protocol: Protocol,
    /// The socket's own address, on the TUN's subnet.
    pub local: SocketAddrV4,
    /// The address the socket connected or sent to: a FakeIP stays one.
    pub remote: SocketAddrV4,
}

/// What looking up the owner of one flow came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// The owner.
    Owned(AppId),
    /// No owner a rule can name, and asking again would not change that: the flow's socket was
    /// found, but its process cannot be named, or the socket is a closed one's remnant.
    Unowned,
    /// The flow's socket is not in the OS table: not yet, or already gone. A later read may find
    /// it, for a table that lags behind the first packet.
    Missing,
}

/// Finds the application that owns each of some flows.
///
/// A lookup is one read of an OS table, so it may take a moment and must not wait for anything
/// else: it is called from the router's own tasks. A flow it cannot place is routed as if it had
/// no owner. A platform answers several flows from one read when it is asked for several at
/// once, and the flows that ask at about the same moment from different tasks share one read.
pub trait FlowOwners: Send + Sync {
    /// Returns the owner of each flow of `flows`, in the same order: `None` for a flow whose
    /// owner was not found or has no identifier a rule can name.
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>>;

    /// Returns the owner of one flow.
    fn owner(&self, flow: &FlowKey) -> Option<AppId> {
        self.owners(std::slice::from_ref(flow)).pop().flatten()
    }

    /// Like [`owners`](Self::owners), and also says for a flow without an owner whether asking
    /// again may find one. By default no flow is [`Lookup::Missing`].
    fn lookups(&self, flows: &[FlowKey]) -> Vec<Lookup> {
        self.owners(flows)
            .into_iter()
            .map(|owner| owner.map_or(Lookup::Unowned, Lookup::Owned))
            .collect()
    }

    /// The other names of the application `owner`, which this source returned for a flow, that
    /// a rule may use instead: macOS names an application in a bundle by the bundle's path, and
    /// a rule may give its bundle id or its main executable's path. The router decides the flow
    /// by whichever of them has a rule. None by default: one name is all there is.
    fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        let _ = owner;
        Vec::new()
    }

    /// When the router asks again for a flow that was [`Lookup::Missing`], counted from its first
    /// lookup; the flow waits for each. None by default: a table that is exact at the first
    /// lookup needs no retry.
    fn retry_at(&self) -> &[Duration] {
        &[]
    }
}

/// Finds the owner of `flow` as `owners` says: asked once at once, and again at each of its
/// [`retry_at`](FlowOwners::retry_at) offsets while the flow is [`Lookup::Missing`]. Only this
/// flow waits, in a timer, never in a thread; each question is one table read, shared with the
/// flows that ask at the same moment.
pub async fn resolve(owners: &dyn FlowOwners, flow: &FlowKey) -> Option<AppId> {
    let began = Instant::now();
    let mut attempt = 0;
    loop {
        match owners.lookups(std::slice::from_ref(flow)).pop()? {
            Lookup::Owned(app) => return Some(app),
            Lookup::Unowned => return None,
            Lookup::Missing => {}
        }
        let at = *owners.retry_at().get(attempt)?;
        sleep_until(began + at).await;
        attempt += 1;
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
    use std::{net::Ipv4Addr, sync::Mutex};

    use super::*;

    const SCHEDULE: [Duration; 4] = [
        Duration::from_millis(2),
        Duration::from_millis(10),
        Duration::from_millis(50),
        Duration::from_millis(250),
    ];

    /// Answers each question with the next of `answers`, and the last one for all after, noting
    /// how long after its creation each was asked.
    struct Scripted {
        began: Instant,
        answers: Vec<Lookup>,
        asked: Mutex<Vec<Duration>>,
    }

    impl Scripted {
        fn new(answers: Vec<Lookup>) -> Self {
            Self {
                began: Instant::now(),
                answers,
                asked: Mutex::default(),
            }
        }

        fn asked(&self) -> Vec<u128> {
            let asked = self.asked.lock().unwrap();
            asked.iter().map(Duration::as_millis).collect()
        }
    }

    impl FlowOwners for Scripted {
        fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
            self.lookups(flows)
                .into_iter()
                .map(|lookup| match lookup {
                    Lookup::Owned(app) => Some(app),
                    Lookup::Unowned | Lookup::Missing => None,
                })
                .collect()
        }

        fn lookups(&self, flows: &[FlowKey]) -> Vec<Lookup> {
            let mut asked = self.asked.lock().unwrap();
            let answer = self.answers[asked.len().min(self.answers.len() - 1)].clone();
            asked.push(self.began.elapsed());
            vec![answer; flows.len()]
        }

        fn retry_at(&self) -> &[Duration] {
            &SCHEDULE
        }
    }

    fn app() -> Lookup {
        Lookup::Owned("/apps/a".parse().unwrap())
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_flow_found_at_once_is_asked_about_once() {
        let owners = Scripted::new(vec![app()]);

        let found = resolve(&owners, &key(40000)).await;

        assert_eq!(found, "/apps/a".parse().ok());
        assert_eq!(owners.asked(), [0]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_missing_flow_is_asked_again_at_2_10_50_and_250_ms_until_found() {
        let owners = Scripted::new(vec![
            Lookup::Missing,
            Lookup::Missing,
            Lookup::Missing,
            app(),
        ]);

        let found = resolve(&owners, &key(40000)).await;

        assert_eq!(found, "/apps/a".parse().ok());
        assert_eq!(owners.asked(), [0, 2, 10, 50]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_flow_never_found_is_asked_five_times_and_has_no_owner() {
        let owners = Scripted::new(vec![Lookup::Missing]);

        let found = resolve(&owners, &key(40000)).await;

        assert_eq!(found, None);
        assert_eq!(owners.asked(), [0, 2, 10, 50, 250]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_unowned_flow_is_not_asked_again() {
        let owners = Scripted::new(vec![Lookup::Unowned, app()]);

        assert_eq!(resolve(&owners, &key(40000)).await, None);
        assert_eq!(owners.asked(), [0]);
    }

    #[tokio::test(start_paused = true)]
    async fn test_owners_with_no_schedule_never_ask_again() {
        assert_eq!(resolve(&NoOwners, &key(40000)).await, None);
    }

    #[test]
    fn test_the_default_lookup_has_no_missing_flow() {
        struct One;
        impl FlowOwners for One {
            fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
                flows
                    .iter()
                    .map(|flow| (flow.local.port() == 1).then(|| "/apps/a".parse().unwrap()))
                    .collect()
            }
        }

        assert_eq!(One.lookups(&[key(1), key(2)]), [app(), Lookup::Unowned]);
        assert!(One.retry_at().is_empty());
    }

    #[test]
    fn test_an_owner_has_no_other_names_by_default() {
        assert!(NoOwners.aliases(&"/apps/a".parse().unwrap()).is_empty());
    }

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

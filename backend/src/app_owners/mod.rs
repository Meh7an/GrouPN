//! Who owns a flow on Windows and macOS (M3.2): the process whose socket the flow came from,
//! found in the OS's socket tables, and named as a rule names an application.
//!
//! Neither OS lets the agent mark an application's traffic, so the router takes everything while
//! an *always* application rule exists and asks, for each new flow, which process holds the
//! socket it came from: the TUN-side address and port of the flow are the socket's own. M0.3
//! measured both with the production router.
//!
//! Windows reads the IP Helper tables, named by the executable's DOS path: a read costs 0.04 to
//! 1.5 ms (p99 5.3), spawns nothing and holds no descriptor. It finds every short TCP flow sent
//! one at a time and every UDP flow that waits for a reply; it misses fire-and-forget UDP, and
//! 24% of short TCP flows of 16 threads, which had closed before the read.
//!
//! macOS walks the descriptors of every process (libproc, as root), named by the application's
//! bundle or the executable's path ([`bundle`]): a read costs 2.8 to 4 ms (p99 7.6), spawns
//! nothing. It finds every short TCP flow sent one at a time and 99% of the UDP flows that wait
//! for a reply, and misses fire-and-forget UDP. The process that makes a flow is not always the
//! application the person means: all WebKit applications share one networking process, so a rule
//! for one of them cannot be enforced (see `AppId::not_enforceable`).
//!
//! Both are best-effort, and the apps say so. A flow's socket is not always in the table at the
//! first packet, so the router asks again after 2, 10, 50 and 250 ms ([`RETRY_AT`]) for a flow
//! that is missing, and the flows that ask at the same moment share one read of each table
//! ([`Batched`]). A closed socket's remnant, pid 0, and any process that cannot be opened count
//! as an unknown owner, never as an error.
//!
//! What only computes is kept apart from what calls the OS, so the tests run on every OS:
//! [`table`] (Windows) and [`walk`] (macOS) read the tables' bytes, `sockets` matches a flow to a
//! socket, [`processes`] names a pid and caches the name, and `sys` and `macos::owners` hold the
//! calls.

#[cfg(any(target_os = "macos", test))]
mod bundle;
mod processes;
#[cfg(windows)]
mod sys;
#[cfg(any(windows, test))]
mod table;
#[cfg(any(target_os = "macos", test))]
mod walk;

use std::{sync::Arc, time::Duration};

use router::{FlowKey, FlowOwners, Lookup};
use shared::{AppId, Protocol};

use self::processes::Apps;
#[cfg(not(target_os = "macos"))]
use self::processes::Processes;
#[cfg(windows)]
pub use self::sys::{IpHelper, ProcessApi};
#[cfg(target_os = "macos")]
pub use self::{
    bundle::{Applications, Executables},
    processes::Processes,
    walk::{Descriptors, FDINFO_SIZE, Walk},
};
use crate::{
    batch::{Batched, Table},
    sockets::{Found, Socket, find},
};

/// When the router asks again for a flow whose socket is not in the table, after its first
/// lookup (M0.3).
pub const RETRY_AT: [Duration; 4] = [
    Duration::from_millis(2),
    Duration::from_millis(10),
    Duration::from_millis(50),
    Duration::from_millis(250),
];

/// Finds the owner of a flow by the process behind its socket, for
/// [`router::Platform::owners`].
///
/// The router asks from its own tasks, one flow at a time, so a call is on a tokio worker thread
/// for as long as it takes to wait for a table read that is in progress, read once itself if
/// none is, and open the process of each flow it finds: about a millisecond on Windows, a few
/// at worst under a burst, and never longer than one read. A macOS read walks every process and
/// takes 3 to 4 ms (p99 8), twice that for a call that waits behind one in progress. The waits
/// between retries are the router's timers, not this thread's.
#[derive(Debug)]
pub struct Owners<T: Table<Row = Socket>, P> {
    table: Batched<T>,
    apps: Apps<P>,
}

impl<T: Table<Row = Socket>, P: Processes> Owners<T, P> {
    pub fn new(table: T, processes: P) -> Self {
        Self {
            table: Batched::new(table),
            apps: Apps::new(processes),
        }
    }
}

impl<T: Table<Row = Socket>, P: Processes> FlowOwners for Owners<T, P> {
    fn owners(&self, flows: &[FlowKey]) -> Vec<Option<AppId>> {
        FlowOwners::lookups(self, flows)
            .into_iter()
            .map(|lookup| match lookup {
                Lookup::Owned(app) => Some(app),
                Lookup::Unowned | Lookup::Missing => None,
            })
            .collect()
    }

    fn lookups(&self, flows: &[FlowKey]) -> Vec<Lookup> {
        // One table per protocol, read when the first flow of that protocol needs it.
        let mut tables: [Option<Arc<Vec<Socket>>>; 2] = [None, None];
        flows
            .iter()
            .map(|flow| {
                let slot = &mut tables[usize::from(flow.protocol == Protocol::Udp)];
                if slot.is_none() {
                    match self.table.rows(flow.protocol) {
                        Ok(rows) => *slot = Some(rows),
                        Err(error) => {
                            tracing::debug!(%error, "reading the socket table failed");
                            return Lookup::Unowned;
                        }
                    }
                }
                let Some(rows) = slot else {
                    return Lookup::Unowned;
                };
                match find(rows, flow) {
                    Found::Process(pid) => {
                        self.apps.app(pid).map_or(Lookup::Unowned, Lookup::Owned)
                    }
                    Found::Unknown => Lookup::Unowned,
                    Found::Missing => Lookup::Missing,
                }
            })
            .collect()
    }

    fn aliases(&self, owner: &AppId) -> Vec<AppId> {
        self.apps.aliases(owner)
    }

    fn retry_at(&self) -> &[Duration] {
        &RETRY_AT
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io,
        net::{Ipv4Addr, SocketAddrV4},
        sync::{
            Mutex,
            atomic::{AtomicU32, Ordering},
        },
    };

    use router::resolve;

    use super::{
        table::{fixtures::*, parse_tcp, parse_udp},
        *,
    };

    const TUN: Ipv4Addr = Ipv4Addr::new(198, 19, 0, 1);
    const REMOTE: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 443);
    const FOO: &str = r"C:\Program Files\Foo\foo.exe";

    fn at(port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(TUN, port)
    }

    fn flow(protocol: Protocol, port: u16) -> FlowKey {
        FlowKey {
            protocol,
            local: at(port),
            remote: REMOTE,
        }
    }

    /// Tables as Windows writes them, which the production parsing reads, counting the reads.
    /// From the read numbered `appears` on, a TCP flow on port 40009 is in the TCP table.
    #[derive(Debug)]
    struct Windows {
        tcp: Vec<u8>,
        udp: Vec<u8>,
        appears: u32,
        reads: Arc<AtomicU32>,
        failing: bool,
    }

    impl Windows {
        fn new(
            tcp: &[(u32, SocketAddrV4, SocketAddrV4, u32)],
            udp: &[(SocketAddrV4, u32)],
        ) -> Self {
            Self {
                tcp: tcp_table(tcp),
                udp: udp_table(udp),
                appears: u32::MAX,
                reads: Arc::default(),
                failing: false,
            }
        }
    }

    impl Table for Windows {
        type Row = Socket;

        fn read(&mut self, protocol: Protocol) -> io::Result<Vec<Socket>> {
            let read = self.reads.fetch_add(1, Ordering::Relaxed) + 1;
            if self.failing {
                return Err(io::Error::other("refused"));
            }
            Ok(match protocol {
                Protocol::Tcp if read >= self.appears => {
                    parse_tcp(&tcp_table(&[(ESTABLISHED, at(40009), REMOTE, 100)]))
                }
                Protocol::Tcp => parse_tcp(&self.tcp),
                Protocol::Udp => parse_udp(&self.udp),
            })
        }
    }

    /// Processes by pid; a pid that is not in it cannot be opened.
    #[derive(Debug, Default)]
    struct Running(Mutex<HashMap<u32, String>>);

    impl Processes for Running {
        fn started(&self, pid: u32) -> Option<u64> {
            self.0.lock().unwrap().contains_key(&pid).then_some(1)
        }

        fn image(&self, pid: u32) -> Option<(u64, String)> {
            self.0
                .lock()
                .unwrap()
                .get(&pid)
                .map(|path| (1, path.clone()))
        }
    }

    fn running(processes: &[(u32, &str)]) -> Running {
        Running(Mutex::new(
            processes
                .iter()
                .map(|&(pid, path)| (pid, path.to_owned()))
                .collect(),
        ))
    }

    fn id(text: &str) -> Lookup {
        Lookup::Owned(text.parse().unwrap())
    }

    #[test]
    fn test_a_tcp_and_a_udp_flow_are_owned_by_the_executable_of_their_sockets_process() {
        let owners = Owners::new(
            Windows::new(
                &[(ESTABLISHED, at(40000), REMOTE, 100)],
                &[(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 5000), 200)],
            ),
            running(&[(100, FOO), (200, r"C:\Windows\System32\svchost.exe")]),
        );

        let found = owners.lookups(&[flow(Protocol::Tcp, 40000), flow(Protocol::Udp, 5000)]);

        assert_eq!(found, [id(FOO), id(r"C:\Windows\System32\svchost.exe")]);
        assert_eq!(
            owners.owners(&[flow(Protocol::Tcp, 40000)]),
            [Some(FOO.parse().unwrap())]
        );
    }

    #[test]
    fn test_the_owner_is_the_same_application_however_the_rule_spells_its_path() {
        let owners = Owners::new(
            Windows::new(&[(ESTABLISHED, at(40000), REMOTE, 100)], &[]),
            running(&[(100, FOO)]),
        );

        let Some(Some(owner)) = owners.owners(&[flow(Protocol::Tcp, 40000)]).pop() else {
            panic!("no owner");
        };

        let rule: AppId = "c:/program files/foo/FOO.EXE".parse().unwrap();
        assert_eq!(owner, rule);
        assert!(rule.matches(shared::AppPlatform::Windows, &owner));
    }

    #[test]
    fn test_a_socket_of_no_one_who_can_be_named_is_unowned_and_never_retried() {
        let owners = Owners::new(
            Windows::new(
                &[
                    (TIME_WAIT_STATE, at(40000), REMOTE, 100),
                    (ESTABLISHED, at(40001), REMOTE, 0),
                    (ESTABLISHED, at(40002), REMOTE, 4),
                    (ESTABLISHED, at(40003), REMOTE, 555),
                ],
                &[(at(5000), 0)],
            ),
            running(&[(100, FOO)]),
        );

        let found = owners.lookups(&[
            flow(Protocol::Tcp, 40000),
            flow(Protocol::Tcp, 40001),
            flow(Protocol::Tcp, 40002),
            flow(Protocol::Tcp, 40003),
            flow(Protocol::Udp, 5000),
        ]);

        assert_eq!(found, vec![Lookup::Unowned; 5]);
    }

    #[test]
    fn test_a_flow_with_no_socket_is_missing_so_the_router_asks_again() {
        let owners = Owners::new(Windows::new(&[], &[]), running(&[]));

        assert_eq!(
            owners.lookups(&[flow(Protocol::Tcp, 40000), flow(Protocol::Udp, 5000)]),
            [Lookup::Missing, Lookup::Missing]
        );
        assert_eq!(owners.retry_at(), &RETRY_AT);
    }

    #[test]
    fn test_flows_asked_together_share_one_read_per_protocol() {
        let table = Windows::new(&[(ESTABLISHED, at(40000), REMOTE, 100)], &[(at(5000), 100)]);
        let reads = Arc::clone(&table.reads);
        let owners = Owners::new(table, running(&[(100, FOO)]));
        let flows: Vec<FlowKey> = (0..20)
            .flat_map(|port| [flow(Protocol::Tcp, 40000 + port), flow(Protocol::Udp, 5000)])
            .collect();

        owners.lookups(&flows);

        assert_eq!(reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn test_a_refused_table_read_leaves_the_flows_unowned() {
        let mut table = Windows::new(&[], &[]);
        table.failing = true;
        let owners = Owners::new(table, running(&[]));

        assert_eq!(owners.lookups(&[flow(Protocol::Tcp, 1)]), [Lookup::Unowned]);
    }

    /// Runs the router's retry schedule on a runtime of its own.
    fn resolved(owners: &dyn FlowOwners, flow: &FlowKey) -> Option<AppId> {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(resolve(owners, flow))
    }

    #[test]
    fn test_a_socket_that_appears_late_is_found_by_the_retry_after_50_ms() {
        let mut table = Windows::new(&[], &[]);
        table.appears = 4;
        let reads = Arc::clone(&table.reads);
        let owners = Owners::new(table, running(&[(100, FOO)]));

        let found = resolved(&owners, &flow(Protocol::Tcp, 40009));

        assert_eq!(found, Some(FOO.parse().unwrap()));
        assert_eq!(
            reads.load(Ordering::Relaxed),
            4,
            "read at 0, 2, 10 and 50 ms"
        );
    }

    #[test]
    fn test_a_flow_that_never_appears_is_read_five_times_and_given_up() {
        let table = Windows::new(&[], &[]);
        let reads = Arc::clone(&table.reads);
        let owners = Owners::new(table, running(&[]));

        assert_eq!(resolved(&owners, &flow(Protocol::Tcp, 40009)), None);

        assert_eq!(reads.load(Ordering::Relaxed), 5);
    }
}

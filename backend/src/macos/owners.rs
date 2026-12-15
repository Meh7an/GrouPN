//! The macOS calls behind the per-app owner lookup (M3.2): libproc's process list, each process'
//! descriptors and start time, and its executable. Everything that only computes is in
//! `app_owners`; this only fills its buffers.
//!
//! libproc shows a process' descriptors and executable to root alone, apart from the caller's
//! own processes. The agent runs as root (the launchd daemon); run as anyone else, every flow is
//! unowned, and a warning says so once.

use std::{io, mem, ptr};

use super::sys;
use crate::app_owners::{Applications, Descriptors, Executables, FDINFO_SIZE, Owners, Walk};

/// `PROC_PIDFDSOCKETINFO`: the `struct socket_fdinfo` of a descriptor.
const PROC_PIDFDSOCKETINFO: i32 = 3;
/// Room for descriptors opened between asking how many there are and listing them.
const SLACK_DESCRIPTORS: usize = 32;
/// Room for processes started between asking how many there are and listing them.
const SLACK_PROCESSES: usize = 256;

/// The owner lookup of the macOS router: the descriptor walk and the processes' names.
pub type MacOwners = Owners<Walk<LibProc>, Applications<ProcessApi>>;

/// Makes the owner lookup, warning when this process cannot read other processes' descriptors.
pub fn owners() -> MacOwners {
    // SAFETY: geteuid has no arguments and no effects.
    if unsafe { libc::geteuid() } != 0 {
        tracing::warn!(
            "not running as root: application rules cannot see other users' processes, so \
             their flows have no owner"
        );
    }
    Owners::new(Walk::new(LibProc::default()), Applications::new(ProcessApi))
}

/// Walks the descriptors of every process.
#[derive(Debug, Default)]
pub struct LibProc {
    descriptors: Vec<libc::proc_fdinfo>,
}

impl Descriptors for LibProc {
    fn pids(&mut self) -> io::Result<Vec<u32>> {
        // SAFETY: a size query with no output buffer.
        let count = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
        let count = usize::try_from(count)
            .ok()
            .filter(|&count| count > 0)
            .ok_or_else(io::Error::last_os_error)?;
        let mut pids = vec![0_i32; count + SLACK_PROCESSES];
        let bytes = i32::try_from(pids.len() * size_of::<i32>()).map_err(io::Error::other)?;
        // SAFETY: `pids` holds `bytes` writable bytes.
        let listed = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        let listed = usize::try_from(listed)
            .ok()
            .filter(|&listed| listed > 0)
            .ok_or_else(io::Error::last_os_error)?;
        pids.truncate(listed);
        Ok(pids
            .into_iter()
            .filter_map(|pid| u32::try_from(pid).ok())
            .collect())
    }

    fn sockets(&mut self, pid: u32, visit: &mut dyn FnMut(&[u8])) {
        let Ok(pid) = i32::try_from(pid) else {
            return;
        };
        let size = size_of::<libc::proc_fdinfo>();
        // SAFETY: a size query with no output buffer.
        let bytes =
            unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
        let Some(count) = usize::try_from(bytes)
            .ok()
            .filter(|&bytes| bytes > 0)
            .map(|bytes| bytes / size + SLACK_DESCRIPTORS)
        else {
            return;
        };
        self.descriptors.clear();
        self.descriptors.resize(
            count,
            libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0,
            },
        );
        let Ok(room) = i32::try_from(count * size) else {
            return;
        };
        // SAFETY: `descriptors` holds `room` writable bytes.
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDLISTFDS,
                0,
                self.descriptors.as_mut_ptr().cast(),
                room,
            )
        };
        let listed = usize::try_from(written).map_or(0, |written| written / size);
        let mut info = [0_u8; FDINFO_SIZE];
        for descriptor in self.descriptors.iter().take(listed) {
            if i32::try_from(descriptor.proc_fdtype) != Ok(libc::PROX_FDTYPE_SOCKET) {
                continue;
            }
            // SAFETY: `info` holds FDINFO_SIZE writable bytes.
            let read = unsafe {
                libc::proc_pidfdinfo(
                    pid,
                    descriptor.proc_fd,
                    PROC_PIDFDSOCKETINFO,
                    info.as_mut_ptr().cast(),
                    FDINFO_SIZE as i32,
                )
            };
            if usize::try_from(read) == Ok(FDINFO_SIZE) {
                visit(&info);
            }
        }
    }
}

/// libproc's answers about a process: when it started, and where its executable is.
#[derive(Debug, Default)]
pub struct ProcessApi;

impl Executables for ProcessApi {
    fn started(&self, pid: u32) -> Option<u64> {
        let pid = i32::try_from(pid).ok()?;
        // SAFETY: an all-zero `proc_bsdinfo` is plain data that proc_pidinfo overwrites.
        let mut info: libc::proc_bsdinfo = unsafe { mem::zeroed() };
        let size = i32::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
        // SAFETY: `info` holds `size` writable bytes.
        let written = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        (written == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }

    fn path(&self, pid: u32) -> Option<String> {
        sys::executable(pid)?.into_os_string().into_string().ok()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        net::{TcpListener, TcpStream, UdpSocket},
        process, thread,
        time::Duration,
    };

    use router::{FlowKey, FlowOwners, Lookup};
    use shared::{AppId, AppPlatform, Protocol};

    use super::*;
    use crate::{
        app_owners::Processes,
        batch::Table,
        sockets::{Found, find},
    };

    /// How often a test reads again while another test's forked child briefly shares this
    /// process's descriptors, which makes a socket's owner ambiguous.
    const RETRIES: usize = 200;
    const RETRY_PAUSE: Duration = Duration::from_millis(5);

    fn own_pid() -> u32 {
        process::id()
    }

    fn v4(address: std::net::SocketAddr) -> std::net::SocketAddrV4 {
        let std::net::SocketAddr::V4(address) = address else {
            panic!("{address}");
        };
        address
    }

    #[test]
    fn test_this_process_is_listed_and_has_a_start_time_and_an_executable() {
        let mut walk = LibProc::default();

        let pids = walk.pids().unwrap();

        assert!(pids.contains(&own_pid()));
        assert!(pids.contains(&1), "launchd");
        let started = ProcessApi.started(own_pid()).unwrap();
        assert!(
            started > 1_000_000_000 * 1_000_000,
            "microseconds since the epoch"
        );
        assert_eq!(ProcessApi.started(own_pid()), Some(started), "stable");
        let path = ProcessApi.path(own_pid()).unwrap();
        assert!(path.starts_with('/'), "{path}");
        assert_eq!(
            Applications::new(ProcessApi).image(own_pid()),
            Some((started, path)),
            "a test binary is in no bundle"
        );
        assert_eq!(ProcessApi.started(u32::MAX), None);
        assert_eq!(ProcessApi.path(u32::MAX), None);
    }

    #[test]
    fn test_the_walk_finds_the_sockets_this_process_holds_with_the_decoded_layout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let datagrams = UdpSocket::bind("127.0.0.1:0").unwrap();
        let connected = UdpSocket::bind("127.0.0.1:0").unwrap();
        connected.connect(datagrams.local_addr().unwrap()).unwrap();
        let mut walk = Walk::new(LibProc::default());
        let flow = |protocol, local, remote| FlowKey {
            protocol,
            local: v4(local),
            remote: v4(remote),
        };
        let (client_at, server_at) = (client.local_addr().unwrap(), client.peer_addr().unwrap());
        let wanted = [
            Found::Process(own_pid()),
            Found::Process(own_pid()),
            Found::Process(own_pid()),
            Found::Process(own_pid()),
            Found::Missing,
        ];

        let mut found = Vec::new();
        for _ in 0..RETRIES {
            let tcp = walk.read(Protocol::Tcp).unwrap();
            let udp = walk.read(Protocol::Udp).unwrap();
            found = vec![
                find(&tcp, &flow(Protocol::Tcp, client_at, server_at)),
                find(
                    &tcp,
                    &flow(
                        Protocol::Tcp,
                        accepted.local_addr().unwrap(),
                        accepted.peer_addr().unwrap(),
                    ),
                ),
                // A connected UDP socket.
                find(
                    &udp,
                    &flow(
                        Protocol::Udp,
                        connected.local_addr().unwrap(),
                        datagrams.local_addr().unwrap(),
                    ),
                ),
                // A UDP socket that sent to anyone.
                find(
                    &udp,
                    &flow(
                        Protocol::Udp,
                        datagrams.local_addr().unwrap(),
                        "203.0.113.7:9".parse().unwrap(),
                    ),
                ),
                find(
                    &tcp,
                    &flow(Protocol::Tcp, client_at, "203.0.113.7:9".parse().unwrap()),
                ),
            ];
            if found == wanted {
                break;
            }
            thread::sleep(RETRY_PAUSE);
        }

        assert_eq!(found, wanted);
    }

    /// A process that runs Safari's executable, which every macOS has.
    struct RunsSafari;

    impl Executables for RunsSafari {
        fn started(&self, _: u32) -> Option<u64> {
            Some(1)
        }

        fn path(&self, _: u32) -> Option<String> {
            Some("/Applications/Safari.app/Contents/MacOS/Safari".to_owned())
        }
    }

    #[test]
    fn test_the_system_safari_is_a_bundle_with_the_id_a_rule_names() {
        let apps = Applications::new(RunsSafari);

        let (_, owner) = apps.image(1).unwrap();

        // A host whose Safari has a binary or no Info.plist (a CI runner) has no XML to read.
        if owner == "/Applications/Safari.app/Contents/MacOS/Safari" {
            return;
        }
        assert_eq!(owner, "/Applications/Safari.app");
        let owner: AppId = owner.parse().unwrap();
        let aliases = apps.aliases(&owner);
        assert_eq!(aliases[0].as_str(), "com.apple.Safari");
        assert_eq!(
            aliases[1].as_str(),
            "/Applications/Safari.app/Contents/MacOS/Safari"
        );
        assert!(owner.not_enforceable(AppPlatform::MacOs));
        assert!(aliases[0].not_enforceable(AppPlatform::MacOs));
    }

    #[test]
    fn test_the_owner_lookup_names_this_process_by_its_executable_and_has_no_other_name() {
        let datagrams = UdpSocket::bind("127.0.0.1:0").unwrap();
        let owners = owners();
        let flow = FlowKey {
            protocol: Protocol::Udp,
            local: v4(datagrams.local_addr().unwrap()),
            remote: "203.0.113.7:9".parse().unwrap(),
        };
        let missing = FlowKey {
            local: "127.0.0.1:1".parse().unwrap(),
            ..flow
        };

        let mut found = owners.lookups(&[flow, missing]);
        for _ in 0..RETRIES {
            if found[0] != Lookup::Unowned {
                break;
            }
            thread::sleep(RETRY_PAUSE);
            found = owners.lookups(&[flow, missing]);
        }

        let path = ProcessApi.path(own_pid()).unwrap();
        assert_eq!(
            found,
            [Lookup::Owned(path.parse().unwrap()), Lookup::Missing]
        );
        assert!(owners.aliases(&path.parse().unwrap()).is_empty());
        assert_eq!(Applications::new(ProcessApi).image(0), None, "the kernel");
    }
}

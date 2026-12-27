//! The peers' names for systemd-resolved (v0.3 M5.1). From version 259 on, resolved asks each
//! socket in [`HOOK_DIR`] before it asks any DNS server, and before it adds a network's search
//! domain to a bare name, so `royalmac` is answered here and no home router ever sees it. A
//! search domain on the TUN's link does not do that: resolved asks every link at once, and the
//! first answer wins (measured in the M5.1 trial).
//!
//! The protocol is Varlink, `io.systemd.Resolve.Hook`: JSON messages, each ending in a zero byte.
//! resolved first asks which names to pass on, and holds that call open for the changes. An agent
//! that dies leaves a socket nobody answers, which resolved passes over.

use std::{
    fs, io,
    net::Ipv4Addr,
    os::unix::fs::{MetadataExt, PermissionsExt, chown},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use router::PeerNaming;
use serde_json::{Value, json};
use shared::{
    encode_std_base64,
    peer_names::{NameAnswer, PEER_TTL, PEER_ZONE, PeerNames},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::watch,
    task::{JoinSet, spawn_blocking},
    time::{interval, sleep},
};
use tracing::{debug, info, warn};

/// Where resolved looks for hooks.
const HOOK_DIR: &str = "/run/systemd/resolve.hook";
const SOCKET_NAME: &str = "tech.mehran.groupn";
/// resolved's own folder, which is there while it runs and belongs to its user.
const RESOLVED_DIR: &str = "/run/systemd/resolve";
/// The first systemd whose resolved asks hooks.
const FIRST_VERSION: u32 = 259;

/// How often the socket is looked for, in case something emptied [`HOOK_DIR`].
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// How long resolved may take to come to a new hook, which it does before any DNS server.
const FIRST_CALL: Duration = Duration::from_secs(3);
/// The hook's SELinux label. Fedora's policy lets resolved connect to the sockets of a user's
/// programs and of a few system services, but not to an ordinary service's (measured on Fedora
/// 45). Only this socket gets it, and its group still decides who may connect.
const SOCKET_LABEL: &str = "system_u:system_r:unconfined_t:s0";
/// The longest message taken; resolved's own are a few hundred bytes.
const MAX_MESSAGE: usize = 64 * 1024;

const FILTER_METHOD: &str = "io.systemd.Resolve.Hook.QueryFilter";
const RESOLVE_METHOD: &str = "io.systemd.Resolve.Hook.ResolveRecord";
const TYPE_A: u16 = 1;
const TYPE_ANY: u16 = 255;
const CLASS_IN: u16 = 1;
const NO_ERROR: u8 = 0;
const NO_SUCH_NAME: u8 = 3;

/// The agent's socket for resolved. Dropping it takes the socket away.
#[derive(Debug)]
pub struct Hook {
    path: PathBuf,
    /// The group that may connect, which is resolved's.
    group: u32,
    listener: UnixListener,
    inode: u64,
    /// What the connections answer from; `None` until the agent has names.
    names: watch::Sender<Option<PeerNames>>,
    clients: JoinSet<()>,
}

/// Opens the hook where this system's resolved asks one, and says how the peers' names work. The
/// hook counts only once resolved has come to it: a security policy may keep it away, and then
/// peers' names would go to the physical network unnoticed.
pub async fn open() -> (Option<Hook>, PeerNaming) {
    let Ok(resolved) = fs::metadata(RESOLVED_DIR) else {
        info!("systemd-resolved does not run, so peers have no names here");
        return (None, PeerNaming::Unsupported);
    };
    let version = resolved_version();
    if version.is_none_or(|version| version < FIRST_VERSION) {
        info!(
            ?version,
            "systemd-resolved asks no hooks, so peers have full names only"
        );
        return (None, PeerNaming::RouterFullOnly);
    }
    match Hook::bind(Path::new(HOOK_DIR), resolved.gid()) {
        Ok(mut hook) => {
            if hook.is_asked(look_up_zone()).await {
                return (Some(hook), PeerNaming::Direct);
            }
            warn!("systemd-resolved does not come to the hook, so peers have full names only");
        }
        Err(error) => {
            warn!(%error, "systemd-resolved's hook failed, so peers have full names only");
        }
    }
    (None, PeerNaming::RouterFullOnly)
}

/// Has resolved look the zone's own name up, which takes it to every hook first.
async fn look_up_zone() {
    let lookup = spawn_blocking(|| {
        Command::new("resolvectl")
            .args(["query", "--cache=no", "--type=A", PEER_ZONE])
            .output()
    });
    // Whether the name was found does not matter, only whether the hook was asked.
    let _ = lookup.await;
}

fn resolved_version() -> Option<u32> {
    let output = Command::new("resolvectl").arg("--version").output().ok()?;
    version_in(&String::from_utf8_lossy(&output.stdout))
}

/// The version in `systemd 259 (259.5-1.fc44)`.
fn version_in(text: &str) -> Option<u32> {
    let version = text.strip_prefix("systemd ")?;
    let digits = version.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// Listens at `path` for the members of `group`, in place of what an earlier run left there.
/// Returns the socket's inode too.
fn listen(path: &Path, group: u32) -> io::Result<(UnixListener, u64)> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    // No await between the two, so the label is taken back on the thread it was set on.
    let labelled = set_socket_label(SOCKET_LABEL);
    let listener = UnixListener::bind(path);
    if labelled && !set_socket_label("\n") {
        warn!("the SELinux label for new sockets could not be taken back");
    }
    let listener = listener?;
    chown(path, None, Some(group))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
    Ok((listener, fs::metadata(path)?.ino()))
}

/// Gives the sockets this thread makes from now on the SELinux label `label`, or a service's own
/// again for a line feed. Returns `false` without SELinux, or where its policy does not have the
/// label or refuses it.
fn set_socket_label(label: &str) -> bool {
    match fs::write("/proc/thread-self/attr/sockcreate", label) {
        Ok(()) => true,
        Err(error) => {
            debug!(%error, "no SELinux label was set for the hook's socket");
            false
        }
    }
}

impl Hook {
    fn bind(dir: &Path, group: u32) -> io::Result<Self> {
        let path = dir.join(SOCKET_NAME);
        let (listener, inode) = listen(&path, group)?;
        Ok(Self {
            path,
            group,
            listener,
            inode,
            names: watch::Sender::new(None),
            clients: JoinSet::new(),
        })
    }

    /// Whether resolved comes to the hook while it does `lookup`. Its connection is kept: it has
    /// asked for the names to pass on, and is told of them once there are any.
    async fn is_asked(&mut self, lookup: impl Future<Output = ()>) -> bool {
        let done = async {
            lookup.await;
            // A connection made just before the end may still wait to be accepted.
            sleep(Duration::from_millis(100)).await;
        };
        tokio::select! {
            biased;
            accepted = self.listener.accept() => match accepted {
                Ok((stream, _)) => {
                    self.answer(stream);
                    true
                }
                Err(_) => false,
            },
            () = done => false,
            () = sleep(FIRST_CALL) => false,
        }
    }

    fn answer(&mut self, stream: UnixStream) {
        let names = self.names.subscribe();
        self.clients.spawn(serve_client(stream, names));
    }

    /// Answers resolved from `names` until its other end is dropped.
    pub async fn serve(mut self, mut names: watch::Receiver<PeerNames>) {
        let mut check = interval(CHECK_EVERY);
        loop {
            self.names
                .send_replace(Some(names.borrow_and_update().clone()));
            loop {
                tokio::select! {
                    accepted = self.listener.accept() => match accepted {
                        Ok((stream, _)) => self.answer(stream),
                        Err(error) => {
                            warn!(%error, "systemd-resolved's hook stopped");
                            return;
                        }
                    },
                    _ = check.tick() => self.come_back(),
                    Some(_) = self.clients.join_next() => {}
                    changed = names.changed() => match changed {
                        Ok(()) => break,
                        Err(_) => return,
                    },
                }
            }
        }
    }

    fn is_in_place(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|now| now.ino() == self.inode)
    }

    /// Listens anew when the socket is gone from its folder.
    fn come_back(&mut self) {
        if self.is_in_place() {
            return;
        }
        match listen(&self.path, self.group) {
            Ok((listener, inode)) => {
                info!("the hook for systemd-resolved was gone and is back");
                (self.listener, self.inode) = (listener, inode);
            }
            Err(error) => debug!(%error, "the hook for systemd-resolved is gone"),
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if self.is_in_place()
            && let Err(error) = fs::remove_file(&self.path)
        {
            debug!(%error, "removing the hook for systemd-resolved failed");
        }
    }
}

/// Answers one connection of resolved's until it ends.
async fn serve_client(stream: UnixStream, names: watch::Receiver<Option<PeerNames>>) {
    if let Err(error) = answer_calls(stream, names).await {
        debug!(%error, "a connection of systemd-resolved's ended");
    }
}

async fn answer_calls(
    mut stream: UnixStream,
    mut names: watch::Receiver<Option<PeerNames>>,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut observed = false;
    loop {
        while let Some(call) = take_message(&mut buffer) {
            let call: Value = serde_json::from_slice(&call)?;
            let method = call["method"].as_str().unwrap_or_default();
            let reply = match method {
                FILTER_METHOD => {
                    observed = call["more"].as_bool() == Some(true);
                    filter_reply(names.borrow_and_update().as_ref(), observed)
                }
                RESOLVE_METHOD => {
                    let question = &call["parameters"]["question"];
                    let answer = match names.borrow().as_ref() {
                        Some(names) => resolve(names, question),
                        None => resolve(&PeerNames::default(), question),
                    };
                    json!({"parameters": answer})
                }
                _ => json!({
                    "error": "org.varlink.service.MethodNotFound",
                    "parameters": {"method": method},
                }),
            };
            send(&mut stream, &reply).await?;
        }
        if buffer.len() > MAX_MESSAGE {
            return Err(io::Error::other("a message is too long"));
        }
        tokio::select! {
            read = stream.read_buf(&mut buffer) => if read? == 0 {
                return Ok(());
            },
            changed = names.changed(), if observed => {
                if changed.is_err() {
                    return Ok(());
                }
                let filter = filter_reply(names.borrow_and_update().as_ref(), true);
                send(&mut stream, &filter).await?;
            }
        }
    }
}

/// Takes the first whole message out of `buffer`, without its zero byte.
fn take_message(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let end = buffer.iter().position(|&byte| byte == 0)?;
    let rest = buffer.split_off(end + 1);
    let mut message = std::mem::replace(buffer, rest);
    message.pop();
    Some(message)
}

async fn send(stream: &mut UnixStream, reply: &Value) -> io::Result<()> {
    let mut message = serde_json::to_vec(reply)?;
    message.push(0);
    stream.write_all(&message).await
}

/// The names resolved is to pass on. An empty list passes none, so while no peer is reached every
/// lookup goes as if the agent were not there. Before the agent has names it is the zone, so that
/// the lookup that tries the hook goes no further.
fn filter_reply(names: Option<&PeerNames>, continues: bool) -> Value {
    let zone = names.is_none_or(PeerNames::is_active).then_some(PEER_ZONE);
    let short = names.into_iter().flat_map(PeerNames::short_names);
    let short = short.map(|name| name.as_str());
    let domains: Vec<&str> = zone.into_iter().chain(short).collect();
    json!({"parameters": {"filterDomains": domains}, "continues": continues})
}

/// What resolved gets for `question`; an empty object leaves it to the DNS servers.
fn resolve(names: &PeerNames, question: &Value) -> Value {
    let keys: Vec<&Value> = question
        .as_array()
        .into_iter()
        .flatten()
        .map(|question| &question["key"])
        .collect();
    let Some(asked) = keys.first().and_then(|key| key["name"].as_str()) else {
        return json!({});
    };
    let name = asked.trim_end_matches('.').to_ascii_lowercase();
    match names.lookup(&name) {
        Some(NameAnswer::Address(address)) => {
            let asks_address = keys
                .iter()
                .filter_map(|key| key["type"].as_u64())
                .any(|kind| kind == u64::from(TYPE_A) || kind == u64::from(TYPE_ANY));
            let records: Vec<Value> = asks_address
                .then(|| json!({"raw": encode_std_base64(&address_record(&name, address))}))
                .into_iter()
                .collect();
            json!({"rcode": NO_ERROR, "answer": records})
        }
        Some(NameAnswer::Empty) => json!({"rcode": NO_ERROR, "answer": []}),
        // resolved adds search domains to a bare name and sends it nowhere as it is, so the
        // physical network may have a device of that name while the peer is not reached.
        Some(NameAnswer::NoSuchName) if !name.contains('.') => json!({}),
        Some(NameAnswer::NoSuchName) => json!({"rcode": NO_SUCH_NAME}),
        None => json!({}),
    }
}

/// `name`'s address as a DNS record in wire format. The name is one [`PeerNames`] answers for, so
/// each label fits its length byte.
fn address_record(name: &str, address: Ipv4Addr) -> Vec<u8> {
    let mut record = Vec::new();
    for label in name.split('.') {
        record.push(label.len() as u8);
        record.extend_from_slice(label.as_bytes());
    }
    record.push(0);
    record.extend_from_slice(&TYPE_A.to_be_bytes());
    record.extend_from_slice(&CLASS_IN.to_be_bytes());
    record.extend_from_slice(&PEER_TTL.to_be_bytes());
    record.extend_from_slice(&4_u16.to_be_bytes());
    record.extend_from_slice(&address.octets());
    record
}

#[cfg(test)]
mod tests {
    use shared::{
        DeviceKind, HostNumber, Peer,
        device_list::{DeviceAddress, ProvenPeer},
        peer_names::{NamedHub, NamedPeer},
    };
    use tokio::time::timeout;

    use super::*;
    use crate::fake::hub_id;

    const ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 201, 0, 20);

    /// The hub `home` with each of `peers`, as its name and whether it is reached.
    fn names(peers: &[(&str, bool)]) -> PeerNames {
        let peers = peers
            .iter()
            .zip(20..)
            .map(|(&(name, reached), host)| NamedPeer {
                peer: ProvenPeer {
                    place: DeviceAddress {
                        hub: hub_id(1),
                        peer: Peer::new(
                            name.parse().unwrap(),
                            DeviceKind::Node,
                            HostNumber::new(host).unwrap(),
                            Vec::new(),
                        )
                        .unwrap(),
                        address: Ipv4Addr::new(10, 201, 0, host),
                        presence: None,
                    },
                    device: None,
                    names: Vec::new(),
                },
                reached,
            })
            .collect();
        PeerNames::new(&[NamedHub {
            name: "home".parse().unwrap(),
            peers,
        }])
    }

    fn question(name: &str, kind: u16) -> Value {
        json!([{"key": {"class": 1, "type": kind, "name": name}}])
    }

    #[test]
    fn test_version_in_reads_every_distributions_text() {
        assert_eq!(version_in("systemd 259 (259.5-1.fc44)\n+PAM"), Some(259));
        assert_eq!(
            version_in("systemd 257 (257.13-1~deb13u1)\n+PAM"),
            Some(257)
        );
        assert_eq!(version_in("systemd 262~rc1 (262~rc1)"), Some(262));
        assert_eq!(version_in("resolvectl: not found"), None);
    }

    #[test]
    fn test_resolve_answers_a_peers_forms_in_wire_format() {
        let names = names(&[("royalmac", true)]);

        let reply = resolve(&names, &question("RoyalMac", TYPE_A));

        let record = b"\x08royalmac\0\0\x01\0\x01\0\0\0\x0a\0\x04\x0a\xc9\0\x14";
        assert_eq!(reply["rcode"], 0);
        assert_eq!(reply["answer"][0]["raw"], encode_std_base64(record));
        for form in ["royalmac.groupn.internal.", "royalmac.home.groupn.internal"] {
            let reply = resolve(&names, &question(form, TYPE_A));
            assert_eq!(reply["answer"].as_array().unwrap().len(), 1, "{form}");
        }
        let v6 = resolve(&names, &question("royalmac", 28));
        assert_eq!(v6, json!({"rcode": 0, "answer": []}));
    }

    #[test]
    fn test_resolve_keeps_the_zone_and_leaves_other_names_to_the_network() {
        let names = names(&[("royalmac", true), ("nas", false)]);

        for missing in ["nosuch.groupn.internal", "nas.groupn.internal"] {
            let reply = resolve(&names, &question(missing, TYPE_A));
            assert_eq!(reply, json!({"rcode": 3}), "{missing}");
        }
        for other in ["example.com", "royalmac.lan", "nas"] {
            let reply = resolve(&names, &question(other, TYPE_A));
            assert_eq!(reply, json!({}), "{other}");
        }
        assert_eq!(resolve(&names, &Value::Null), json!({}));
    }

    #[test]
    fn test_filter_names_the_reached_peers_and_nothing_while_there_are_none() {
        let domains = |names: &PeerNames| {
            let reply = filter_reply(Some(names), true);
            reply["parameters"]["filterDomains"].clone()
        };
        let first = filter_reply(None, true);
        assert_eq!(
            first["parameters"]["filterDomains"],
            json!(["groupn.internal"])
        );

        let some = names(&[("royalmac", true), ("nas", false)]);
        assert_eq!(domains(&some), json!(["groupn.internal", "royalmac"]));
        assert_eq!(domains(&names(&[("nas", false)])), json!([]));
        assert_eq!(domains(&PeerNames::default()), json!([]));
    }

    async fn receive(stream: &mut UnixStream) -> Value {
        let mut buffer = Vec::new();
        loop {
            if let Some(message) = take_message(&mut buffer) {
                assert!(buffer.is_empty(), "one message at a time");
                return serde_json::from_slice(&message).unwrap();
            }
            let read = timeout(Duration::from_secs(5), stream.read_buf(&mut buffer));
            assert_ne!(read.await.unwrap().unwrap(), 0, "the hook hung up");
        }
    }

    #[tokio::test]
    async fn test_the_hook_answers_over_its_socket_and_tells_of_each_change() {
        let dir = tempfile::tempdir().unwrap();
        let group = fs::metadata(dir.path()).unwrap().gid();
        let path = dir.path().join(SOCKET_NAME);
        fs::write(&path, "left by an earlier run").unwrap();
        let hook = Hook::bind(dir.path(), group).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o660
        );
        let (sender, receiver) = watch::channel(PeerNames::default());
        let serving = tokio::spawn(hook.serve(receiver));

        let mut observer = UnixStream::connect(&path).await.unwrap();
        send(
            &mut observer,
            &json!({"method": FILTER_METHOD, "more": true}),
        )
        .await
        .unwrap();
        let none = json!({"parameters": {"filterDomains": []}, "continues": true});
        assert_eq!(receive(&mut observer).await, none);
        sender.send_replace(names(&[("royalmac", true)]));
        assert_eq!(
            receive(&mut observer).await["parameters"]["filterDomains"],
            json!(["groupn.internal", "royalmac"])
        );

        let mut asker = UnixStream::connect(&path).await.unwrap();
        for _ in 0..2 {
            let call = json!({
                "method": RESOLVE_METHOD,
                "parameters": {"question": question("royalmac", TYPE_A)},
            });
            send(&mut asker, &call).await.unwrap();
            let reply = receive(&mut asker).await;
            let raw = encode_std_base64(&address_record("royalmac", ADDRESS));
            assert_eq!(reply["parameters"]["answer"][0]["raw"], raw);
        }
        send(&mut asker, &json!({"method": "io.example.Other"}))
            .await
            .unwrap();
        assert_eq!(
            receive(&mut asker).await["error"],
            "org.varlink.service.MethodNotFound"
        );

        drop(sender);
        serving.await.unwrap();
        assert!(!path.exists(), "the socket goes with the agent");
    }

    #[tokio::test]
    async fn test_the_hook_counts_only_once_it_was_asked_and_keeps_that_connection() {
        let dir = tempfile::tempdir().unwrap();
        let group = fs::metadata(dir.path()).unwrap().gid();
        let mut hook = Hook::bind(dir.path(), group).unwrap();
        let path = dir.path().join(SOCKET_NAME);
        assert!(!hook.is_asked(async {}).await, "a lookup that came by");

        let (kept, observer) = tokio::sync::oneshot::channel();
        // Nothing awaits in it: the wait ends as soon as the hook is asked.
        let asked = hook.is_asked(async {
            let mut stream = std::os::unix::net::UnixStream::connect(&path).unwrap();
            let call = json!({"method": FILTER_METHOD, "more": true});
            std::io::Write::write_all(&mut stream, format!("{call}\0").as_bytes()).unwrap();
            stream.set_nonblocking(true).unwrap();
            kept.send(UnixStream::from_std(stream).unwrap()).unwrap();
        });
        assert!(asked.await);

        let mut observer = observer.await.unwrap();
        let first = receive(&mut observer).await;
        assert_eq!(
            first["parameters"]["filterDomains"],
            json!(["groupn.internal"])
        );
        let (_sender, receiver) = watch::channel(names(&[("royalmac", true)]));
        let _serving = tokio::spawn(hook.serve(receiver));
        assert_eq!(
            receive(&mut observer).await["parameters"]["filterDomains"],
            json!(["groupn.internal", "royalmac"])
        );
    }

    #[tokio::test]
    async fn test_a_socket_that_was_removed_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let group = fs::metadata(dir.path()).unwrap().gid();
        let mut hook = Hook::bind(dir.path(), group).unwrap();
        let path = dir.path().join(SOCKET_NAME);
        fs::remove_file(&path).unwrap();

        hook.come_back();

        assert!(hook.is_in_place());
        drop(hook);
        assert!(!path.exists());
    }
}

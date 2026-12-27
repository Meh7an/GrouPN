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
    task::JoinSet,
    time::interval,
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
}

/// Opens the hook where this system's resolved asks one, and says how the peers' names work.
pub fn open() -> (Option<Hook>, PeerNaming) {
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
        Ok(hook) => (Some(hook), PeerNaming::Direct),
        Err(error) => {
            warn!(%error, "systemd-resolved's hook failed, so peers have full names only");
            (None, PeerNaming::RouterFullOnly)
        }
    }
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
    let listener = UnixListener::bind(path)?;
    chown(path, None, Some(group))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
    Ok((listener, fs::metadata(path)?.ino()))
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
        })
    }

    /// Answers resolved from `names` until its other end is dropped.
    pub async fn serve(mut self, mut names: watch::Receiver<PeerNames>) {
        let mut clients = JoinSet::new();
        let mut check = interval(CHECK_EVERY);
        loop {
            tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        clients.spawn(serve_client(stream, names.clone()));
                    }
                    Err(error) => {
                        warn!(%error, "systemd-resolved's hook stopped");
                        return;
                    }
                },
                _ = check.tick() => self.come_back(),
                Some(_) = clients.join_next() => {}
                changed = names.changed() => if changed.is_err() {
                    return;
                },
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
async fn serve_client(stream: UnixStream, names: watch::Receiver<PeerNames>) {
    if let Err(error) = answer_calls(stream, names).await {
        debug!(%error, "a connection of systemd-resolved's ended");
    }
}

async fn answer_calls(
    mut stream: UnixStream,
    mut names: watch::Receiver<PeerNames>,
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
                    filter_reply(&names.borrow_and_update(), observed)
                }
                RESOLVE_METHOD => {
                    json!({"parameters": resolve(&names.borrow(), &call["parameters"]["question"])})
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
                let filter = filter_reply(&names.borrow_and_update(), true);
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
/// lookup goes as if the agent were not there.
fn filter_reply(names: &PeerNames, continues: bool) -> Value {
    let zone = names.is_active().then_some(PEER_ZONE);
    let short = names.short_names().map(|name| name.as_str());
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
            let reply = filter_reply(names, true);
            reply["parameters"]["filterDomains"].clone()
        };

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

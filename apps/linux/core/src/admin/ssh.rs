//! The SSH agent as admin mode uses it: list its keys and have one sign (draft-miller-ssh-agent),
//! and the SSHSIG around the agent's signature (OpenSSH's PROTOCOL.sshsig), so the result reads
//! as `ssh-keygen -Y sign` writes it. The private key never leaves the agent.

use std::path::PathBuf;
#[cfg(unix)]
use std::{
    io::{Read as _, Write as _},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

use shared::{
    AdminKeyAlgorithm,
    api::{ADMIN_SIGNATURE_NAMESPACE, SshSignature},
};
use ssh_key::{Algorithm, HashAlg, LineEnding, PublicKey, Signature, SshSig};

/// The command-line option that names the SSH agent's socket.
pub const SOCKET_OPTION: &str = "--ssh-agent-socket";
/// The environment variable OpenSSH, GNOME and KDE name the session's agent in.
pub const SOCKET_VARIABLE: &str = "SSH_AUTH_SOCK";

const FAILURE: u8 = 5;
const REQUEST_IDENTITIES: u8 = 11;
const IDENTITIES_ANSWER: u8 = 12;
const SIGN_REQUEST: u8 = 13;
const SIGN_RESPONSE: u8 = 14;
/// The largest answer read from the agent; a key list or a signature is far smaller.
#[cfg(unix)]
const MAX_REPLY: usize = 256 * 1024;
#[cfg(unix)]
const LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// A security key waits for a touch, and the challenge lives 60 s on the server.
#[cfg(unix)]
const SIGN_TIMEOUT: Duration = Duration::from_secs(50);

/// Picks the agent's socket: `--ssh-agent-socket PATH`, then `SSH_AUTH_SOCK`; `None` when
/// neither names one.
pub fn resolve_socket(arguments: &[String], variable: Option<&str>) -> Option<PathBuf> {
    let from_arguments = arguments
        .iter()
        .position(|argument| argument == SOCKET_OPTION)
        .and_then(|index| arguments.get(index + 1));
    from_arguments
        .map(String::as_str)
        .or(variable)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Why the SSH agent did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SshAgentError {
    /// No agent answered: no socket named, or nothing listening on it.
    #[error("no SSH agent answered")]
    Unavailable,
    /// The agent answered with a failure, such as a key it no longer holds.
    #[error("the SSH agent refused the request")]
    Refused,
    /// The agent answered something this app cannot read, or the connection broke.
    #[error("the SSH agent answered oddly")]
    Broken,
}

/// A public key the agent holds, of a kind the server accepts as an admin key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshKey {
    blob: Vec<u8>,
    public: PublicKey,
    comment: String,
    fingerprint: String,
}

impl SshKey {
    /// Reads a key blob from the agent; `None` for a kind the server refuses (RSA, ECDSA and
    /// the rest) or a blob that does not parse.
    pub fn from_blob(blob: Vec<u8>, comment: String) -> Option<Self> {
        let public = PublicKey::from_bytes(&blob).ok()?;
        if !matches!(
            public.algorithm(),
            Algorithm::Ed25519 | Algorithm::SkEd25519
        ) {
            return None;
        }
        let fingerprint = public.fingerprint(HashAlg::Sha256).to_string();
        Some(Self {
            blob,
            public,
            comment,
            fingerprint,
        })
    }

    /// The key as the agent encodes it, which a sign request names.
    pub fn blob(&self) -> &[u8] {
        &self.blob
    }

    /// The key's comment, such as `you@laptop-07`; often empty for a security key.
    pub fn comment(&self) -> &str {
        &self.comment
    }

    /// "SHA256:" and the unpadded base64 digest, as `ssh-keygen -l` prints it.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub fn algorithm(&self) -> AdminKeyAlgorithm {
        if self.is_security_key() {
            AdminKeyAlgorithm::SkEd25519
        } else {
            AdminKeyAlgorithm::Ed25519
        }
    }

    pub fn is_security_key(&self) -> bool {
        self.public.algorithm() == Algorithm::SkEd25519
    }
}

/// The agent's keys: those the server can accept, in the agent's order, and how many others it
/// holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshAgentKeys {
    pub usable: Vec<SshKey>,
    pub others: usize,
}

/// The bytes the key signs: the SSHSIG preamble, the namespace and the message's SHA-512.
///
/// # Errors
/// Never in practice: the namespace is a non-empty constant.
pub fn signed_data(message: &str) -> Result<Vec<u8>, SshAgentError> {
    SshSig::signed_data(
        ADMIN_SIGNATURE_NAMESPACE,
        HashAlg::Sha512,
        message.as_bytes(),
    )
    .map_err(|_| SshAgentError::Broken)
}

/// Wraps the agent's signature blob with the key and namespace, armored with LF line ends.
///
/// # Errors
/// [`SshAgentError::Broken`] when the agent's blob is not a signature.
pub fn armor(key: &SshKey, signature: &[u8]) -> Result<SshSignature, SshAgentError> {
    let signature = Signature::try_from(signature).map_err(|_| SshAgentError::Broken)?;
    SshSig::new(
        key.public.key_data().clone(),
        ADMIN_SIGNATURE_NAMESPACE,
        HashAlg::Sha512,
        signature,
    )
    .and_then(|sig| sig.to_pem(LineEnding::LF))
    .ok()
    .and_then(|pem| pem.parse().ok())
    .ok_or(SshAgentError::Broken)
}

/// The request that lists the agent's keys.
pub fn identities_request() -> Vec<u8> {
    vec![REQUEST_IDENTITIES]
}

/// The request that has `key` sign `data`, with no flags.
pub fn sign_request(key: &SshKey, data: &[u8]) -> Vec<u8> {
    let mut request = vec![SIGN_REQUEST];
    put_string(&mut request, key.blob());
    put_string(&mut request, data);
    request.extend_from_slice(&0_u32.to_be_bytes());
    request
}

/// Reads the agent's key list.
///
/// # Errors
/// A failure answer, or one that does not parse.
pub fn parse_identities(reply: &[u8]) -> Result<SshAgentKeys, SshAgentError> {
    let mut reader = Reader::answer(reply, IDENTITIES_ANSWER)?;
    let count = reader.uint32()?;
    let mut keys = SshAgentKeys::default();
    for _ in 0..count {
        let blob = reader.string()?.to_vec();
        let comment = String::from_utf8_lossy(reader.string()?).into_owned();
        match SshKey::from_blob(blob, comment) {
            Some(key) => keys.usable.push(key),
            None => keys.others += 1,
        }
    }
    Ok(keys)
}

/// Reads the agent's signature blob.
///
/// # Errors
/// A failure answer, or one that does not parse.
pub fn parse_signature(reply: &[u8]) -> Result<Vec<u8>, SshAgentError> {
    let mut reader = Reader::answer(reply, SIGN_RESPONSE)?;
    Ok(reader.string()?.to_vec())
}

/// Prefixes `message` with its length, as each request and answer travels.
pub fn frame(message: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(message.len() + 4);
    put_string(&mut framed, message);
    framed
}

fn put_string(out: &mut Vec<u8>, bytes: &[u8]) {
    // Every field here is a key, a hash or a short message, far below 4 GiB.
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(bytes);
}

/// Reads SSH wire fields from an answer.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Starts after the answer's type byte, which must be `expected`.
    fn answer(reply: &'a [u8], expected: u8) -> Result<Self, SshAgentError> {
        match reply.split_first() {
            Some((&kind, rest)) if kind == expected => Ok(Self { bytes: rest }),
            Some((&FAILURE, _)) => Err(SshAgentError::Refused),
            _ => Err(SshAgentError::Broken),
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], SshAgentError> {
        if self.bytes.len() < count {
            return Err(SshAgentError::Broken);
        }
        let (taken, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Ok(taken)
    }

    fn uint32(&mut self) -> Result<u32, SshAgentError> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn string(&mut self) -> Result<&'a [u8], SshAgentError> {
        let length = usize::try_from(self.uint32()?).map_err(|_| SshAgentError::Broken)?;
        self.take(length)
    }
}

/// The SSH agent at a Unix socket, one request per connection.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshAgentClient {
    socket: Option<PathBuf>,
}

#[cfg(unix)]
impl SshAgentClient {
    /// A client for the agent at `socket`; with none, no agent answers.
    pub fn new(socket: Option<PathBuf>) -> Self {
        Self { socket }
    }

    /// Lists the agent's keys.
    ///
    /// # Errors
    /// No agent, a refusal, or an answer that does not parse.
    pub async fn list_keys(&self) -> Result<SshAgentKeys, SshAgentError> {
        let reply = self.request(identities_request(), LIST_TIMEOUT).await?;
        parse_identities(&reply)
    }

    /// Has the agent sign `data` with `key`, and returns its signature blob. A security key
    /// waits for a touch first.
    ///
    /// # Errors
    /// No agent, a refusal (the key is gone, the touch never came), or an odd answer.
    pub async fn sign(&self, key: &SshKey, data: &[u8]) -> Result<Vec<u8>, SshAgentError> {
        let reply = self.request(sign_request(key, data), SIGN_TIMEOUT).await?;
        parse_signature(&reply)
    }

    async fn request(&self, message: Vec<u8>, timeout: Duration) -> Result<Vec<u8>, SshAgentError> {
        let socket = self.socket.clone().ok_or(SshAgentError::Unavailable)?;
        tokio::task::spawn_blocking(move || exchange(&socket, &message, timeout))
            .await
            .unwrap_or(Err(SshAgentError::Broken))
    }
}

/// Sends one request and reads its answer. The socket's timeouts bound both, so a stuck agent
/// cannot hold the blocking thread for good.
#[cfg(unix)]
fn exchange(socket: &Path, message: &[u8], timeout: Duration) -> Result<Vec<u8>, SshAgentError> {
    let mut stream = UnixStream::connect(socket).map_err(|_| SshAgentError::Unavailable)?;
    let broken = |_| SshAgentError::Broken;
    stream.set_read_timeout(Some(timeout)).map_err(broken)?;
    stream.set_write_timeout(Some(timeout)).map_err(broken)?;
    stream.write_all(&frame(message)).map_err(broken)?;
    let mut length = [0; 4];
    stream.read_exact(&mut length).map_err(broken)?;
    let length = usize::try_from(u32::from_be_bytes(length)).map_err(|_| SshAgentError::Broken)?;
    if length == 0 || length > MAX_REPLY {
        return Err(SshAgentError::Broken);
    }
    let mut reply = vec![0; length];
    stream.read_exact(&mut reply).map_err(broken)?;
    Ok(reply)
}

#[cfg(test)]
pub(crate) mod tests {
    use ssh_key::{PrivateKey, SigningKey, private::Ed25519Keypair};

    use super::*;

    /// A fixed ed25519 key that signs as an agent would.
    pub(crate) fn test_key(comment: &str) -> (PrivateKey, SshKey) {
        let private = PrivateKey::from(Ed25519Keypair::from_seed(&[7; 32]));
        let blob = private.public_key().to_bytes().unwrap();
        let key = SshKey::from_blob(blob, comment.to_owned()).unwrap();
        (private, key)
    }

    /// The agent's signature blob for `data`: the algorithm's name and the raw signature.
    pub(crate) fn agent_signature(private: &PrivateKey, data: &[u8]) -> Vec<u8> {
        let signature = raw_signature(private, data);
        [
            field(signature.algorithm().as_str().as_bytes()),
            field(signature.as_bytes()),
        ]
        .concat()
    }

    /// The bound brings `SigningKey`'s supertrait `Signer` into reach without naming its crate.
    fn raw_signature<K: SigningKey>(key: &K, data: &[u8]) -> Signature {
        key.try_sign(data).unwrap()
    }

    fn field(bytes: &[u8]) -> Vec<u8> {
        frame(bytes)
    }

    fn rsa_blob() -> Vec<u8> {
        [field(b"ssh-rsa"), field(&[1, 0, 1]), field(&[0xc5; 33])].concat()
    }

    #[test]
    fn test_resolve_socket_option_then_environment() {
        let arguments =
            |items: &[&str]| -> Vec<String> { items.iter().map(|&item| item.to_owned()).collect() };
        let session = Some("/run/user/1000/gcr/ssh");

        assert_eq!(
            resolve_socket(
                &arguments(&["groupn-linux", SOCKET_OPTION, "/tmp/test.sock"]),
                session
            ),
            Some(PathBuf::from("/tmp/test.sock"))
        );
        assert_eq!(
            resolve_socket(&arguments(&["groupn-linux"]), session),
            Some(PathBuf::from("/run/user/1000/gcr/ssh"))
        );
        assert_eq!(
            resolve_socket(&arguments(&["groupn-linux"]), Some(" ")),
            None
        );
        assert_eq!(resolve_socket(&arguments(&["groupn-linux"]), None), None);
    }

    #[test]
    fn test_signed_data_follows_the_sshsig_layout() {
        use ssh_key::sha2::{Digest as _, Sha512};
        let message = "GrouPN admin challenge v1\nnonce: abc\n";
        let expected = [
            b"SSHSIG".to_vec(),
            field(ADMIN_SIGNATURE_NAMESPACE.as_bytes()),
            field(&[]),
            field(b"sha512"),
            field(&Sha512::digest(message.as_bytes())),
        ]
        .concat();

        assert_eq!(signed_data(message).unwrap(), expected);
    }

    #[test]
    fn test_armor_wraps_the_blob_at_70_columns_and_verifies() {
        let (private, key) = test_key("you@laptop-07");
        let message = "GrouPN admin challenge v1\nnonce: abc\n";
        let blob = agent_signature(&private, &signed_data(message).unwrap());

        let armored = armor(&key, &blob).unwrap();

        let text = armored.as_str();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], "-----BEGIN SSH SIGNATURE-----");
        assert_eq!(lines[lines.len() - 2], "-----END SSH SIGNATURE-----");
        assert_eq!(lines[lines.len() - 1], "", "the text ends with a line feed");
        assert!(!text.contains('\r'));
        let body = &lines[1..lines.len() - 2];
        assert!(body.iter().all(|line| line.len() <= 70));
        assert!(body[..body.len() - 1].iter().all(|line| line.len() == 70));
        let parsed = SshSig::from_pem(text).unwrap();
        assert_eq!(parsed.namespace(), ADMIN_SIGNATURE_NAMESPACE);
        assert_eq!(parsed.hash_alg(), HashAlg::Sha512);
        private
            .public_key()
            .verify(ADMIN_SIGNATURE_NAMESPACE, message.as_bytes(), &parsed)
            .unwrap();
    }

    #[test]
    fn test_keys_other_than_ed25519_are_left_out() {
        assert_eq!(SshKey::from_blob(rsa_blob(), "old".to_owned()), None);
        assert_eq!(SshKey::from_blob(vec![0, 0], "broken".to_owned()), None);

        let (_, key) = test_key("you@laptop-07");
        assert_eq!(key.algorithm(), AdminKeyAlgorithm::Ed25519);
        assert!(!key.is_security_key());
        assert!(key.fingerprint().starts_with("SHA256:"));
        assert_eq!(key.fingerprint().len(), 7 + 43);
    }

    #[test]
    fn test_identities_keep_only_keys_the_server_accepts() {
        let (_, key) = test_key("you@laptop-07");
        let reply = [
            vec![IDENTITIES_ANSWER],
            2_u32.to_be_bytes().to_vec(),
            field(&rsa_blob()),
            field(b"old"),
            field(key.blob()),
            field(b"you@laptop-07"),
        ]
        .concat();

        let keys = parse_identities(&reply).unwrap();

        assert_eq!(keys.usable, vec![key]);
        assert_eq!(keys.others, 1);
        assert_eq!(frame(&identities_request()), vec![0, 0, 0, 1, 11]);
    }

    #[test]
    fn test_sign_request_names_the_key_and_data_with_no_flags() {
        let (_, key) = test_key("you@laptop-07");
        let expected = [
            vec![SIGN_REQUEST],
            field(key.blob()),
            field(&[1, 2, 3]),
            vec![0, 0, 0, 0],
        ]
        .concat();

        assert_eq!(sign_request(&key, &[1, 2, 3]), expected);
        let reply = [vec![SIGN_RESPONSE], field(&[9, 9])].concat();
        assert_eq!(parse_signature(&reply).unwrap(), vec![9, 9]);
    }

    #[test]
    fn test_failures_and_odd_answers_differ() {
        assert_eq!(parse_signature(&[FAILURE]), Err(SshAgentError::Refused));
        assert_eq!(parse_signature(&[]), Err(SshAgentError::Broken));
        assert_eq!(
            parse_identities(&[IDENTITIES_ANSWER, 0, 0, 0, 1, 0, 0, 0, 9]),
            Err(SshAgentError::Broken)
        );
    }

    #[cfg(unix)]
    mod socket {
        use std::{os::unix::net::UnixListener, thread};

        use super::*;

        fn temp_socket(name: &str) -> PathBuf {
            std::env::temp_dir().join(format!("groupn-{name}-{}.sock", std::process::id()))
        }

        #[tokio::test]
        async fn test_a_real_socket_carries_the_request_and_the_answer() {
            let path = temp_socket("ssh-agent-test");
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).unwrap();
            let (_, key) = test_key("you@laptop-07");
            let answer = [
                vec![IDENTITIES_ANSWER],
                1_u32.to_be_bytes().to_vec(),
                field(key.blob()),
                field(b"you@laptop-07"),
            ]
            .concat();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 5];
                stream.read_exact(&mut request).unwrap();
                stream.write_all(&frame(&answer)).unwrap();
                request
            });

            let keys = SshAgentClient::new(Some(path.clone()))
                .list_keys()
                .await
                .unwrap();

            assert_eq!(keys.usable, vec![key]);
            assert_eq!(server.join().unwrap(), [0, 0, 0, 1, 11]);
            std::fs::remove_file(&path).unwrap();
        }

        #[tokio::test]
        async fn test_no_socket_or_nothing_listening_is_unavailable() {
            assert_eq!(
                SshAgentClient::new(None).list_keys().await,
                Err(SshAgentError::Unavailable)
            );
            let gone = temp_socket("no-ssh-agent");
            assert_eq!(
                SshAgentClient::new(Some(gone)).list_keys().await,
                Err(SshAgentError::Unavailable)
            );
        }
    }
}

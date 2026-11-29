//! Interop with OpenSSH: `ssh-keygen -Y sign` answers a challenge here, and the crate's
//! signatures pass `ssh-keygen -Y verify`. Every key is made in a temp dir, and ssh-keygen runs
//! without `SSH_AUTH_SOCK`, so no real key or agent is touched.

use std::{
    fs::{self, File},
    io::ErrorKind,
    path::Path,
    process::{Command, Output},
};

use shared::{
    AdminAction, AdminKeyAlgorithm, HostNumber, Timestamp,
    api::{ADMIN_SIGNATURE_NAMESPACE, AdminChallenge, ApiError, SshSignature},
};
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey, rand_core::OsRng};
use sshsig_spike::{AdminKeys, ChallengeStore};
use tempfile::TempDir;

const COMMENT: &str = "admin@spike";

/// Runs ssh-keygen in `dir`, or returns `None` when it is not installed, which only a Windows
/// machine may lack.
fn ssh_keygen(dir: &Path, args: &[&str], stdin: Option<&str>) -> Option<Output> {
    let mut command = Command::new("ssh-keygen");
    command
        .args(args)
        .current_dir(dir)
        .env_remove("SSH_AUTH_SOCK");
    if let Some(name) = stdin {
        command.stdin(File::open(dir.join(name)).unwrap());
    }
    match command.output() {
        Ok(output) => Some(output),
        Err(error) if error.kind() == ErrorKind::NotFound && cfg!(windows) => {
            eprintln!("skipped: ssh-keygen is not installed");
            None
        }
        Err(error) => panic!("running ssh-keygen: {error}"),
    }
}

fn assert_ran(output: &Output) {
    assert!(
        output.status.success(),
        "ssh-keygen failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Makes `key` and `key.pub` in `dir` and returns the public key line.
fn make_key(dir: &Path) -> Option<String> {
    let output = ssh_keygen(
        dir,
        &["-q", "-t", "ed25519", "-N", "", "-C", COMMENT, "-f", "key"],
        None,
    )?;
    assert_ran(&output);
    Some(fs::read_to_string(dir.join("key.pub")).unwrap())
}

fn issue(store: &mut ChallengeStore) -> AdminChallenge {
    store
        .issue(
            AdminAction::Unlock,
            HostNumber::new(12).unwrap(),
            Timestamp::now(),
        )
        .unwrap()
}

/// Signs `challenge.txt` in `dir` with ssh-keygen and returns `challenge.txt.sig`.
fn sign_with_ssh_keygen(dir: &Path, namespace: &str, message: &str) -> Option<SshSignature> {
    fs::write(dir.join("challenge.txt"), message).unwrap();
    let output = ssh_keygen(
        dir,
        &["-Y", "sign", "-n", namespace, "-f", "key", "challenge.txt"],
        None,
    )?;
    assert_ran(&output);
    let armored = fs::read_to_string(dir.join("challenge.txt.sig")).unwrap();
    Some(armored.parse().unwrap())
}

#[test]
fn test_ssh_keygen_signature_answers_a_challenge_once() {
    let dir = TempDir::new().unwrap();
    let Some(public) = make_key(dir.path()) else {
        return;
    };
    let keys = AdminKeys::from_openssh_lines(&public).unwrap();
    let mut store = ChallengeStore::default();
    let challenge = issue(&mut store);
    let Some(signature) =
        sign_with_ssh_keygen(dir.path(), ADMIN_SIGNATURE_NAMESPACE, &challenge.message)
    else {
        return;
    };
    let caller = HostNumber::new(12).unwrap();

    let redeemed = store
        .redeem(
            &keys,
            caller,
            &challenge.nonce,
            &signature,
            Timestamp::now(),
        )
        .unwrap();
    assert_eq!(redeemed.action, AdminAction::Unlock);
    assert_eq!(redeemed.signer.algorithm, AdminKeyAlgorithm::Ed25519);
    assert_eq!(redeemed.signer.comment, COMMENT);

    let listed = ssh_keygen(dir.path(), &["-l", "-E", "sha256", "-f", "key.pub"], None).unwrap();
    assert_ran(&listed);
    let listed = String::from_utf8(listed.stdout).unwrap();
    assert_eq!(
        listed.split_whitespace().nth(1),
        Some(redeemed.signer.fingerprint.to_string().as_str())
    );

    assert_eq!(
        store.redeem(
            &keys,
            caller,
            &challenge.nonce,
            &signature,
            Timestamp::now()
        ),
        Err(ApiError::ChallengeUsed)
    );
}

#[test]
fn test_ssh_keygen_signature_in_another_namespace_is_refused() {
    let dir = TempDir::new().unwrap();
    let Some(public) = make_key(dir.path()) else {
        return;
    };
    let keys = AdminKeys::from_openssh_lines(&public).unwrap();
    let mut store = ChallengeStore::default();
    let challenge = issue(&mut store);
    let Some(signature) = sign_with_ssh_keygen(dir.path(), "file", &challenge.message) else {
        return;
    };
    assert_eq!(
        store.redeem(
            &keys,
            HostNumber::new(12).unwrap(),
            &challenge.nonce,
            &signature,
            Timestamp::now()
        ),
        Err(ApiError::SignatureInvalid)
    );
}

#[test]
fn test_crate_signature_verifies_with_ssh_keygen_in_its_namespace_only() {
    let dir = TempDir::new().unwrap();
    let mut key = PrivateKey::random(&mut OsRng, Algorithm::Ed25519).unwrap();
    key.set_comment(COMMENT);
    let message = issue(&mut ChallengeStore::default()).message;
    let signature = key
        .sign(
            ADMIN_SIGNATURE_NAMESPACE,
            HashAlg::Sha512,
            message.as_bytes(),
        )
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap();
    fs::write(dir.path().join("challenge.txt"), &message).unwrap();
    fs::write(dir.path().join("challenge.txt.sig"), signature).unwrap();
    let allowed = format!("{COMMENT} {}\n", key.public_key().to_openssh().unwrap());
    fs::write(dir.path().join("allowed_signers"), allowed).unwrap();

    let verify = |namespace: &str| {
        ssh_keygen(
            dir.path(),
            &[
                "-Y",
                "verify",
                "-f",
                "allowed_signers",
                "-I",
                COMMENT,
                "-n",
                namespace,
                "-s",
                "challenge.txt.sig",
            ],
            Some("challenge.txt"),
        )
    };
    let Some(accepted) = verify(ADMIN_SIGNATURE_NAMESPACE) else {
        return;
    };
    assert_ran(&accepted);
    let refused = verify("file").unwrap();
    assert!(!refused.status.success());
}

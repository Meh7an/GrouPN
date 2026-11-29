//! `sshsig-spike demo --admin-key <key.pub>`: one admin challenge by hand. It writes the
//! challenge to a temp file, waits while you sign it with `ssh-keygen -Y sign`, verifies the
//! signature, then sends it again to show the replay refused.

use std::{
    env, fs,
    io::{self, BufRead},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use shared::{
    AdminAction, HostNumber, Timestamp,
    api::{ADMIN_SIGNATURE_NAMESPACE, SshSignature},
};
use sshsig_spike::{AdminKeys, CHALLENGE_LIFETIME_SECONDS, ChallengeStore};

const USAGE: &str = "usage: sshsig-spike demo --admin-key <key.pub>";

/// The overlay host the demo pretends to be called from.
const DEMO_CALLER: u8 = 12;

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [command, flag, key] if command == "demo" && flag == "--admin-key" => demo(Path::new(key)),
        _ => bail!(USAGE),
    }
}

fn demo(key_path: &Path) -> Result<()> {
    let key_text =
        fs::read_to_string(key_path).with_context(|| format!("reading {}", key_path.display()))?;
    let keys = AdminKeys::from_openssh_lines(&key_text)?;
    let caller = HostNumber::new(DEMO_CALLER)?;
    let mut store = ChallengeStore::default();
    let challenge = store.issue(AdminAction::Unlock, caller, Timestamp::now())?;

    let dir = env::temp_dir().join("groupn-sshsig-demo");
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let message_path = dir.join(format!("{}.txt", challenge.nonce));
    let signature_path = PathBuf::from(format!("{}.sig", message_path.display()));
    fs::write(&message_path, &challenge.message)
        .with_context(|| format!("writing {}", message_path.display()))?;

    println!(
        "Challenge, valid for {CHALLENGE_LIFETIME_SECONDS} s:\n\n{}",
        challenge.message
    );
    println!("Sign it in another terminal, with the private key file or, for a key in ssh-agent");
    println!("(a hardware key included), with the .pub file:\n");
    println!(
        "  ssh-keygen -Y sign -n {ADMIN_SIGNATURE_NAMESPACE} -f <key or key.pub> {}\n",
        message_path.display()
    );
    println!("Press Enter once {} exists.", signature_path.display());
    io::stdin().lock().read_line(&mut String::new())?;

    let armored = fs::read_to_string(&signature_path)
        .with_context(|| format!("reading {}", signature_path.display()))?;
    let signature: SshSignature = armored.parse()?;
    let first = store.redeem(
        &keys,
        caller,
        &challenge.nonce,
        &signature,
        Timestamp::now(),
    );
    match &first {
        Ok(redeemed) => println!(
            "Accepted: {:?}, signed by {} ({}, {:?}).",
            redeemed.action,
            redeemed.signer.comment,
            redeemed.signer.fingerprint,
            redeemed.signer.algorithm
        ),
        Err(refusal) => println!("Refused: {refusal}."),
    }
    match store.redeem(
        &keys,
        caller,
        &challenge.nonce,
        &signature,
        Timestamp::now(),
    ) {
        Ok(_) => bail!("the replayed signature was accepted"),
        Err(refusal) => println!("Replay refused: {refusal}."),
    }

    for path in [&message_path, &signature_path] {
        fs::remove_file(path).with_context(|| format!("removing {}", path.display()))?;
    }
    first.map(|_| ()).map_err(Into::into)
}

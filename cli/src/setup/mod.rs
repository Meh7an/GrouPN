//! `groupn hub setup` (v0.3 M1.2): surveys a VPS over the system `ssh`, makes a plan, shows it,
//! and on the operator's yes has the release's own `groupn-server setup` apply it as root on
//! the host, with one sudo; then dials the hub over REALITY from this machine and checks what
//! it reports. `--rollback` puts back a run's backup.

mod plan;
mod release;
mod show;

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, BufRead, IsTerminal, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddrV4, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use clap::Args;
use overlay_core::{RealityExit, RealityServer, TransportConfig};
use shared::{
    DomainName, Exit, Overlay,
    bundle::BundleFile,
    setup::{DialFacts, OUTCOME_MARKER, SetupOutcome, SetupPlan},
    survey::DEFAULT_REALITY_TARGET,
};

use self::{
    plan::Wanted,
    release::{Source, index},
};
use crate::survey;

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// The host as `ssh` takes it: an alias from your SSH config such as `oracle`, or
    /// `user@host`.
    destination: String,
    /// A device for a new hub, with its overlay host number (2-254), as `groupn-server init
    /// --peer` takes it: `laptop:node:2`, or `pixel:phone:3` for a phone with GrouPN. Repeat for
    /// each device.
    #[arg(long = "peer", value_name = "NAME:node|app|phone:HOST")]
    peers: Vec<String>,
    /// A file holding an OpenSSH public key that may sign admin actions on a new hub.
    #[arg(long = "admin-key", value_name = "FILE")]
    admin_keys: Vec<PathBuf>,
    /// The hub's public IPv4 address, when the SSH destination does not name it.
    #[arg(long)]
    address: Option<Ipv4Addr>,
    /// The real TLS 1.3 site REALITY borrows.
    #[arg(long, default_value = DEFAULT_REALITY_TARGET)]
    target: DomainName,
    /// The TCP port devices dial for a new hub. Without it: 443 when free; when nginx holds
    /// 443, 443 through nginx's stream module in front of the sites and the hub; else the first
    /// free of 8443, 2053, 2083, 2087, 2096 and 9443. Giving it leaves nginx alone.
    #[arg(long)]
    port: Option<u16>,
    /// A new hub's overlay, a private /24; the first of 10.67.0.0/24 to 10.74.0.0/24 the host
    /// does not use by default.
    #[arg(long)]
    overlay: Option<Overlay>,
    /// The release to install.
    #[arg(long, default_value = env!("CARGO_PKG_VERSION"))]
    release: String,
    /// A local release folder for a lab, signed with --release-key, uploaded to the host.
    #[arg(long, hide = true, requires = "release_key")]
    release_dir: Option<PathBuf>,
    #[arg(long, hide = true, requires = "release_dir")]
    release_key: Option<PathBuf>,
    /// Where the final dial goes instead of the hub's address and port, for a lab hub behind
    /// port forwarding.
    #[arg(long, hide = true)]
    dial_address: Option<SocketAddrV4>,
    /// Where a new hub's device bundles are saved, readable by you only.
    #[arg(long, default_value = ".")]
    bundles: PathBuf,
    /// An option for ssh, as its `-o` takes it, such as `Port=2222`; repeatable.
    #[arg(short = 'o', long = "ssh-option", value_name = "KEY=VALUE")]
    ssh_options: Vec<String>,
    /// Prints the plan and changes nothing.
    #[arg(long, conflicts_with = "rollback")]
    plan: bool,
    /// Applies the plan without asking, and does not wait for the provider's steps.
    #[arg(long)]
    yes: bool,
    /// Puts back the latest setup's backup on the host instead, or the one named with
    /// --backup.
    #[arg(long)]
    rollback: bool,
    #[arg(long, requires = "rollback", value_name = "DIR")]
    backup: Option<String>,
}

/// Runs the command.
///
/// # Errors
/// When ssh, the release or the host fails, the plan is refused, or a final check fails.
pub async fn run(args: SetupArgs) -> Result<()> {
    if args.destination.starts_with('-') {
        bail!("the destination cannot start with `-`");
    }
    let ssh = Ssh {
        destination: &args.destination,
        options: &args.ssh_options,
    };
    if args.rollback {
        return roll_back(&ssh, args.backup.as_deref());
    }
    eprintln!("surveying {} ...", args.destination);
    let report = survey::take(&args.destination, &args.target, &args.ssh_options)?;
    let source = match (&args.release_dir, &args.release_key) {
        (Some(dir), Some(key)) => Source::Folder {
            dir: dir.clone(),
            key: key.clone(),
        },
        _ => Source::Published,
    };
    let release = index(&source, &args.release)
        .with_context(|| format!("cannot verify release {}", args.release))?;
    eprintln!(
        "release {}: SHA256SUMS verified with the release key",
        args.release
    );
    let wanted = Wanted {
        release,
        address: args.address.or_else(|| ssh.address()),
        sni: args.target.clone(),
        port: args.port,
        overlay: args.overlay,
        peers: args.peers.clone(),
        admin_keys: read_keys(&args.admin_keys)?,
    };
    let plan = plan::plan(&report, &wanted)?;
    if plan.changes_nothing() {
        println!(
            "nothing to change: {} already runs release {} as set up",
            plan.host, plan.release.version
        );
        for note in &plan.notes {
            println!("  note: {note}");
        }
        return Ok(());
    }
    print!("{}", show::plan(&plan));
    if args.plan || !(args.yes || confirm("Apply this plan? [y/N] ")?) {
        bail!("nothing was changed");
    }
    let stage = stage(&ssh, &plan, &source)?;
    let outcome = apply(&ssh, &stage, &plan)?;
    for line in &outcome.done {
        println!("  done: {line}");
    }
    println!(
        "backup: {} (undo with: groupn hub setup {} --rollback)",
        outcome.backup, args.destination
    );
    let saved = save_bundles(&outcome, &args.bundles, &args.destination)?;
    if !plan.operator_steps.is_empty() {
        println!("before the final check, do these yourself:");
        for step in &plan.operator_steps {
            println!("  - {step}");
        }
        if !args.yes {
            wait("press Enter once they are done ")?;
        }
    }
    check(
        &outcome,
        saved.first().map(PathBuf::as_path),
        args.dial_address,
    )
    .await
}

/// `sh -c '<command>'`, quoted so that sh and fish, the login shells ssh may hand it to, both
/// pass `command` to sh unchanged. Each `'` becomes `'"'"'`; a command holds no backslash.
fn in_sh(command: &str) -> String {
    debug_assert!(!command.contains('\\'), "{command}");
    format!("sh -c '{}'", command.replace('\'', r#"'"'"'"#))
}

/// The system `ssh` to one destination, with the operator's options.
struct Ssh<'a> {
    destination: &'a str,
    options: &'a [String],
}

impl Ssh<'_> {
    fn command(&self, tty: bool) -> Command {
        let mut command = Command::new("ssh");
        command.arg(if tty { "-t" } else { "-T" });
        for option in self.options {
            command.arg("-o").arg(option);
        }
        command.arg("--").arg(self.destination);
        command
    }

    /// Runs `remote`, a POSIX shell command, on the host through `sh -c`, whatever the login
    /// shell is (fish reads `(...)` and `$?` otherwise), with `input` on its stdin, and returns
    /// its stdout.
    fn run(&self, remote: &str, input: Option<&[u8]>) -> Result<String> {
        let mut child = self
            .command(false)
            .arg(in_sh(remote))
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("cannot run ssh; is OpenSSH installed?")?;
        if let Some(input) = input {
            let mut stdin = child.stdin.take().context("ssh gave no stdin")?;
            stdin.write_all(input)?;
        }
        let output = child.wait_with_output().context("ssh failed")?;
        if !output.status.success() {
            bail!(
                "`{remote}` on {} failed ({})",
                self.destination,
                output.status
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// The host's IPv4 address as `ssh -G` resolves the destination.
    fn address(&self) -> Option<Ipv4Addr> {
        let output = Command::new("ssh")
            .arg("-G")
            .args(self.options.iter().flat_map(|option| ["-o", option]))
            .arg("--")
            .arg(self.destination)
            .output()
            .ok()?;
        let config = String::from_utf8_lossy(&output.stdout);
        let host = config
            .lines()
            .find_map(|line| line.strip_prefix("hostname "))?
            .trim();
        (host, 22)
            .to_socket_addrs()
            .ok()?
            .find_map(|address| match address.ip() {
                IpAddr::V4(ip) if !ip.is_private() && !ip.is_loopback() => Some(ip),
                _ => None,
            })
    }
}

fn read_keys(files: &[PathBuf]) -> Result<Vec<String>> {
    files
        .iter()
        .map(|file| {
            fs::read_to_string(file)
                .map(|line| line.trim().to_owned())
                .with_context(|| format!("cannot read the admin key {}", file.display()))
        })
        .collect()
}

fn confirm(question: &str) -> Result<bool> {
    eprint!("{question}");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

fn wait(prompt: &str) -> Result<()> {
    eprint!("{prompt}");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    Ok(())
}

/// Whether `text` is safe in a shell word unquoted: letters, digits, `.`, `_`, `-` and `/`.
fn plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
}

/// Makes a private folder on the host, puts the plan's release files and the plan in it, and
/// checks the files' SHA-256 there as the operator's user, before anything runs as root.
fn stage(ssh: &Ssh<'_>, plan: &SetupPlan, source: &Source) -> Result<String> {
    let stage = ssh
        .run("umask 077 && mktemp -d /var/tmp/groupn-setup.XXXXXX", None)?
        .trim()
        .to_owned();
    if !stage.starts_with("/var/tmp/groupn-setup.") || !plain(&stage) {
        bail!("the host made an unexpected folder: {stage:?}");
    }
    for file in &plan.release.files {
        let name = &file.name;
        if !plain(name) {
            bail!("the release names a file {name:?}, which the setup does not stage");
        }
        match source {
            Source::Published => {
                let url = Source::url(&plan.release.version, name);
                eprintln!("downloading {name} on the host ...");
                ssh.run(
                    &format!(
                        "cd {stage} && (curl -fsSL --max-time 300 -o '{name}' '{url}' || \
                         wget -q -O '{name}' '{url}')"
                    ),
                    None,
                )?;
            }
            Source::Folder { dir, .. } => {
                eprintln!("uploading {name} ...");
                let bytes = fs::read(dir.join(name))
                    .with_context(|| format!("cannot read {}", dir.join(name).display()))?;
                ssh.run(&format!("cat > {stage}/'{name}'"), Some(&bytes))?;
            }
        }
    }
    let sums: String = plan
        .release
        .files
        .iter()
        .map(|file| format!("{}  {}\n", file.sha256, file.name))
        .collect();
    ssh.run(
        &format!("cd {stage} && sha256sum -c --quiet -"),
        Some(sums.as_bytes()),
    )
    .context("a staged file does not match the signed SHA256SUMS")?;
    let plan_json = serde_json::to_vec_pretty(plan)?;
    ssh.run(&format!("cat > {stage}/plan.json"), Some(&plan_json))?;
    eprintln!("staged in {stage} and checked against the signed SHA256SUMS");
    Ok(stage)
}

/// Runs the staged `groupn-server setup` as root: one ssh with a terminal, so sudo can ask for
/// the password there. Its progress is shown as it comes; the outcome line is read, not shown.
/// The staged folder is removed afterwards either way.
fn apply(ssh: &Ssh<'_>, stage: &str, plan: &SetupPlan) -> Result<SetupOutcome> {
    let server = plan
        .release
        .files
        .iter()
        .find(|file| file.name.starts_with("groupn-server-") && file.name.ends_with(".tar.gz"))
        .context("the plan stages no groupn-server tarball")?;
    let remote = format!(
        "sudo sh -c 'cd {stage} && tar -xzf {} groupn-server && ./groupn-server setup --plan \
         {stage}/plan.json --stage {stage}; status=$?; cd / && rm -rf {stage}; exit $status'",
        server.name
    );
    let tty = io::stdin().is_terminal();
    let mut child = ssh
        .command(tty)
        .arg(remote)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("cannot run ssh")?;
    let mut stdout = child.stdout.take().context("ssh gave no stdout")?;
    let outcome = relay(&mut stdout)?;
    let status = child.wait()?;
    match outcome {
        Some(outcome) if status.success() => Ok(outcome),
        _ => bail!(
            "the setup on {} did not complete ({status})",
            ssh.destination
        ),
    }
}

/// Copies the host's output to this terminal as it comes, holding back the line after
/// [`OUTCOME_MARKER`], which it reads as the outcome.
fn relay(stdout: &mut impl Read) -> Result<Option<SetupOutcome>> {
    let mut terminal = io::stderr();
    let mut pending = Vec::new();
    let mut outcome_next = false;
    let mut outcome = None;
    let mut buffer = [0; 4096];
    loop {
        let read = stdout.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        pending.extend_from_slice(&buffer[..read]);
        while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if outcome_next {
                outcome = Some(serde_json::from_str(text).context("the outcome is not JSON")?);
                outcome_next = false;
            } else if text == OUTCOME_MARKER {
                outcome_next = true;
            } else {
                terminal.write_all(&line)?;
            }
        }
        if !outcome_next {
            terminal.write_all(&pending)?;
            terminal.flush()?;
            pending.clear();
        }
    }
    Ok(outcome)
}

/// Saves a new hub's bundles under `folder` in a new folder of the host's name, readable by
/// the operator only.
fn save_bundles(outcome: &SetupOutcome, folder: &Path, host: &str) -> Result<Vec<PathBuf>> {
    if outcome.bundles.is_empty() {
        return Ok(Vec::new());
    }
    let dir = folder.join(format!("groupn-bundles-{host}"));
    private_dir(&dir)
        .with_context(|| format!("cannot make {}; it must not exist", dir.display()))?;
    let mut saved = Vec::new();
    for bundle in &outcome.bundles {
        let path = dir.join(&bundle.file_name);
        let mut file =
            private_file(&path).with_context(|| format!("cannot write {}", path.display()))?;
        file.write_all(bundle.contents.as_bytes())?;
        println!("bundle of {}: {}", bundle.peer, path.display());
        saved.push(path);
    }
    println!(
        "each bundle holds its device's private keys: carry it over a safe route, then delete \
         the copies"
    );
    Ok(saved)
}

/// Makes a new folder only the operator can enter.
fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::DirBuilderExt::mode(&mut DirBuilder::new(), 0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        DirBuilder::new().create(path)
    }
}

/// Makes a new file only the operator can read.
fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// The final checks: a REALITY dial from this machine, a bundle that reads, and forwarding.
async fn check(
    outcome: &SetupOutcome,
    bundle: Option<&Path>,
    dial_address: Option<SocketAddrV4>,
) -> Result<()> {
    let hub = &outcome.hub;
    println!(
        "hub: GrouPN {} on {} ({}), REALITY on TCP {}",
        hub.version, hub.overlay, hub.interface, hub.dial.port
    );
    let mut facts = hub.dial.clone();
    if let Some(address) = dial_address {
        facts.address = *address.ip();
        facts.port = address.port();
    }
    let mut failed = Vec::new();
    match dial(&facts).await {
        Ok(()) => println!("  ok: a REALITY dial from this machine reached the hub"),
        Err(error) => {
            println!("  FAILED: the REALITY dial: {error:#}");
            failed.push("the REALITY dial");
        }
    }
    if let Some(bundle) = bundle {
        let read = fs::read(bundle)
            .ok()
            .and_then(|bytes| BundleFile::read(&bytes).ok());
        match read {
            Some(profile) => println!(
                "  ok: {} reads as a bundle for {} at {}",
                bundle.display(),
                profile.peer.name(),
                profile.address()
            ),
            None => {
                println!("  FAILED: {} does not read as a bundle", bundle.display());
                failed.push("the bundle");
            }
        }
    }
    if hub.forwarding {
        println!("  ok: net.ipv4.ip_forward = 1 on the hub");
    } else {
        println!("  FAILED: net.ipv4.ip_forward is 0 on the hub");
        failed.push("forwarding");
    }
    if failed.is_empty() {
        Ok(())
    } else {
        bail!("the setup ran, but {} failed", failed.join(", "))
    }
}

/// Dials the hub over REALITY and VLESS as one of its peers, as a device's agent would.
/// How many times the final check dials before it reports a failure: a new hub's first
/// handshake waits on a live one with its REALITY target, which can take longer than one
/// dial's timeout (`oracle`, 2026-12-22).
const DIAL_ATTEMPTS: usize = 3;

async fn dial(facts: &DialFacts) -> Result<()> {
    let mut last = Ok(());
    for _ in 0..DIAL_ATTEMPTS {
        last = dial_once(facts).await;
        if last.is_ok() {
            break;
        }
    }
    last
}

async fn dial_once(facts: &DialFacts) -> Result<()> {
    let config = TransportConfig {
        reality: RealityExit::new(
            RealityServer {
                address: facts.address,
                port: facts.port,
                server_name: facts.sni.clone(),
                public_key: facts.public_key,
                short_id: facts.short_id.clone(),
            },
            facts.uuid.clone(),
        ),
        cdn: None,
    };
    transport::Client::new(None)
        .check(&config, Exit::Reality)
        .await
        .map_err(Into::into)
}

/// Puts back a backup: the one named, else the newest the host lists. One ssh with a terminal,
/// so sudo asks once.
fn roll_back(ssh: &Ssh<'_>, backup: Option<&str>) -> Result<()> {
    let chosen = match backup {
        Some(backup) => {
            let stamp = backup
                .strip_prefix("/var/backups/groupn/")
                .unwrap_or_default();
            if stamp.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
                bail!("{backup:?} is not a setup backup folder");
            }
            backup.to_owned()
        }
        None => "\"$(groupn-server setup --backups | head -n 1)\"".to_owned(),
    };
    let remote = format!(
        "sudo sh -c 'backup={chosen}; [ -n \"$backup\" ] || {{ echo no setup backup >&2; exit \
         1; }}; groupn-server setup --rollback \"$backup\"'"
    );
    let status = ssh
        .command(io::stdin().is_terminal())
        .arg(remote)
        .status()
        .context("cannot run ssh")?;
    if !status.success() {
        bail!(
            "the rollback on {} did not complete ({status})",
            ssh.destination
        );
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn test_in_sh_hands_sh_the_command_unchanged_through_a_posix_login_shell() {
        let command = "cd /tmp && (printf '%s\\n' 'a b' || echo x); status=$?; echo \"s=$status\"";
        let command = command.replace("\\n", " ");
        let remote = in_sh(&command);
        assert!(remote.starts_with("sh -c '"), "{remote}");
        let output = Command::new("sh").arg("-c").arg(&remote).output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), "a b s=0\n");
    }
}

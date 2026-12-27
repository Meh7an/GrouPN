//! `groupn admin`: admin actions signed with an SSH key (decision 6, M3.3). The agent relays
//! each one to the server companion, which checks the signature and audits it.
//!
//! The key signs through `ssh-keygen -Y sign`: a `.pub` file signs through ssh-agent (security
//! keys ask for a touch), a private key file signs directly, asking for its passphrase.

use std::{
    fs::{DirBuilder, OpenOptions},
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand, ValueEnum};
use contract::{InOverlay, v1};
use shared::{
    AddressLease, AdminAction, CdnPort, CdnSettings, DeviceKind, HostNumber, Overlay, Peer,
    PhoneApp, Timestamp,
    api::{ADMIN_SIGNATURE_NAMESPACE, AdminChallenge, AuditLog},
};

use crate::{
    Client, hub_overlay,
    overlay::{free_hosts, parse_service},
    refused, show,
};

/// The environment variable that names the admin key when `--key` is not given.
const KEY_VARIABLE: &str = "GROUPN_ADMIN_KEY";

#[derive(Debug, Args)]
pub struct AdminArgs {
    /// The admin key: a `.pub` file signs through ssh-agent, a private key file directly.
    /// Defaults to $GROUPN_ADMIN_KEY.
    #[arg(long, global = true)]
    key: Option<PathBuf>,
    /// Signs without asking first.
    #[arg(long, global = true)]
    yes: bool,
    #[command(subcommand)]
    command: AdminCommand,
}

#[derive(Debug, Subcommand)]
enum AdminCommand {
    /// Proves the key and changes nothing; the audit log is then readable for 15 minutes.
    Unlock,
    /// The newest audit log entries; needs an unlock first.
    Audit {
        /// How many entries; the server's default when left out.
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Adds, revokes or moves a peer, or switches a phone's app.
    #[command(subcommand)]
    Peer(PeerCommand),
    /// Saves a peer's bundle: a `.groupn` file for a node or a GrouPN phone, or a sing-box
    /// phone's profiles.
    Bundle {
        name: String,
        /// The folder to write into; files that exist are never overwritten.
        #[arg(long, default_value = ".")]
        out: PathBuf,
        /// Shows a GrouPN phone's bundle as a QR code for its app to scan, and saves nothing.
        #[arg(long)]
        qr: bool,
    },
    /// Replaces the services a peer announces, as `tcp/22=SSH` or `tcp/22=SSH@full` (the level
    /// peers get by default: lan, internet or full); none withdraws them all.
    Services { name: String, services: Vec<String> },
    /// Replaces the names a peer has besides its own, at most 8; none removes them all. Peers are
    /// reached by them as by their own: `groupn names` lists both.
    Names { name: String, names: Vec<String> },
    /// Changes the site REALITY borrows; every device needs its new profile.
    Sni { domain: String },
    /// Sets up, changes or removes the CDN fallback.
    #[command(subcommand)]
    Cdn(CdnCommand),
}

#[derive(Debug, Subcommand)]
enum PeerCommand {
    /// Adds a peer at a free host number, with new keys.
    Add {
        name: String,
        #[arg(long, value_enum)]
        kind: KindArg,
        /// Its host number, 2 to 254, as in 10.66.0.N; the first free one when left out.
        #[arg(long)]
        host: Option<u8>,
        /// A subnet the node publishes; repeat for more.
        #[arg(long = "subnet")]
        subnets: Vec<String>,
        /// The app a phone runs.
        #[arg(long, value_enum, default_value = "sing-box")]
        app: AppArg,
    },
    /// Removes a peer's access for good.
    Revoke { name: String },
    /// Moves a peer to another free host number.
    Readdress { name: String, host: u8 },
    /// Switches a phone between the sing-box app and GrouPN; its keys and address stay, so
    /// switching back undoes it.
    App {
        name: String,
        #[arg(value_enum)]
        app: AppArg,
    },
}

#[derive(Debug, Subcommand)]
enum CdnCommand {
    /// Sets up or changes the CDN fallback.
    Set {
        domain: String,
        /// The origin port: 2053, 2083, 2087, 2096 or 8443.
        #[arg(long)]
        port: u16,
        /// A Cloudflare address or name for clients to dial instead of the domain.
        #[arg(long)]
        edge: Option<String>,
    },
    /// Removes the CDN fallback.
    Off,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum KindArg {
    Node,
    App,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AppArg {
    SingBox,
    Groupn,
}

/// Runs one `groupn admin` command.
///
/// # Errors
/// A value that does not parse, a refusal, or a failed signature.
pub async fn run(client: &mut Client, args: AdminArgs) -> Result<()> {
    let AdminArgs {
        key: key_arg,
        yes,
        command,
    } = args;
    let mut show_qr = false;
    let (action, out) = match command {
        AdminCommand::Audit { limit } => return audit(client, limit).await,
        AdminCommand::Unlock => (AdminAction::Unlock, None),
        AdminCommand::Peer(command) => (peer_action(client, command).await?, None),
        AdminCommand::Bundle { name, out, qr } => {
            show_qr = qr;
            (
                AdminAction::ExportBundle {
                    name: name.parse()?,
                },
                Some(out),
            )
        }
        AdminCommand::Services { name, services } => (
            AdminAction::SetPeerServices {
                name: name.parse()?,
                services: services
                    .iter()
                    .map(|text| parse_service(text))
                    .collect::<Result<_>>()?,
            },
            None,
        ),
        AdminCommand::Names { name, names } => (
            AdminAction::SetPeerNames {
                name: name.parse()?,
                names: names
                    .iter()
                    .map(|name| name.parse())
                    .collect::<Result<_, _>>()?,
            },
            None,
        ),
        AdminCommand::Sni { domain } => (
            AdminAction::SetRealitySni {
                sni: domain.parse()?,
            },
            None,
        ),
        AdminCommand::Cdn(command) => (cdn_action(command)?, None),
    };
    let key = key_arg
        .or_else(|| std::env::var_os(KEY_VARIABLE).map(PathBuf::from))
        .with_context(|| format!("name the admin key with --key or ${KEY_VARIABLE}"))?;
    if needs_confirmation(&action) && !yes && !confirm(&action)? {
        bail!("not signed");
    }
    let exported = match &action {
        AdminAction::ExportBundle { name } => name.to_string(),
        _ => String::new(),
    };
    let overlay = hub_overlay(client).await?;
    let outcome = signed(client, &key, overlay, action).await?;
    if show_qr {
        return show_bundle_qr(outcome, &exported);
    }
    report(outcome, overlay, out.as_deref())
}

fn show_bundle_qr(outcome: v1::AdminOutcome, name: &str) -> Result<()> {
    match outcome.outcome {
        Some(v1::admin_outcome::Outcome::BundleExported(v1::admin_outcome::BundleExported {
            qr: Some(qr),
            ..
        })) => crate::qr::show(&qr, name),
        Some(v1::admin_outcome::Outcome::BundleExported(_)) => {
            bail!("{name} is not a phone running GrouPN; save its bundle without --qr")
        }
        _ => bail!("the agent sent an outcome other than a bundle"),
    }
}

async fn peer_action(client: &mut Client, command: PeerCommand) -> Result<AdminAction> {
    Ok(match command {
        PeerCommand::Add {
            name,
            kind,
            host,
            subnets,
            app,
        } => {
            let kind = match kind {
                KindArg::Node => DeviceKind::Node,
                KindArg::App => DeviceKind::App,
            };
            let app = match app {
                AppArg::SingBox => PhoneApp::SingBox,
                AppArg::Groupn if kind == DeviceKind::App => PhoneApp::Groupn,
                AppArg::Groupn => bail!("--app groupn is for a phone (--kind app)"),
            };
            let subnets = subnets
                .iter()
                .map(|subnet| subnet.parse())
                .collect::<Result<_, _>>()?;
            let host = match host {
                Some(host) => HostNumber::new(host)?,
                None => *free_hosts(client)
                    .await?
                    .first()
                    .context("the server has no free address left")?,
            };
            AdminAction::AddPeer {
                peer: Peer::new(name.parse()?, kind, host, subnets)?.with_phone_app(app),
            }
        }
        PeerCommand::Revoke { name } => AdminAction::RevokePeer {
            name: name.parse()?,
        },
        PeerCommand::Readdress { name, host } => AdminAction::ReaddressPeer {
            name: name.parse()?,
            host: HostNumber::new(host)?,
        },
        PeerCommand::App { name, app } => AdminAction::SetPhoneApp {
            name: name.parse()?,
            app: match app {
                AppArg::SingBox => PhoneApp::SingBox,
                AppArg::Groupn => PhoneApp::Groupn,
            },
        },
    })
}

fn cdn_action(command: CdnCommand) -> Result<AdminAction> {
    let cdn = match command {
        CdnCommand::Set { domain, port, edge } => Some(CdnSettings {
            domain: domain.parse()?,
            origin_port: CdnPort::new(port)?,
            edge: edge.map(|edge| edge.parse()).transpose()?,
        }),
        CdnCommand::Off => None,
    };
    Ok(AdminAction::SetCdn { cdn })
}

/// Changes that cut a device off or reach every device ask first, as the design's
/// destructive confirmation does.
fn needs_confirmation(action: &AdminAction) -> bool {
    matches!(
        action,
        AdminAction::RevokePeer { .. }
            | AdminAction::ReaddressPeer { .. }
            | AdminAction::SetRealitySni { .. }
            | AdminAction::SetCdn { .. }
    )
}

fn confirm(action: &AdminAction) -> Result<bool> {
    eprintln!("{}", serde_json::to_string(action)?);
    if matches!(action, AdminAction::SetRealitySni { .. }) {
        eprintln!(
            "Nodes on REALITY lose the server until they read the new SNI: over the CDN \
             exit, or from a new bundle. Phones need new profiles."
        );
    }
    eprint!("Sign this change? [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// Asks for a challenge, signs its text with `key` and sends the signature.
async fn signed(
    client: &mut Client,
    key: &Path,
    overlay: Overlay,
    action: AdminAction,
) -> Result<v1::AdminOutcome> {
    let request = v1::CreateAdminChallengeRequest {
        action: Some(InOverlay::new(action, overlay).into()),
    };
    let challenge = match client
        .create_admin_challenge(request)
        .await?
        .into_inner()
        .result
    {
        Some(v1::create_admin_challenge_response::Result::Challenge(challenge)) => {
            AdminChallenge::try_from(challenge)
                .context("the agent sent a challenge this build cannot read")?
        }
        Some(v1::create_admin_challenge_response::Result::Error(error)) => {
            return Err(refused(error));
        }
        None => bail!("the agent sent an empty answer"),
    };
    let signature = sign(key, &challenge.message)?;
    let request = v1::RunAdminActionRequest {
        nonce: challenge.nonce.to_string(),
        signature,
    };
    match client.run_admin_action(request).await?.into_inner().result {
        Some(v1::run_admin_action_response::Result::Outcome(outcome)) => Ok(outcome),
        Some(v1::run_admin_action_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// Signs `message` with `ssh-keygen -Y sign` and returns the armored signature.
fn sign(key: &Path, message: &str) -> Result<String> {
    let mut child = Command::new("ssh-keygen")
        .args(["-q", "-Y", "sign", "-n", ADMIN_SIGNATURE_NAMESPACE, "-f"])
        .arg(key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("cannot run ssh-keygen; is OpenSSH installed?")?;
    child
        .stdin
        .take()
        .context("cannot write to ssh-keygen")?
        .write_all(message.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "ssh-keygen could not sign with {} ({})",
            key.display(),
            output.status
        );
    }
    let armored = String::from_utf8(output.stdout)
        .context("ssh-keygen wrote something other than a signature")?
        .replace("\r\n", "\n");
    let signature: shared::api::SshSignature = armored
        .parse()
        .context("ssh-keygen wrote something other than a signature")?;
    Ok(signature.as_str().to_owned())
}

fn report(outcome: v1::AdminOutcome, overlay: Overlay, out: Option<&Path>) -> Result<()> {
    use v1::admin_outcome::Outcome;

    match outcome.outcome.context("the agent sent an empty outcome")? {
        Outcome::Unlocked(_) => println!("unlocked; the audit log is readable for 15 minutes"),
        Outcome::PeerAdded(added) => {
            let peer = Peer::try_from(added.peer.context("the outcome names no peer")?)?;
            println!(
                "added {} ({}) at {}; export its bundle next",
                peer.name(),
                peer.kind(),
                peer.address(overlay)
            );
        }
        Outcome::PeerRevoked(revoked) => println!("revoked {}", revoked.name),
        Outcome::PeerReaddressed(moved) => {
            let lease = AddressLease::try_from(moved.lease.context("the outcome has no lease")?)?;
            println!(
                "moved {} to {}; it needs its new bundle",
                lease.peer,
                lease.address(overlay)
            );
        }
        Outcome::BundleExported(bundle) => {
            let folder = out.unwrap_or(Path::new("."));
            create_folder(folder)?;
            for file in bundle.files {
                println!("wrote {}", write_new(folder, &file)?.display());
            }
        }
        Outcome::PeerServicesSet(set) => println!("set the services of {}", set.name),
        Outcome::PeerNamesSet(set) => println!(
            "set the names of {}; every device learns them within a minute or so",
            set.name
        ),
        Outcome::PhoneAppSet(set) if set.groupn_app => println!(
            "{} now runs GrouPN; show its code with `groupn admin bundle {} --qr`",
            set.name, set.name
        ),
        Outcome::PhoneAppSet(set) => println!("{} now runs the sing-box app", set.name),
        Outcome::SettingsChanged(changed) => {
            println!("changed; every device needs its new profile");
            if let Some(step) = changed.root_step {
                println!("on the hub, as root: {step}");
            }
        }
    }
    Ok(())
}

/// Makes the folder the bundle goes into, with its parents, readable by its owner only when it
/// is new.
fn create_folder(folder: &Path) -> Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(folder)
        .with_context(|| format!("cannot create {}", folder.display()))
}

/// Writes an exported file into `folder`, readable by its owner only, and never over a file
/// that exists.
fn write_new(folder: &Path, file: &v1::ExportedFile) -> Result<PathBuf> {
    let name = Path::new(&file.name)
        .file_name()
        .filter(|name| *name == file.name.as_str())
        .with_context(|| format!("the agent sent a file name with a folder: {}", file.name))?;
    let path = folder.join(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut handle = options
        .open(&path)
        .with_context(|| format!("cannot create {}", path.display()))?;
    handle.write_all(&file.content)?;
    Ok(path)
}

async fn audit(client: &mut Client, limit: Option<u32>) -> Result<()> {
    let request = v1::GetAuditLogRequest {
        limit: limit.unwrap_or(0),
    };
    match client.get_audit_log(request).await?.into_inner().result {
        Some(v1::get_audit_log_response::Result::Log(log)) => {
            let log = AuditLog::try_from(log)
                .context("the agent sent an audit log this build cannot read")?;
            print!("{}", show::audit(&log, Timestamp::now())?);
            Ok(())
        }
        Some(v1::get_audit_log_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_write_new_refuses_a_folder_in_the_name_and_an_existing_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str| v1::ExportedFile {
            name: name.to_owned(),
            content: b"{}".to_vec(),
        };
        assert!(write_new(folder.path(), &file("../escape.json")).is_err());
        let written = write_new(folder.path(), &file("desk-01.groupn")).unwrap();
        assert_eq!(std::fs::read(&written).unwrap(), b"{}");
        assert!(write_new(folder.path(), &file("desk-01.groupn")).is_err());
    }

    #[test]
    fn test_create_folder_makes_missing_parents_and_accepts_an_existing_folder() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("bundles").join("node-2");
        create_folder(&folder).unwrap();
        assert!(folder.is_dir());
        create_folder(&folder).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }
}

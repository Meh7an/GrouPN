//! `groupn`: the agent's command line, on the same contract as the apps (M3.1), for tests and
//! power use. It talks to the local agent service through its pipe or socket.

mod adapters;
mod admin;
mod overlay;
mod profiles;
mod qr;
mod run;
mod setup;
mod show;
mod survey;

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use contract::v1::{self, agent_client::AgentClient};
use ipc::Endpoint;
use shared::{AgentStatus, Overlay, ProfileNames};
use tonic::transport::Channel;

type Client = AgentClient<Channel>;

#[derive(Debug, Parser)]
#[command(
    name = "groupn",
    version,
    about = "Drives the GrouPN agent on this device"
)]
struct Cli {
    /// The agent's pipe (Windows: a name or \\.\pipe\ path) or socket path; the service's by
    /// default.
    #[arg(long, global = true)]
    endpoint: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// The agent's version and contract revision.
    Info,
    /// The current status.
    Status {
        /// Keep printing every change until Ctrl+C.
        #[arg(long)]
        watch: bool,
        /// Print the status as JSON, one object per line.
        #[arg(long)]
        json: bool,
    },
    /// Connects, with this profile and exit or the stored ones.
    Connect {
        profile: Option<ProfileArg>,
        exit: Option<ExitArg>,
    },
    /// Disconnects; always rules and services at the full level keep working.
    Disconnect,
    /// Changes the profile; while connected the tunnel follows at once.
    Profile { profile: ProfileArg },
    /// Changes the exit route; while connected the transport reconnects.
    Exit { exit: ExitArg },
    /// Describes a bundle file without importing it.
    Preview { file: PathBuf },
    /// Imports a bundle file: the first becomes the selected profile, one from a hub already here
    /// replaces that hub's, and any other is added beside them (`groupn profiles`).
    Import {
        file: PathBuf,
        /// The profile to start with.
        #[arg(long, value_enum, default_value = "lan")]
        profile: ProfileArg,
        /// Connect once imported.
        #[arg(long)]
        connect: bool,
        /// The hub profile's name, one DNS label; a new hub is `hub-` and its overlay's octets.
        #[arg(long)]
        name: Option<String>,
    },
    /// The hubs this device has joined, several connected at once: list (the default), connect,
    /// disconnect, select, rename or remove one, by its name.
    Profiles {
        #[command(subcommand)]
        command: Option<profiles::ProfilesCommand>,
    },
    /// Lists, adds, changes or removes routing rules.
    #[command(subcommand)]
    Rules(RulesCommand),
    /// The network adapters and the rule for each: prefer one by number, never use one, or leave
    /// it to the OS's metric; and the applications that prefer adapters of their own.
    #[command(subcommand)]
    Adapters(adapters::AdaptersCommand),
    /// Every peer of the connected hubs with its presence, phones included. A device on several
    /// hubs is one entry with a line for each address.
    Peers {
        /// Print the selected hub's peers as JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// The names this device and its hubs' peers are reached by, each with its address: `nas`,
    /// `nas.groupn.internal`, or `nas.home.groupn.internal` for the one on the hub `home`.
    Names {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// The services the peers announce with their levels, this device's own (`services local`),
    /// or how far a peer's service reaches here (`services level`).
    Services(overlay::ServicesArgs),
    /// This device's overlay address: the free ones, or a move to one.
    #[command(subcommand)]
    Address(overlay::AddressCommand),
    /// Starts an application in the agent's group for the rules of one list (Linux): its traffic,
    /// and its children's, follows the always or never rules for as long as it lives. Without a
    /// flag, the application's own `app:` rule chooses; `groupn run --via-vpn -- firefox`.
    Run(run::RunArgs),
    /// Admin actions, each signed with an SSH key on the server's admin list.
    Admin(admin::AdminArgs),
    /// Saves a diagnostics report to share: status, health, recent events and logs, with keys,
    /// UUIDs, tokens and the server's address taken out.
    Diagnostics {
        /// Where to save it (`-` prints it); its suggested name in this folder by default. An
        /// existing file is never replaced.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Lets this device and others on the same local network reach each other without the hub, or
    /// not; the traffic stays encrypted. `status` shows who is direct. Off, traffic between them
    /// can pause for a few seconds. On Linux, firewall rules that name `groupn` do not cover this
    /// link: name `groupn-d0` as well.
    LanDirect { state: SwitchArg },
    /// Automatic updates: how they stand, on or off for this device, or a check now.
    Update {
        #[command(subcommand)]
        action: Option<UpdateCommand>,
    },
    /// Hub hosts over SSH, through the system `ssh` and its config; needs no agent.
    #[command(subcommand)]
    Hub(HubCommand),
}

#[derive(Debug, Subcommand)]
enum HubCommand {
    /// Surveys a VPS read-only, without root: system, ports 443, 80 and the hub's, web servers,
    /// containers, other VPNs, an existing GrouPN, firewalls, forwarding, sudo and the REALITY
    /// target.
    Survey(survey::SurveyArgs),
    /// Sets up or upgrades a hub on a VPS: surveys it, shows the plan, and on your yes applies
    /// it as root with one sudo, backing up first; then dials the hub from here.
    Setup(Box<setup::SetupArgs>),
}

#[derive(Debug, Subcommand)]
enum UpdateCommand {
    /// The installed version, the newest release, and the last check and install (the default).
    Status,
    /// Installs new releases by themselves (the default).
    On,
    /// Never installs a release by itself; checks still show a newer one.
    Off,
    /// Checks now, and installs a newer release when updates are on; `update` shows the result.
    Check,
}

#[derive(Debug, Subcommand)]
enum RulesCommand {
    /// Both lists, in the order the rules were added.
    List,
    /// Adds an address, a range, a domain, an application (`app:/usr/bin/firefox`) or ports
    /// (`tcp/443`, `udp/50000-65535`) to the end of a list.
    Add {
        list: ListArg,
        value: String,
        /// A domain matches itself only, not its subdomains.
        #[arg(long)]
        exact: bool,
        /// The hub profile an always rule goes through, by name or id; whichever is selected
        /// when left out.
        #[arg(long, value_name = "PROFILE")]
        via: Option<String>,
    },
    /// Replaces a rule: a new value, the other list, another hub profile, or several of them.
    Update {
        /// The rule as listed.
        rule: String,
        /// Its new value; the same value when left out.
        #[arg(long)]
        to: Option<String>,
        /// Its list; the one it is in when left out.
        #[arg(long)]
        list: Option<ListArg>,
        /// The new domain matches itself only.
        #[arg(long)]
        exact: bool,
        /// The hub profile an always rule goes through, by name or id; unchanged when left out.
        #[arg(long, value_name = "PROFILE", conflicts_with = "via_selected")]
        via: Option<String>,
        /// The rule goes through whichever hub profile is selected again.
        #[arg(long)]
        via_selected: bool,
    },
    /// Removes a rule from whichever list holds it.
    Remove { rule: String },
    /// Adds the rules of a rules file (groupn-rules/1 to 5) to the end of their lists, and
    /// sets the adapter rules of its `[adapters]` section and the adapters applications prefer
    /// of its `[app adapters]` section.
    Import {
        file: PathBuf,
        /// Shows what the import would do and changes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Writes both lists, the adapter rules and the adapters applications prefer, as a rules
    /// file, to FILE (never over one that exists) or to stdout.
    Export { file: Option<PathBuf> },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ProfileArg {
    Lan,
    Internet,
    Full,
}

impl From<ProfileArg> for v1::Profile {
    fn from(profile: ProfileArg) -> Self {
        match profile {
            ProfileArg::Lan => Self::Lan,
            ProfileArg::Internet => Self::Internet,
            ProfileArg::Full => Self::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ExitArg {
    Reality,
    Cdn,
}

impl From<ExitArg> for v1::Exit {
    fn from(exit: ExitArg) -> Self {
        match exit {
            ExitArg::Reality => Self::Reality,
            ExitArg::Cdn => Self::Cdn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SwitchArg {
    On,
    Off,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ListArg {
    Always,
    Never,
}

impl From<ListArg> for v1::RuleList {
    fn from(list: ListArg) -> Self {
        match list {
            ListArg::Always => Self::Always,
            ListArg::Never => Self::Never,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("groupn: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    let command = match cli.command {
        Command::Hub(HubCommand::Survey(args)) => return survey::run(args),
        Command::Hub(HubCommand::Setup(args)) => return setup::run(*args).await,
        other => other,
    };
    let endpoint = cli
        .endpoint
        .as_deref()
        .map_or_else(Endpoint::agent, Endpoint::named);
    let channel = ipc::channel(&endpoint)
        .await
        .with_context(|| format!("cannot reach the agent at {endpoint}"));
    let channel = match (channel, &command) {
        (Err(error), Command::Run(args)) => return run::unreachable(args, error),
        (channel, _) => channel?,
    };
    let mut client = Client::new(channel);
    match command {
        Command::Info => info(&mut client).await,
        Command::Status { watch, json } => status(&mut client, watch, json).await,
        Command::Connect { profile, exit } => connect(&mut client, profile, exit).await,
        Command::Disconnect => {
            let answer = client.disconnect(v1::DisconnectRequest {}).await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::disconnect_response::Result::Done(_) => Ok(()),
                v1::disconnect_response::Result::Error(error) => Err(error),
            }))
        }
        Command::Profile { profile } => {
            let request = v1::SetProfileRequest {
                profile: v1::Profile::from(profile).into(),
            };
            let answer = client.set_profile(request).await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::set_profile_response::Result::Done(_) => Ok(()),
                v1::set_profile_response::Result::Error(error) => Err(error),
            }))
        }
        Command::Exit { exit } => {
            let request = v1::SetExitRequest {
                exit: v1::Exit::from(exit).into(),
            };
            let answer = client.set_exit(request).await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::set_exit_response::Result::Done(_) => Ok(()),
                v1::set_exit_response::Result::Error(error) => Err(error),
            }))
        }
        Command::Preview { file } => preview(&mut client, file).await,
        Command::Import {
            file,
            profile,
            connect,
            name,
        } => import(&mut client, file, profile, connect, name).await,
        Command::Profiles { command } => profiles::run(&mut client, command).await,
        Command::Rules(command) => rules(&mut client, command).await,
        Command::Adapters(command) => adapters::run(&mut client, command).await,
        Command::Peers { json } => overlay::peers(&mut client, json).await,
        Command::Names { json } => overlay::names(&mut client, json).await,
        Command::Services(args) => overlay::services(&mut client, args).await,
        Command::Address(command) => overlay::address(&mut client, command).await,
        Command::Run(args) => run::run(&mut client, args).await,
        Command::Admin(args) => admin::run(&mut client, args).await,
        Command::Diagnostics { out } => diagnostics(&mut client, out).await,
        Command::LanDirect { state } => {
            let request = v1::SetLanDirectRequest {
                enabled: state == SwitchArg::On,
            };
            let answer = client.set_lan_direct(request).await?;
            done(answer.into_inner().result.map(|result| match result {
                v1::set_lan_direct_response::Result::Done(_) => Ok(()),
                v1::set_lan_direct_response::Result::Error(error) => Err(error),
            }))
        }
        Command::Update { action } => update(&mut client, action).await,
        Command::Hub(_) => unreachable!("hub commands return before the agent is reached"),
    }
}

async fn update(client: &mut Client, action: Option<UpdateCommand>) -> Result<()> {
    let enabled = match action.unwrap_or(UpdateCommand::Status) {
        UpdateCommand::Status => {
            let answer = client.get_updates(v1::GetUpdatesRequest {}).await?;
            return match answer.into_inner().result {
                Some(v1::get_updates_response::Result::Updates(updates)) => {
                    let tool = env!("CARGO_PKG_VERSION");
                    print!(
                        "{}",
                        show::updates(&updates, tool, shared::Timestamp::now())
                    );
                    Ok(())
                }
                Some(v1::get_updates_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            };
        }
        UpdateCommand::Check => {
            let answer = client
                .check_for_updates(v1::CheckForUpdatesRequest {})
                .await?;
            return done(answer.into_inner().result.map(|result| match result {
                v1::check_for_updates_response::Result::Done(_) => Ok(()),
                v1::check_for_updates_response::Result::Error(error) => Err(error),
            }));
        }
        UpdateCommand::On => true,
        UpdateCommand::Off => false,
    };
    let answer = client
        .set_auto_update(v1::SetAutoUpdateRequest { enabled })
        .await?;
    done(answer.into_inner().result.map(|result| match result {
        v1::set_auto_update_response::Result::Done(_) => Ok(()),
        v1::set_auto_update_response::Result::Error(error) => Err(error),
    }))
}

/// Reads a unary answer that is either done or refused.
fn done(result: Option<Result<(), v1::Error>>) -> Result<()> {
    match result {
        Some(Ok(())) => {
            println!("ok");
            Ok(())
        }
        Some(Err(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// Words a refusal from the agent.
fn refused(error: v1::Error) -> anyhow::Error {
    match contract::Error::try_from(error) {
        Ok(error) => anyhow::anyhow!("refused: {error}"),
        Err(error) => anyhow::anyhow!("refused, with an answer this build cannot read: {error}"),
    }
}

async fn info(client: &mut Client) -> Result<()> {
    let answer = client.get_agent_info(v1::GetAgentInfoRequest {}).await?;
    match answer.into_inner().result {
        Some(v1::get_agent_info_response::Result::Info(info)) => {
            println!(
                "agent {}, contract revision {} (this CLI: {})",
                info.version,
                info.contract_revision,
                contract::CONTRACT_REVISION
            );
            Ok(())
        }
        Some(v1::get_agent_info_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

/// The overlay of the hub this device is on: the /24 of its own address in the agent's status,
/// the default before a profile is imported.
///
/// # Errors
/// When the agent sends no status or one this build cannot read.
async fn hub_overlay(client: &mut Client) -> Result<Overlay> {
    let mut stream = client
        .watch_status(v1::WatchStatusRequest {})
        .await?
        .into_inner();
    let status = stream
        .message()
        .await?
        .and_then(|message| message.status)
        .context("the agent sent no status")?;
    let status =
        AgentStatus::try_from(status).context("the agent sent a status this build cannot read")?;
    Ok(status.address.map_or(Overlay::DEFAULT, Overlay::containing))
}

async fn status(client: &mut Client, watch: bool, json: bool) -> Result<()> {
    let mut stream = client
        .watch_status(v1::WatchStatusRequest {})
        .await?
        .into_inner();
    let mut first = true;
    while let Some(message) = stream.message().await? {
        let status = message
            .status
            .context("the agent sent a message with no status")?;
        let status = AgentStatus::try_from(status)
            .context("the agent sent a status this build cannot read")?;
        if json {
            println!("{}", serde_json::to_string(&status)?);
        } else {
            if !first {
                println!();
            }
            print!("{}", show::status(&status, shared::Timestamp::now()));
        }
        first = false;
        if !watch {
            return Ok(());
        }
    }
    bail!("the agent ended the status stream")
}

async fn connect(
    client: &mut Client,
    profile: Option<ProfileArg>,
    exit: Option<ExitArg>,
) -> Result<()> {
    let selection = match (profile, exit) {
        (None, None) => None,
        (Some(profile), exit) => Some(v1::Selection {
            profile: v1::Profile::from(profile).into(),
            exit: v1::Exit::from(exit.unwrap_or(ExitArg::Reality)).into(),
        }),
        (None, Some(_)) => bail!("name the profile too, as in: connect lan cdn"),
    };
    let answer = client.connect(v1::ConnectRequest { selection }).await?;
    done(answer.into_inner().result.map(|result| match result {
        v1::connect_response::Result::Done(_) => Ok(()),
        v1::connect_response::Result::Error(error) => Err(error),
    }))
}

fn read_file(file: &PathBuf) -> Result<Vec<u8>> {
    std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))
}

async fn preview(client: &mut Client, file: PathBuf) -> Result<()> {
    let bundle = read_file(&file)?;
    let answer = client
        .preview_bundle(v1::PreviewBundleRequest { bundle })
        .await?;
    match answer.into_inner().result {
        Some(v1::preview_bundle_response::Result::Summary(summary)) => {
            print!("{}", show::bundle(summary)?);
            Ok(())
        }
        Some(v1::preview_bundle_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn import(
    client: &mut Client,
    file: PathBuf,
    profile: ProfileArg,
    connect: bool,
    name: Option<String>,
) -> Result<()> {
    let request = v1::ImportBundleRequest {
        bundle: read_file(&file)?,
        start_profile: v1::Profile::from(profile).into(),
        connect,
        name,
    };
    let answer = client.import_bundle(request).await?;
    match answer.into_inner().result {
        Some(v1::import_bundle_response::Result::Summary(summary)) => {
            print!("imported\n{}", show::bundle(summary)?);
            Ok(())
        }
        Some(v1::import_bundle_response::Result::Error(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

async fn rules(client: &mut Client, command: RulesCommand) -> Result<()> {
    match command {
        RulesCommand::List => {
            let answer = client.list_rules(v1::ListRulesRequest {}).await?;
            match answer.into_inner().result {
                Some(v1::list_rules_response::Result::Rules(rules)) => {
                    let rules = shared::RuleLists::try_from(rules)
                        .context("the agent sent rules this build cannot read")?;
                    let has_apps = rules.app_counts().total() > 0;
                    let status = if has_apps {
                        app_rule_status(client).await
                    } else {
                        None
                    };
                    let names = if rules.entries().any(|entry| entry.via.is_some()) {
                        profiles::names(client).await?
                    } else {
                        ProfileNames::default()
                    };
                    print!("{}", show::rules(&rules, status.as_ref(), &names));
                    Ok(())
                }
                Some(v1::list_rules_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            }
        }
        RulesCommand::Add {
            list,
            value,
            exact,
            via,
        } => {
            let request = v1::AddRuleRequest {
                list: v1::RuleList::from(list).into(),
                value,
                domain_match: domain_match(exact).into(),
                profile: via,
            };
            let answer = client.add_rule(request).await?;
            stored(answer.into_inner().result.map(|result| match result {
                v1::add_rule_response::Result::Rule(rule) => Ok(rule),
                v1::add_rule_response::Result::Error(error) => Err(error),
            }))
        }
        RulesCommand::Update {
            rule,
            to,
            list,
            exact,
            via,
            via_selected,
        } => {
            let (old, current) = listed_rule(client, &rule).await?;
            let request = v1::UpdateRuleRequest {
                list: v1::RuleList::from(list.unwrap_or(current)).into(),
                value: to.unwrap_or(rule),
                domain_match: domain_match(exact).into(),
                rule: Some(old),
                // Empty asks for the selected profile; unset keeps the rule's.
                profile: via.or_else(|| via_selected.then(String::new)),
            };
            let answer = client.update_rule(request).await?;
            stored(answer.into_inner().result.map(|result| match result {
                v1::update_rule_response::Result::Rule(rule) => Ok(rule),
                v1::update_rule_response::Result::Error(error) => Err(error),
            }))
        }
        RulesCommand::Remove { rule } => {
            let (old, _) = listed_rule(client, &rule).await?;
            let answer = client
                .remove_rule(v1::RemoveRuleRequest { rule: Some(old) })
                .await?;
            match answer.into_inner().result {
                Some(v1::remove_rule_response::Result::RemovedFrom(_)) => {
                    println!("removed {rule}");
                    Ok(())
                }
                Some(v1::remove_rule_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            }
        }
        RulesCommand::Import { file, dry_run } => {
            let request = v1::ImportRulesRequest {
                content: read_file(&file)?,
                dry_run,
            };
            let answer = client.import_rules(request).await?;
            match answer.into_inner().result {
                Some(v1::import_rules_response::Result::Report(report)) => {
                    let adapters = report.adapters_applied;
                    let exceptions = report.exceptions_applied;
                    let report = contract::RuleImport::try_from(report)
                        .context("the agent sent a report this build cannot read")?;
                    print!(
                        "{}",
                        show::rule_import(&report, adapters, exceptions, dry_run)
                    );
                    Ok(())
                }
                Some(v1::import_rules_response::Result::Error(error)) => Err(refused(error)),
                None => bail!("the agent sent an empty answer"),
            }
        }
        RulesCommand::Export { file } => {
            let answer = client.export_rules(v1::ExportRulesRequest {}).await?;
            let exported = match answer.into_inner().result {
                Some(v1::export_rules_response::Result::File(exported)) => exported,
                Some(v1::export_rules_response::Result::Error(error)) => {
                    return Err(refused(error));
                }
                None => bail!("the agent sent an empty answer"),
            };
            let Some(path) = file else {
                std::io::stdout().write_all(&exported.content)?;
                return Ok(());
            };
            write_new(&path, &exported.content)?;
            println!("exported to {}", path.display());
            Ok(())
        }
    }
}

/// Writes `content` to a new file at `path`, never over one that exists.
fn write_new(path: &Path, content: &[u8]) -> Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut handle| handle.write_all(content))
        .with_context(|| format!("cannot create {}", path.display()))
}

/// Saves the agent's diagnostics report, already redacted, to `out` (`-` for stdout) or to its
/// suggested name in this folder.
async fn diagnostics(client: &mut Client, out: Option<PathBuf>) -> Result<()> {
    let request = v1::ExportDiagnosticsRequest {
        client: format!("groupn {}", env!("CARGO_PKG_VERSION")),
    };
    let answer = client.export_diagnostics(request).await?;
    let report = match answer.into_inner().result {
        Some(v1::export_diagnostics_response::Result::Report(report)) => report,
        Some(v1::export_diagnostics_response::Result::Error(error)) => {
            return Err(refused(error));
        }
        None => bail!("the agent sent an empty answer"),
    };
    let path = out.unwrap_or_else(|| PathBuf::from(&report.file_name));
    if path.as_os_str() == "-" {
        print!("{}", report.text);
        return Ok(());
    }
    write_new(&path, report.text.as_bytes())?;
    println!("saved to {}", path.display());
    Ok(())
}

/// How far the agent enforces application rules, and which of them it cannot, from its status;
/// `None` when it cannot be read.
async fn app_rule_status(client: &mut Client) -> Option<shared::AppRuleStatus> {
    let mut stream = client
        .watch_status(v1::WatchStatusRequest {})
        .await
        .ok()?
        .into_inner();
    let status = stream.message().await.ok()??.status?;
    AgentStatus::try_from(status)
        .ok()
        .map(|status| status.app_rules)
}

fn domain_match(exact: bool) -> v1::DomainMatch {
    if exact {
        v1::DomainMatch::Exact
    } else {
        v1::DomainMatch::WithSubdomains
    }
}

/// Finds a rule by its text as `rules list` prints it, so a domain's match need not be given.
async fn listed_rule(client: &mut Client, text: &str) -> Result<(v1::RoutingRule, ListArg)> {
    let answer = client.list_rules(v1::ListRulesRequest {}).await?;
    let rules = match answer.into_inner().result {
        Some(v1::list_rules_response::Result::Rules(rules)) => {
            shared::RuleLists::try_from(rules)
                .context("the agent sent rules this build cannot read")?
        }
        Some(v1::list_rules_response::Result::Error(error)) => return Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    };
    for (kind, list) in [
        (shared::RuleListKind::Always, ListArg::Always),
        (shared::RuleListKind::Never, ListArg::Never),
    ] {
        if let Some(rule) = rules
            .list(kind)
            .iter()
            .find(|rule| show::rule(rule) == text)
        {
            return Ok((rule.clone().into(), list));
        }
    }
    bail!("no list holds {text}; `groupn rules list` shows them")
}

/// Prints the rule as the agent stored it.
fn stored(result: Option<Result<v1::RoutingRule, v1::Error>>) -> Result<()> {
    match result {
        Some(Ok(rule)) => {
            let rule = shared::RoutingRule::try_from(rule)
                .context("the agent sent a rule this build cannot read")?;
            println!("stored {}", show::rule(&rule));
            Ok(())
        }
        Some(Err(error)) => Err(refused(error)),
        None => bail!("the agent sent an empty answer"),
    }
}

#[cfg(test)]
mod tests {
    use contract::AgentError;

    use super::*;

    fn answer(error: AgentError) -> v1::Error {
        contract::InOverlay::new(contract::Error::Agent(error), Overlay::DEFAULT).into()
    }

    #[test]
    fn test_a_rules_change_the_agent_could_not_apply_is_printed_with_its_reason() {
        let error = refused(answer(AgentError::ApplyFailed {
            detail: "could not apply the rules: nft is not installed; the previous rules are back"
                .to_owned(),
        }));

        assert_eq!(
            format!("groupn: {error:#}"),
            "groupn: refused: could not apply the rules: nft is not installed; the previous \
             rules are back"
        );
    }

    #[test]
    fn test_a_plain_agent_failure_keeps_its_short_text() {
        let error = refused(answer(AgentError::AgentFailure));

        assert_eq!(error.to_string(), "refused: the agent failed");
    }
}

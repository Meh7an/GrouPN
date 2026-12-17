//! `groupn-server`: the companion on the hub, its one-time import of gen.py's state, the
//! check that the installed server files are what the database renders, the admin key list,
//! the CDN fallback's root-only unit, the hub server's own files for a local copy, the
//! switch between the two engines (sing-box and `groupn-hub`), and the first setup of a new hub.

use std::{
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use server::{
    admin,
    db::{self, repo},
    engine::Engine,
    host::{Host, RootedHost},
    import,
    init::{self, PeerSpec},
    render, settings, switch,
};
use shared::{DomainName, KeyFingerprint, Timestamp, api::SERVER_SOCKET};

const DEFAULT_DB: &str = "/var/lib/groupn/server.db";

#[derive(Debug, Parser)]
#[command(name = "groupn-server", about = "GrouPN's server companion")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Serves the API to the overlay's peers (on the hub, Linux only).
    Serve {
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        #[arg(long, default_value_t = SocketAddr::V4(SERVER_SOCKET))]
        listen: SocketAddr,
    },
    /// Imports gen.py's state.json and edit block into an empty database, once. Nothing is
    /// kept unless the rendering equals the installed server files.
    Import {
        /// The edit block: the settings and CLIENTS, in the golden cases' input.json shape.
        #[arg(long)]
        input: PathBuf,
        /// gen.py's out/state.json.
        #[arg(long)]
        state: PathBuf,
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        /// Reads the installed files from a local copy of the hub (`<root>/etc/...`).
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Compares the installed server files with the database's rendering for the engine the
    /// marker names, and says which; exits 1 when any differs. Prints file names only.
    Check {
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        /// Reads the installed files from a local copy of the hub (`<root>/etc/...`).
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// The keys that may sign admin actions; changed only here, as root on the hub.
    AdminKey {
        #[command(subcommand)]
        command: AdminKeyCommand,
        #[arg(long, default_value = DEFAULT_DB, global = true)]
        db: PathBuf,
    },
    /// Writes the hub server's own config and unit (`groupn-hub`, which replaces sing-box) into
    /// a local copy of the hub (`<root>/etc/...`), for a lab hub or a review. The live hub keeps
    /// sing-box until the switch-over.
    RenderHub {
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        #[arg(long)]
        root: PathBuf,
    },
    /// Moves the hub to the other engine, sing-box or the hub server (`groupn-hub`), and back:
    /// the one way to change engine. Run as root on the hub. Everything is checked before
    /// anything is stopped; if the new engine does not come up, the old one is restored.
    Switch {
        /// The engine to run: `hub` or `sing-box`.
        #[arg(long)]
        to: Engine,
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        /// Prints the steps and what must hold, and changes nothing; needs no root.
        #[arg(long)]
        plan: bool,
    },
    /// Sets up a new hub from the release package, with the hub server as its engine, and
    /// starts it. Run as root on a machine with the package installed and no hub yet; it
    /// refuses to touch a hub that exists. Needs at least one --peer.
    Init {
        /// The hub's public IPv4 address, which every device dials.
        #[arg(long)]
        address: Ipv4Addr,
        /// The real TLS 1.3 site REALITY borrows.
        #[arg(long, default_value = "www.microsoft.com")]
        sni: DomainName,
        #[arg(long, default_value_t = 60000)]
        node_mtu: u16,
        #[arg(long, default_value_t = 9000)]
        app_mtu: u16,
        /// A device to add, with its overlay host number (2-254): `lab-01:node:2`,
        /// `phone-03:app:3` for the sing-box app or `phone-04:android:4` for GrouPN's Android
        /// app. Repeat for each device.
        #[arg(long = "peer", value_name = "NAME:node|app|android:HOST")]
        peers: Vec<PeerSpec>,
        /// A file holding an OpenSSH public key (ssh-ed25519 or sk-ssh-ed25519@openssh.com)
        /// that may sign admin actions. Repeat for each key.
        #[arg(long = "admin-key", value_name = "FILE")]
        admin_keys: Vec<PathBuf>,
        /// Where the devices' bundles go; it must not exist yet, and is made readable by root
        /// only.
        #[arg(long, default_value = "./groupn-bundles")]
        bundles: PathBuf,
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        /// Sets everything up but does not enable or start the units.
        #[arg(long)]
        no_start: bool,
        /// Validates the options, runs the checks that only read the hub, and prints what they
        /// found with the steps; changes nothing. Exits 1, and prints no plan, for an invalid
        /// option; exits 1 after the plan when a check failed. Needs root only where a read
        /// does.
        #[arg(long)]
        plan: bool,
    },
    /// Installs the CDN fallback's firewall unit, which the companion cannot write itself,
    /// once the CDN fallback is on. Then: systemctl daemon-reload and enable --now.
    InstallCdnUnit {
        #[arg(long, default_value = DEFAULT_DB)]
        db: PathBuf,
        /// Writes into a local copy of the hub (`<root>/etc/...`).
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum AdminKeyCommand {
    /// Adds the OpenSSH public key in FILE (ssh-ed25519 or sk-ssh-ed25519@openssh.com).
    Add { file: PathBuf },
    /// Lists the keys: fingerprint, algorithm, comment, when added.
    List,
    /// Removes the key with this fingerprint (`SHA256:...`); the audit log keeps its copy.
    Remove { fingerprint: KeyFingerprint },
}

fn main() -> Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .init();
    match Cli::parse().command {
        Command::Serve { db, listen } => {
            serve(&existing(&db)?, listen)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Import {
            input,
            state,
            db,
            root,
        } => match root {
            Some(root) => import_on(&RootedHost::new(root), &input, &state, &db),
            None => import_on(&hub()?, &input, &state, &db),
        },
        Command::Check { db, root } => {
            let db = existing(&db)?;
            match root {
                Some(root) => check_on(&RootedHost::new(root), &db),
                None => check_on(&hub()?, &db),
            }
        }
        Command::AdminKey { command, db } => admin_key(command, &existing(&db)?),
        Command::RenderHub { db, root } => render_hub(&root, &existing(&db)?),
        Command::Switch { to, db, plan } => switch_engine(&hub()?, to, &db, plan),
        Command::Init {
            address,
            sni,
            node_mtu,
            app_mtu,
            peers,
            admin_keys,
            bundles,
            db,
            no_start,
            plan,
        } => {
            let admin_keys = admin_keys
                .iter()
                .map(|file| {
                    fs::read_to_string(file)
                        .with_context(|| format!("cannot read the admin key {}", file.display()))
                })
                .collect::<Result<Vec<_>>>()?;
            let options = init::Options {
                address,
                sni,
                node_mtu,
                app_mtu,
                peers,
                admin_keys,
                bundles,
                start: !no_start,
            };
            init_hub(&options, &db, plan)
        }
        Command::InstallCdnUnit { db, root } => {
            let db = existing(&db)?;
            match root {
                Some(root) => install_cdn_unit(&RootedHost::new(root), &db),
                None => install_cdn_unit(&hub()?, &db),
            }
        }
    }
}

fn admin_key(command: AdminKeyCommand, db: &Path) -> Result<ExitCode> {
    let mut conn = db::open(db).with_context(|| format!("cannot open {}", db.display()))?;
    match command {
        AdminKeyCommand::Add { file } => {
            let line = fs::read_to_string(&file)
                .with_context(|| format!("cannot read {}", file.display()))?;
            let key = admin::add_admin_key(&mut conn, &line, Timestamp::now())?;
            tracing::info!("admin key added: {}", key.fingerprint);
            println!("added {} {}", key.fingerprint, key.comment);
        }
        AdminKeyCommand::List => {
            for stored in repo::admin_keys(&mut conn)? {
                let key = stored.key;
                println!(
                    "{}\t{}\t{}\tadded {}",
                    key.fingerprint,
                    key.algorithm.as_str(),
                    key.comment,
                    stored.added_at.unix_seconds()
                );
            }
        }
        AdminKeyCommand::Remove { fingerprint } => {
            if !repo::remove_admin_key(&mut conn, fingerprint)? {
                bail!("{fingerprint} is not on the admin list");
            }
            tracing::info!("admin key removed: {fingerprint}");
            println!("removed {fingerprint}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn switch_engine(host: &impl Host, to: Engine, db: &Path, plan: bool) -> Result<ExitCode> {
    if plan {
        for line in switch::plan(Engine::read(host)?, to) {
            println!("{line}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let db = existing(db)?;
    let mut conn = db::open(&db).with_context(|| format!("cannot open {}", db.display()))?;
    switch::switch(&mut conn, host, to, switch::Patience::ready(), &|line| {
        println!("{line}")
    })?;
    Ok(ExitCode::SUCCESS)
}

fn init_hub(options: &init::Options, db: &Path, plan: bool) -> Result<ExitCode> {
    if plan {
        let plan = init::plan(db, &hub()?, options)?;
        for line in &plan.lines {
            println!("{line}");
        }
        return Ok(if plan.refused {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }
    init::init(
        db,
        &hub()?,
        options,
        Timestamp::now(),
        switch::Patience::ready(),
        &|line| println!("{line}"),
    )?;
    Ok(ExitCode::SUCCESS)
}

fn install_cdn_unit(host: &impl Host, db: &Path) -> Result<ExitCode> {
    let mut conn = db::open(db).with_context(|| format!("cannot open {}", db.display()))?;
    let engine = Engine::read(host)?;
    let files = render::server_files(host, &render::deployment(&mut conn)?, engine)?;
    let Some(unit) = files.iter().find(|file| file.path == settings::CDN_UNIT) else {
        bail!("the CDN fallback is off, so there is no unit to install");
    };
    let installed = render::installed_path(&unit.path)
        .with_context(|| format!("{} has no installed path", unit.path))?;
    host.write_file(Path::new(installed), unit.contents.as_bytes(), unit.mode)?;
    println!(
        "installed {installed}; now run: systemctl daemon-reload && systemctl enable --now cdn-firewall.service"
    );
    Ok(ExitCode::SUCCESS)
}

fn render_hub(root: &Path, db: &Path) -> Result<ExitCode> {
    let mut conn = db::open(db).with_context(|| format!("cannot open {}", db.display()))?;
    let host = RootedHost::new(root.to_owned());
    for (file, installed) in render::hub_files(&host, &render::deployment(&mut conn)?)? {
        if let Some(parent) = root.join(installed.trim_start_matches('/')).parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        host.write_file(Path::new(installed), file.contents.as_bytes(), file.mode)?;
        println!("wrote {installed}");
    }
    Ok(ExitCode::SUCCESS)
}

fn import_on(host: &impl Host, input: &Path, state: &Path, db: &Path) -> Result<ExitCode> {
    let input =
        fs::read_to_string(input).with_context(|| format!("cannot read {}", input.display()))?;
    let state =
        fs::read_to_string(state).with_context(|| format!("cannot read {}", state.display()))?;
    let mut conn = db::open(db).with_context(|| format!("cannot open {}", db.display()))?;
    let report = import::import(&mut conn, host, &input, &state, Timestamp::now())?;
    let names = |names: &[shared::PeerName]| {
        names
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "imported {} peers: {}",
        report.peers.len(),
        names(&report.peers)
    );
    if !report.orphans.is_empty() {
        println!(
            "not imported (gone from CLIENTS): {}",
            names(&report.orphans)
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn check_on(host: &impl Host, db: &Path) -> Result<ExitCode> {
    let mut conn = db::open(db).with_context(|| format!("cannot open {}", db.display()))?;
    let engine = Engine::read(host)?;
    let files = render::server_files(host, &render::deployment(&mut conn)?, engine)?;
    let mismatches = render::compare_installed(host, &files)?;
    println!("comparing against the {engine} engine");
    for mismatch in &mismatches {
        println!("{:?}\t{}", mismatch.drift, mismatch.path);
    }
    if mismatches.is_empty() {
        println!(
            "the {} installed server files equal the rendering",
            files.len()
        );
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::FAILURE)
    }
}

/// Refuses a database path that does not exist, instead of creating an empty database there.
fn existing(db: &Path) -> Result<PathBuf> {
    if !db.is_file() {
        bail!("{} does not exist; run the import first", db.display());
    }
    Ok(db.to_owned())
}

#[cfg(unix)]
fn hub() -> Result<server::host::SystemHost> {
    Ok(server::host::SystemHost)
}

#[cfg(not(unix))]
fn hub() -> Result<RootedHost> {
    bail!("only the hub has the installed files; pass --root with a copy of them")
}

#[cfg(target_os = "linux")]
fn serve(db: &Path, listen: SocketAddr) -> Result<()> {
    use server::{api, host::SystemHost};
    use tokio::{
        net::TcpListener,
        signal::unix::{SignalKind, signal},
    };

    const POOL_SIZE: u32 = 4;

    let runtime = tokio::runtime::Runtime::new().context("cannot start the runtime")?;
    runtime.block_on(async {
        let pool = db::open_pool(db, POOL_SIZE)
            .with_context(|| format!("cannot open {}", db.display()))?;
        let state = api::AppState::new(pool, SystemHost, api::APPLY_DELAY);
        match state.check_installed().await {
            Ok(()) => tracing::info!("the installed server files equal the database"),
            Err(error) => tracing::error!("changes are refused until this is fixed: {error:#}"),
        }
        tokio::spawn(state.clone().run_probes(api::PROBE_INTERVAL));
        let listener = TcpListener::bind(listen)
            .await
            .with_context(|| format!("cannot listen on {listen}"))?;
        let mut terminate = signal(SignalKind::terminate()).context("cannot watch SIGTERM")?;
        let shutdown = async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            tracing::info!("stopping");
        };
        tracing::info!("serving on {listen}");
        api::serve(listener, state, shutdown).await?;
        Ok(())
    })
}

#[cfg(not(target_os = "linux"))]
fn serve(_db: &Path, _listen: SocketAddr) -> Result<()> {
    bail!("the companion serves on the hub only (Linux)")
}

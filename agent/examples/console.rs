//! Drives the real agent from a console on Windows, Linux and macOS, until the CLI exists (M3.1).
//! It connects, so it runs elevated (as root on Linux and macOS) and changes routes, DNS and
//! adapters; `quit`, Ctrl+C or `--max-secs` takes it all back.
//!
//! ```text
//! console --profile <profile.json> [--wireguard <dll>] [--wintun <dll>]
//!         [--wireguard-go <binary>] [--max-secs <n>]
//! ```
//!
//! Commands, also from a redirected file: `connect <lan|internet|full> [reality|cdn]`,
//! `select <...>`, `always <rule>`, `wait <secs>`, `disconnect`, `status`, `quit` (or the end of
//! the input). The DLLs (Windows only) and wireguard-go (macOS only) default to the folder of the
//! program.

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod console {
    use std::{error::Error, fs, path::PathBuf, process::ExitCode, time::Duration};

    use agent::{
        Agent, AgentHandle, Parts, Settings as AgentSettings, VpnExit, parts::SystemClock,
        relay_events, relay_network_changes, relay_router_events,
    };
    #[cfg(target_os = "linux")]
    use backend::linux::{LinuxProbe, Settings, TunPlatform, WireGuard};
    #[cfg(target_os = "macos")]
    use backend::macos::{MacProbe, Settings, TunPlatform, WireGuard, WireGuardSettings};
    #[cfg(windows)]
    use backend::windows::{Settings, TunPlatform, WindowsProbe, WireGuard};
    use shared::{
        ClientProfile, DomainMatch, Exit, Profile, RoutingRule, RuleListKind, RuleLists, Selection,
    };
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        sync::mpsc,
        time::{sleep, timeout},
    };
    use transport::Client;

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    struct Args {
        profile: PathBuf,
        #[cfg(windows)]
        wireguard: PathBuf,
        #[cfg(windows)]
        wintun: PathBuf,
        #[cfg(target_os = "macos")]
        wireguard_go: PathBuf,
        max: Option<Duration>,
    }

    fn args() -> Result<Args> {
        #[cfg(any(windows, target_os = "macos"))]
        let folder = std::env::current_exe()?
            .parent()
            .ok_or("the program has no folder")?
            .to_owned();
        let mut profile = None;
        #[cfg(windows)]
        let mut wireguard = folder.join("wireguard.dll");
        #[cfg(windows)]
        let mut wintun = folder.join("wintun.dll");
        #[cfg(target_os = "macos")]
        let mut wireguard_go = folder.join("wireguard-go");
        let mut max = None;
        let mut args = std::env::args().skip(1);
        while let Some(name) = args.next() {
            let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
            match name.as_str() {
                "--profile" => profile = Some(PathBuf::from(value)),
                #[cfg(windows)]
                "--wireguard" => wireguard = PathBuf::from(value),
                #[cfg(windows)]
                "--wintun" => wintun = PathBuf::from(value),
                #[cfg(target_os = "macos")]
                "--wireguard-go" => wireguard_go = PathBuf::from(value),
                "--max-secs" => max = Some(Duration::from_secs(value.parse()?)),
                _ => return Err(format!("unknown option {name}").into()),
            }
        }
        Ok(Args {
            profile: profile.ok_or("--profile is needed")?,
            #[cfg(windows)]
            wireguard,
            #[cfg(windows)]
            wintun,
            #[cfg(target_os = "macos")]
            wireguard_go,
            max,
        })
    }

    pub async fn main() -> ExitCode {
        tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .with_writer(std::io::stderr)
            .init();
        match run().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::FAILURE
            }
        }
    }

    async fn run() -> Result<()> {
        let args = args()?;
        let profile: ClientProfile = serde_json::from_slice(&fs::read(&args.profile)?)?;

        let (transport_events, transport_received) = mpsc::channel(16);
        let client = Client::new(Some(transport_events));
        let (router_events, router_received) = mpsc::channel(16);
        #[cfg(target_os = "macos")]
        let (platform, tunnel, probe) = os_parts(&args, router_events.clone()).await?;
        #[cfg(not(target_os = "macos"))]
        let (platform, tunnel, probe) = os_parts(&args).await?;
        let router = router::Router::new(platform, VpnExit::new(client.clone()), router_events);
        let network_changes = router.physical_changes();
        let (agent, handle) = Agent::new(
            Parts {
                transport: client,
                router,
                tunnel,
                probe,
                clock: SystemClock,
            },
            AgentSettings::default(),
        );
        tokio::spawn(relay_events(transport_received, handle.signals()));
        tokio::spawn(relay_router_events(router_received, handle.signals()));
        tokio::spawn(relay_network_changes(network_changes, handle.signals()));
        let running = tokio::spawn(agent.run());

        let first = Selection {
            profile: Profile::Lan,
            exit: Exit::Reality,
        };
        handle.import(profile, first).await?;
        eprintln!("ready");
        tokio::select! {
            result = commands(&handle) => result?,
            _ = tokio::signal::ctrl_c() => eprintln!("stopping"),
            () = stop_after(args.max) => eprintln!("the time is over, stopping"),
        }
        handle.disconnect().await?;
        drop(handle);
        timeout(Duration::from_secs(30), running).await??;
        eprintln!("stopped");
        Ok(())
    }

    #[cfg(windows)]
    async fn os_parts(args: &Args) -> Result<(TunPlatform, WireGuard, WindowsProbe)> {
        let data = std::env::var_os("ProgramData").ok_or("ProgramData is not set")?;
        let platform = TunPlatform::new(Settings {
            wintun: args.wintun.clone(),
            state_file: PathBuf::from(data).join("GrouPN").join("routes"),
            keeper: None,
        })?;
        Ok((
            platform,
            WireGuard::new(args.wireguard.clone(), None),
            WindowsProbe::new(),
        ))
    }

    /// The WireGuard link outlives a crash, so a link left up is swept before anything starts.
    #[cfg(target_os = "linux")]
    async fn os_parts(_args: &Args) -> Result<(TunPlatform, WireGuard, LinuxProbe)> {
        let platform = TunPlatform::new(Settings {
            state_file: PathBuf::from("/run/groupn/routes"),
            peer_naming: router::PeerNaming::RouterFullOnly,
        })
        .await?;
        let wireguard = WireGuard::new();
        wireguard.sweep().await?;
        Ok((platform, wireguard, LinuxProbe::new()))
    }

    /// A crash leaves wireguard-go running with the key, so it is swept before anything starts.
    /// Its stops reach the agent as the router's `TunLost`.
    #[cfg(target_os = "macos")]
    async fn os_parts(
        args: &Args,
        events: mpsc::Sender<router::Event>,
    ) -> Result<(TunPlatform, WireGuard, MacProbe)> {
        let state = PathBuf::from("/var/run/groupn");
        let platform = TunPlatform::new(Settings {
            state_file: state.join("routes"),
        })
        .await?;
        let wireguard = WireGuard::new(
            WireGuardSettings {
                program: args.wireguard_go.clone(),
                state_dir: state,
                log_file: PathBuf::from("/Library/Logs/GrouPN/wireguard-go.log"),
            },
            events,
        );
        wireguard.sweep().await?;
        Ok((platform, wireguard, MacProbe::new()))
    }

    async fn stop_after(limit: Option<Duration>) {
        match limit {
            Some(limit) => sleep(limit).await,
            None => std::future::pending().await,
        }
    }

    async fn commands(handle: &AgentHandle) -> Result<()> {
        let mut lines = BufReader::new(tokio::io::stdin()).lines();
        let mut rules = RuleLists::new();
        while let Some(line) = lines.next_line().await? {
            let words: Vec<&str> = line.split_whitespace().collect();
            let done = match words.as_slice() {
                ["quit"] => return Ok(()),
                ["status"] => {
                    println!("{:#?}", handle.status().borrow());
                    Ok(())
                }
                ["wait", secs] => match secs.parse() {
                    Ok(secs) => {
                        sleep(Duration::from_secs(secs)).await;
                        Ok(())
                    }
                    Err(_) => Err("expected a number of seconds".into()),
                },
                ["disconnect"] => handle.disconnect().await.map_err(Into::into),
                ["always", rule] => always(handle, &mut rules, rule).await,
                ["connect", rest @ ..] => match selection(rest) {
                    Ok(selection) => handle.connect(Some(selection)).await.map_err(Into::into),
                    Err(error) => Err(error),
                },
                ["select", rest @ ..] => match selection(rest) {
                    Ok(selection) => handle.select(selection).await.map_err(Into::into),
                    Err(error) => Err(error),
                },
                [] => Ok(()),
                _ => Err("unknown command".into()),
            };
            match done {
                Ok(()) => println!("ok"),
                Err(error) => println!("failed: {error}"),
            }
        }
        Ok(())
    }

    async fn always(handle: &AgentHandle, rules: &mut RuleLists, rule: &str) -> Result<()> {
        let rule = RoutingRule::parse(rule, DomainMatch::WithSubdomains)?;
        rules.add(RuleListKind::Always, rule)?;
        handle.set_rules(rules.clone()).await?;
        Ok(())
    }

    fn selection(words: &[&str]) -> Result<Selection> {
        let profile = match words.first() {
            Some(&"lan") => Profile::Lan,
            Some(&"internet") => Profile::Internet,
            Some(&"full") => Profile::Full,
            _ => return Err("expected lan, internet or full".into()),
        };
        let exit = match words.get(1) {
            None | Some(&"reality") => Exit::Reality,
            Some(&"cdn") => Exit::Cdn,
            Some(_) => return Err("expected reality or cdn".into()),
        };
        Ok(Selection { profile, exit })
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn main() -> std::process::ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    runtime.block_on(console::main())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("the console is for Windows, Linux and macOS only");
}

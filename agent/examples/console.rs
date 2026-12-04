//! Drives the real agent from a console on Windows, until the CLI exists (M3.1). It connects, so it
//! runs elevated and changes routes, DNS and adapters; `quit`, Ctrl+C or `--max-secs` takes it all
//! back.
//!
//! ```text
//! console --profile <profile.json> [--wireguard <dll>] [--wintun <dll>] [--max-secs <n>]
//! ```
//!
//! Commands, also from a redirected file: `connect <lan|internet|full> [reality|cdn]`,
//! `select <...>`, `always <rule>`, `wait <secs>`, `disconnect`, `status`, `quit` (or the end of
//! the input). The DLLs default to the folder of the program.

#[cfg(windows)]
mod console {
    use std::{error::Error, fs, path::PathBuf, process::ExitCode, time::Duration};

    use agent::{
        Agent, AgentHandle, Parts, Settings as AgentSettings, VpnExit, parts::SystemClock,
        relay_events, relay_router_events,
    };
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
        wireguard: PathBuf,
        wintun: PathBuf,
        max: Option<Duration>,
    }

    fn args() -> Result<Args> {
        let folder = std::env::current_exe()?
            .parent()
            .ok_or("the program has no folder")?
            .to_owned();
        let mut profile = None;
        let mut wireguard = folder.join("wireguard.dll");
        let mut wintun = folder.join("wintun.dll");
        let mut max = None;
        let mut args = std::env::args().skip(1);
        while let Some(name) = args.next() {
            let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
            match name.as_str() {
                "--profile" => profile = Some(PathBuf::from(value)),
                "--wireguard" => wireguard = PathBuf::from(value),
                "--wintun" => wintun = PathBuf::from(value),
                "--max-secs" => max = Some(Duration::from_secs(value.parse()?)),
                _ => return Err(format!("unknown option {name}").into()),
            }
        }
        Ok(Args {
            profile: profile.ok_or("--profile is needed")?,
            wireguard,
            wintun,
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
        let platform = TunPlatform::new(Settings {
            wintun: args.wintun,
            state_file: state_file()?,
        })?;
        let router = router::Router::new(platform, VpnExit::new(client.clone()), router_events);
        let (agent, handle) = Agent::new(
            Parts {
                transport: client,
                router,
                tunnel: WireGuard::new(args.wireguard),
                probe: WindowsProbe::new(),
                clock: SystemClock,
            },
            AgentSettings::default(),
        );
        tokio::spawn(relay_events(transport_received, handle.signals()));
        tokio::spawn(relay_router_events(router_received, handle.signals()));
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

    fn state_file() -> Result<PathBuf> {
        let data = std::env::var_os("ProgramData").ok_or("ProgramData is not set")?;
        Ok(PathBuf::from(data).join("GrouPN").join("routes"))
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

#[cfg(windows)]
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

#[cfg(not(windows))]
fn main() {
    eprintln!("the console is for Windows only");
}

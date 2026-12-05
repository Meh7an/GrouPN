//! The fake agent's command line: serve the contract with a scenario, and read console
//! commands from stdin.

use anyhow::{Context, bail};
use fake_agent::{
    Command, FakeAgent, Options, Scenario, Timings, console,
    transport::{self, Endpoint},
};
use tokio::io::{AsyncBufReadExt, BufReader};

const USAGE: &str = "\
usage: fake-agent [--scenario NAME] [--connect-fails] [--endpoint NAME] [--admin-key FILE]

  --scenario NAME   first-run (default), ready, rules, connected or flaky
  --connect-fails   every connect ends down instead of connected
  --endpoint NAME   a pipe name on Windows (default groupn-fake-agent); a socket path, or a
                    name for <name>.sock in the temp folder, elsewhere
  --admin-key FILE  an OpenSSH public key (.pub) whose signatures the admin calls accept

Type help once it runs for the console commands.";

#[derive(Debug)]
struct Args {
    options: Options,
    endpoint: Endpoint,
    admin_key: Option<String>,
}

fn parse_args() -> anyhow::Result<Option<Args>> {
    let mut scenario = Scenario::FirstRun;
    let mut connect_fails = false;
    let mut endpoint = Endpoint::default_for_os();
    let mut admin_key = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scenario" => {
                let name = args.next().context("--scenario needs a name")?;
                scenario = name.parse()?;
            }
            "--connect-fails" => connect_fails = true,
            "--endpoint" => {
                let name = args.next().context("--endpoint needs a name")?;
                endpoint = Endpoint::named(&name);
            }
            "--admin-key" => {
                let path = args.next().context("--admin-key needs a file")?;
                let line = std::fs::read_to_string(&path)
                    .with_context(|| format!("cannot read the admin key {path}"))?;
                admin_key = Some(line);
            }
            "--help" | "-h" => return Ok(None),
            other => bail!("unknown argument {other:?}\n\n{USAGE}"),
        }
    }
    let options = Options {
        scenario,
        connect_fails,
        timings: Timings::default(),
        log: true,
    };
    Ok(Some(Args {
        options,
        endpoint,
        admin_key,
    }))
}

/// Reads console commands until quit. Without a console (stdin closed) it waits forever, so
/// the agent keeps serving.
async fn run_console(agent: FakeAgent) -> anyhow::Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        match line.parse::<Command>() {
            Ok(Command::Quit) => return Ok(()),
            Ok(command) => match console::apply(&agent, command) {
                Ok(text) => println!("{text}"),
                Err(error) => println!("refused: {error}"),
            },
            Err(error) => println!("{error}; type help for the commands"),
        }
    }
    std::future::pending().await
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let Some(args) = parse_args()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let mut agent = FakeAgent::new(args.options);
    if let Some(line) = &args.admin_key {
        agent = agent
            .with_admin_key(line)
            .context("the admin key is not an OpenSSH public key")?;
    }
    let incoming = transport::listen(&args.endpoint)
        .with_context(|| format!("cannot listen on {}", args.endpoint))?;
    println!(
        "fake agent on {}, scenario {}{}",
        args.endpoint,
        args.options.scenario,
        if args.options.connect_fails {
            ", connects fail"
        } else {
            ""
        }
    );
    println!("{}", console::describe(&agent.status()));
    tokio::select! {
        served = transport::serve(agent.clone(), incoming) => served.context("the server stopped")?,
        quit = run_console(agent) => quit?,
    }
    // tokio's stdin reader sits on a blocking thread that runtime shutdown would wait for.
    std::process::exit(0)
}

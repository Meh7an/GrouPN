//! `groupn hub survey`: a read-only survey of a VPS over the system `ssh` (v0.3 M1.1). The
//! operator's own SSH config, keys and agent apply, so an alias such as `oracle` just works.

mod parse;
mod raw;
mod summary;

use std::{
    io::Write as _,
    process::{Command, Stdio},
    thread,
};

use anyhow::{Context, Result, bail};
use clap::Args;
use shared::{
    DomainName, Timestamp,
    survey::{DEFAULT_REALITY_TARGET, SurveyReport},
};

/// The script that runs on the host: POSIX sh, no root, nothing written outside a temp dir it
/// removes.
const SCRIPT: &str = include_str!("survey.sh");

#[derive(Debug, Args)]
pub struct SurveyArgs {
    /// The host as `ssh` takes it: an alias from your SSH config such as `oracle`, or
    /// `user@host`.
    destination: String,
    /// The REALITY target to try from the host.
    #[arg(long, default_value = DEFAULT_REALITY_TARGET)]
    target: DomainName,
    /// An option for ssh, as its `-o` takes it, such as `Port=2222`; repeatable.
    #[arg(short = 'o', long = "ssh-option", value_name = "KEY=VALUE")]
    ssh_options: Vec<String>,
    /// Print the report as JSON.
    #[arg(long, conflicts_with = "raw")]
    json: bool,
    /// Print the script's raw records instead of the report.
    #[arg(long)]
    raw: bool,
}

/// Runs the survey and prints the summary, the JSON report or the raw records.
///
/// # Errors
///
/// When ssh fails or the host's answer is not a complete survey.
pub fn run(args: SurveyArgs) -> Result<()> {
    if args.destination.starts_with('-') {
        bail!("the destination cannot start with `-`");
    }
    let started = Timestamp::now();
    let output = fetch(&args)?;
    let finished = Timestamp::now();
    if args.raw {
        print!("{output}");
        return Ok(());
    }
    let window = parse::Window { started, finished };
    let report: SurveyReport = parse::parse(&output, &args.destination, window)
        .with_context(|| format!("cannot read the survey of {}", args.destination))?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", summary::write(&report));
    }
    Ok(())
}

/// Runs the script on the host through `ssh <destination> sh -s -- <target>`, feeding it on
/// stdin so nothing is uploaded; ssh's own prompts and errors reach the terminal.
fn fetch(args: &SurveyArgs) -> Result<String> {
    let mut command = Command::new("ssh");
    command.arg("-T");
    for option in &args.ssh_options {
        command.arg("-o").arg(option);
    }
    command
        .arg("--")
        .arg(&args.destination)
        .arg(format!("sh -s -- {}", args.target))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = command
        .spawn()
        .context("cannot run ssh; is OpenSSH installed?")?;
    let mut stdin = child.stdin.take().context("ssh gave no stdin")?;
    let writer = thread::spawn(move || stdin.write_all(SCRIPT.as_bytes()));
    let output = child.wait_with_output().context("ssh failed")?;
    // The host may close stdin early (a refused login); ssh's status then says why.
    let _ = writer.join();
    if !output.status.success() {
        match output.status.code() {
            Some(255) => bail!("ssh could not connect to {}", args.destination),
            Some(code) => bail!("the survey on {} exited with {code}", args.destination),
            None => bail!("ssh was stopped by a signal"),
        }
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

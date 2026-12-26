//! The package scripts' wait for a new agent (M2.6), run as they ship but with shorter times and a
//! service manager made up here, and the macOS script's restart of it. The MSI's wait is
//! `start_wait.rs`, tested there.

#![cfg(unix)]

use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

const LINUX: &str = include_str!("../../packaging/linux/groupn/postinstall.sh");
const MACOS: &str = include_str!("../../packaging/macos/scripts/postinstall");

/// The times the scripts are run with: until a process, without a step, and in all.
const TIMES: &str = "START_WAIT=2 STALL_WAIT=3 READY_LIMIT=8\n\
                     start_wait=2 stall_wait=3 ready_limit=8\n";

/// `name` as `script` defines it.
fn function<'a>(script: &'a str, name: &str) -> &'a str {
    let start = script.find(&format!("\n{name}() {{\n")).unwrap();
    let end = script[start..].find("\n}\n").unwrap();
    &script[start..start + end + 3]
}

/// Runs both scripts' wait beside `agent`, a shell script that writes the agent's files into
/// `$RUN` and its pid into `$RUN/pid`. Returns each one's exit, output and time.
fn wait(agent: &str) -> Vec<(bool, String, Duration)> {
    [LINUX, MACOS]
        .into_iter()
        .map(|script| {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("pid"), "0").unwrap();
            let text = format!(
                "set -eu\nRUN='{run}'\nrun=$RUN\n{TIMES}\
                 agent_pid() {{ cat \"$RUN/pid\"; }}\n{wait}\n\
                 ( {agent} ) >/dev/null 2>&1 &\nwait_ready connected 1\n",
                run = dir.path().display(),
                wait = function(script, "wait_ready"),
            );
            let began = Instant::now();
            let output = Command::new("sh").arg("-c").arg(text).output().unwrap();
            let said = String::from_utf8_lossy(&output.stderr).into_owned();
            (output.status.success(), said, began.elapsed())
        })
        .collect()
}

#[test]
fn test_a_slow_start_that_makes_steps_is_waited_for() {
    let agent = "echo 7 > $RUN/pid; for n in 1 2 3; do echo $n > $RUN/progress; sleep 1.5; done; \
                 echo 7 > $RUN/connected";
    for (kept, said, took) in wait(agent) {
        assert!(kept, "{said}");
        assert!(took > Duration::from_secs(4), "{took:?}");
    }
}

#[test]
fn test_an_agent_that_exits_ends_the_wait_at_once() {
    for (kept, said, took) in wait("echo 7 > $RUN/pid; sleep 1; echo 0 > $RUN/pid") {
        assert!(!kept);
        assert!(said.contains("the new agent exited"), "{said}");
        assert!(took < Duration::from_secs(3), "{took:?}");
    }
}

#[test]
fn test_a_service_without_a_process_ends_the_wait() {
    for (kept, said, _) in wait("true") {
        assert!(!kept);
        assert!(said.contains("the new agent did not start"), "{said}");
    }
}

#[test]
fn test_an_agent_that_never_reaches_the_hub_ends_the_wait() {
    let agent = "echo 7 > $RUN/pid; echo 1 > $RUN/progress; echo 7 > $RUN/ready";
    for (kept, said, took) in wait(agent) {
        assert!(!kept);
        assert!(said.contains("no 'connected' mark"), "{said}");
        assert!(took < Duration::from_secs(6), "{took:?}");
    }
}

#[test]
fn test_steps_do_not_hold_the_wait_past_its_limit() {
    let agent = "echo 7 > $RUN/pid; n=0; \
                 while [ $n -lt 12 ]; do echo $n > $RUN/progress; n=$((n + 1)); sleep 1; done";
    for (kept, said, took) in wait(agent) {
        assert!(!kept);
        assert!(said.contains("no 'connected' mark"), "{said}");
        assert!(took >= Duration::from_secs(7), "{took:?}");
    }
}

/// A job loaded at boot runs only the binary it was loaded with: launchd kills a new one that a
/// kickstart starts. The old agent stops a second after its bootout here, and a bootstrap before
/// that fails, as launchd's does.
#[test]
fn test_the_macos_restart_loads_the_job_again() {
    let dir = tempfile::tempdir().unwrap();
    let text = format!(
        "set -eu\nrun='{run}'\nlabel=system/groupn.agent\ndaemon_plist=$run/agent.plist\n\
         touch $daemon_plist $run/loaded $run/ready\n\
         agent=$(sleep 30 >/dev/null 2>&1 & echo $!)\n\
         launchctl() {{\n\
         case $1 in\n\
         print) [ -e $run/loaded ] && echo \"pid = $agent\" ;;\n\
         bootout) echo $1 >>$run/calls; rm $run/loaded\n\
         (sleep 1; kill $agent) >/dev/null 2>&1 & ;;\n\
         bootstrap) echo $1 >>$run/calls; ! kill -0 $agent 2>/dev/null ;;\n\
         *) echo $1 >>$run/calls ;;\n\
         esac\n}}\n\
         {ask}{reload}{restart}\nrestart_agent\n",
        run = dir.path().display(),
        ask = function(MACOS, "ask_handover"),
        reload = function(MACOS, "reload_agent"),
        restart = function(MACOS, "restart_agent"),
    );
    let output = Command::new("sh").arg("-c").arg(text).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
    assert_eq!(calls, "bootout\nbootstrap\n", "{said}");
    assert!(output.status.success(), "{said}");
    assert!(dir.path().join("handover").exists());
    assert!(!dir.path().join("ready").exists());
}

/// launchd may still list the agent that stops, whose pid the macOS script passes.
#[test]
fn test_the_agent_that_stops_is_not_taken_for_the_new_one() {
    let agent = "echo 1 > $RUN/pid; sleep 1; echo 7 > $RUN/pid; sleep 1; echo 7 > $RUN/connected";
    let (kept, said, _) = wait(agent).remove(1);
    assert!(kept, "{said}");
}

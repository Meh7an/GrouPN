//! The `groupn` binary against the fake agent on its real transport.

use std::{
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use fake_agent::{
    FakeAgent, Options, Scenario, Timings,
    transport::{self, Endpoint},
};

/// A fake agent on its own pipe or socket, removed when the test ends.
struct Fake(Endpoint);

impl Fake {
    fn start(scenario: Scenario) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let index = NEXT.fetch_add(1, Ordering::Relaxed);
        let endpoint = Endpoint::named(&format!(
            "groupn-cli-test-{}-{index}",
            std::process::id()
        ));
        let agent = FakeAgent::new(Options {
            scenario,
            connect_fails: false,
            timings: Timings {
                connect: Duration::from_millis(50),
                ..Timings::default()
            },
            log: false,
        });
        let incoming = transport::listen(&endpoint).unwrap();
        tokio::spawn(transport::serve(agent, incoming));
        Self(endpoint)
    }

    /// Runs `groupn --endpoint <this fake> <args>`.
    fn groupn(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_groupn"))
            .arg("--endpoint")
            .arg(self.0.path())
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(self.0.path());
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_info_and_status_of_a_ready_agent() {
    let fake = Fake::start(Scenario::Ready);
    let info = fake.groupn(&["info"]);
    assert!(info.status.success(), "{}", stderr(&info));
    assert!(stdout(&info).contains("(fake), contract revision"), "{}", stdout(&info));

    let status = fake.groupn(&["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    let text = stdout(&status);
    assert!(text.contains("connection  off"), "{text}");
    assert!(text.contains("selection   full via reality"), "{text}");
    assert!(text.contains("address     10.66.0.21"), "{text}");

    let json = fake.groupn(&["status", "--json"]);
    let parsed: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(parsed["connection"]["state"], "off", "{parsed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_connect_then_disconnect() {
    let fake = Fake::start(Scenario::Ready);
    let connect = fake.groupn(&["connect", "full", "reality"]);
    assert!(connect.status.success(), "{}", stderr(&connect));
    assert_eq!(stdout(&connect), "ok\n");
    let disconnect = fake.groupn(&["disconnect"]);
    assert!(disconnect.status.success(), "{}", stderr(&disconnect));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_refusal_is_worded_and_fails() {
    let fake = Fake::start(Scenario::FirstRun);
    let connect = fake.groupn(&["connect"]);
    assert!(!connect.status.success());
    assert!(
        stderr(&connect).contains("refused: no profile is imported yet"),
        "{}",
        stderr(&connect)
    );
    let exit_alone = fake.groupn(&["connect", "cdn"]);
    assert!(!exit_alone.status.success(), "a bare exit is not a profile");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_missing_agent_is_named() {
    let fake = Fake::start(Scenario::Ready);
    let missing = Command::new(env!("CARGO_BIN_EXE_groupn"))
        .args(["--endpoint", &missing_endpoint(&fake), "info"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        stderr(&missing).contains("cannot reach the agent at"),
        "{}",
        stderr(&missing)
    );
}

fn missing_endpoint(fake: &Fake) -> String {
    format!("{}-missing", fake.0.path().display())
}

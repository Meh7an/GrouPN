//! The `groupn` binary against the fake agent on its real transport.

use std::{
    io::ErrorKind,
    path::Path,
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use fake_agent::{
    ExceptionFault, FakeAgent, Options, Scenario, Timings,
    transport::{self, Endpoint},
};
use tempfile::TempDir;

/// A fake agent on its own pipe or socket, removed when the test ends.
struct Fake(Endpoint);

impl Fake {
    fn start(scenario: Scenario) -> Self {
        Self::serve(Self::agent(scenario))
    }

    fn agent(scenario: Scenario) -> FakeAgent {
        FakeAgent::new(Options {
            scenario,
            connect_fails: false,
            timings: Timings {
                connect: Duration::from_millis(50),
                ..Timings::default()
            },
            log: false,
        })
    }

    fn serve(agent: FakeAgent) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let index = NEXT.fetch_add(1, Ordering::Relaxed);
        let endpoint = Endpoint::named(&format!("groupn-cli-test-{}-{index}", std::process::id()));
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
    assert!(
        stdout(&info).contains("(fake), contract revision"),
        "{}",
        stdout(&info)
    );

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
async fn test_lan_direct_is_switched_and_status_names_the_direct_peer() {
    let agent = Fake::agent(Scenario::Connected);
    agent.set_direct("nas-04", true).unwrap();
    let fake = Fake::serve(agent.clone());
    let line = |fake: &Fake| {
        let text = stdout(&fake.groupn(&["status"]));
        let line = text.lines().find(|line| line.starts_with("lan direct"));
        line.map(str::to_owned)
    };
    assert_eq!(
        line(&fake).unwrap(),
        "lan direct  on, direct now: 10.66.0.24"
    );

    let off = fake.groupn(&["lan-direct", "off"]);
    assert!(off.status.success(), "{}", stderr(&off));
    assert_eq!(line(&fake).unwrap(), "lan direct  off");
    assert!(fake.groupn(&["lan-direct", "on"]).status.success());
    assert!(line(&fake).unwrap().contains("direct now"));

    agent.set_lan_direct_as(None);
    assert_eq!(line(&fake), None, "an agent before it");
    assert!(!fake.groupn(&["lan-direct", "on"]).status.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_status_and_diagnostics_show_a_crash_loop() {
    let fake = Fake::start(Scenario::CrashLoop);
    let status = fake.groupn(&["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(
        stdout(&status).contains("process     wgframe: crash loop, 7 restarts in 24 h"),
        "{}",
        stdout(&status)
    );

    let folder = TempDir::new().unwrap();
    let saved = folder.path().join("report.txt");
    let save = fake.groupn(&["diagnostics", "--out", saved.to_str().unwrap()]);
    assert!(save.status.success(), "{}", stderr(&save));
    let report = std::fs::read_to_string(&saved).unwrap();
    assert!(report.contains("App         groupn "), "{report}");
    assert!(report.contains("crash loop"), "{report}");
    let again = fake.groupn(&["diagnostics", "--out", saved.to_str().unwrap()]);
    assert!(
        !again.status.success(),
        "an existing file is never replaced"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_application_rules_are_added_listed_exported_imported_and_removed() {
    let fake = Fake::start(Scenario::Ready);

    let add = fake.groupn(&["rules", "add", "always", "app:/usr/bin/firefox"]);
    assert!(add.status.success(), "{}", stderr(&add));
    assert_eq!(stdout(&add), "stored app:/usr/bin/firefox\n");
    let never = fake.groupn(&["rules", "add", "never", "app:org.example.tool"]);
    assert!(never.status.success(), "{}", stderr(&never));

    let list = fake.groupn(&["rules", "list"]);
    let text = stdout(&list);
    assert!(
        text.contains("  app:/usr/bin/firefox  (app, not enforced on this device yet)\n"),
        "{text}"
    );
    let status = stdout(&fake.groupn(&["status"]));
    assert!(
        status.contains("app rules   2 stored, not enforced on this device yet\n"),
        "{status}"
    );

    let exported = fake.groupn(&["rules", "export"]);
    let file = stdout(&exported);
    assert!(file.contains("(groupn-rules/5)"), "{file}");
    assert!(
        file.contains("\n[always]\napp:/usr/bin/firefox\n"),
        "{file}"
    );

    let remove = fake.groupn(&["rules", "remove", "app:/usr/bin/firefox"]);
    assert!(remove.status.success(), "{}", stderr(&remove));
    assert!(!stdout(&fake.groupn(&["rules", "list"])).contains("firefox"));

    let folder = TempDir::new().unwrap();
    let path = folder.path().join("rules.txt");
    std::fs::write(&path, "[always]\napp:/usr/bin/firefox\napp:\n").unwrap();
    let import = fake.groupn(&["rules", "import", path.to_str().unwrap()]);
    let text = stdout(&import);
    assert!(text.starts_with("added 1 always and 0 never\n"), "{text}");
    assert!(
        text.contains("skipped line 3: app:, application is not valid"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_port_rule_is_stored_and_an_unknown_profile_is_named_in_the_refusal() {
    let fake = Fake::start(Scenario::Ready);

    let ports = fake.groupn(&["rules", "add", "always", "udp/50000-65535"]);
    assert_eq!(
        stdout(&ports),
        "stored udp/50000-65535\n",
        "{}",
        stderr(&ports)
    );
    let listed = stdout(&fake.groupn(&["rules", "list"]));
    assert!(listed.contains("  udp/50000-65535\n"), "{listed}");

    for args in [
        ["rules", "add", "always", "tcp/443", "--via", "nowhere"].as_slice(),
        &["rules", "update", "udp/50000-65535", "--via", "nowhere"],
        &[
            "services", "level", "nas-04", "tcp/8080", "full", "--via", "nowhere",
        ],
    ] {
        let refused = fake.groupn(args);
        assert!(!refused.status.success(), "{args:?}");
        assert!(
            stderr(&refused).contains("nowhere"),
            "{args:?}: {}",
            stderr(&refused)
        );
    }
    let never = fake.groupn(&["rules", "add", "never", "tcp/25", "--via", "nowhere"]);
    assert!(
        stderr(&never).contains("only an always rule can name a profile"),
        "{}",
        stderr(&never)
    );
    let both = fake.groupn(&[
        "rules",
        "update",
        "udp/50000-65535",
        "--via",
        "x",
        "--via-selected",
    ]);
    assert!(stderr(&both).contains("cannot be used with"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_bad_application_rule_is_refused() {
    let fake = Fake::start(Scenario::Ready);

    let add = fake.groupn(&["rules", "add", "always", "app:"]);

    assert!(!add.status.success());
    assert!(
        stderr(&add).contains("application is not valid"),
        "{}",
        stderr(&add)
    );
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

/// Makes a throwaway ed25519 key named `name` in `dir` with ssh-keygen and returns its public
/// line, or `None` where ssh-keygen is not installed (only a Windows machine may lack it).
fn make_key(dir: &Path, name: &str) -> Option<String> {
    let made = Command::new("ssh-keygen")
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "admin@cli-test",
            "-f",
            name,
        ])
        .current_dir(dir)
        .env_remove("SSH_AUTH_SOCK")
        .output();
    match made {
        Ok(output) => assert!(output.status.success(), "{}", stderr(&output)),
        Err(error) if error.kind() == ErrorKind::NotFound && cfg!(windows) => {
            eprintln!("skipped: ssh-keygen is not installed");
            return None;
        }
        Err(error) => panic!("running ssh-keygen: {error}"),
    }
    Some(std::fs::read_to_string(dir.join(format!("{name}.pub"))).unwrap())
}

/// A fake agent whose admin list holds a new key, with the key's folder.
fn admin_fake() -> Option<(Fake, TempDir)> {
    let keys = tempfile::tempdir().unwrap();
    let line = make_key(keys.path(), "admin")?;
    let agent = Fake::agent(Scenario::Ready).with_admin_key(&line).unwrap();
    Some((Fake::serve(agent), keys))
}

fn key_arg(keys: &TempDir, name: &str) -> String {
    keys.path().join(name).display().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_unlock_signs_with_a_key_file_and_is_audited() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    let key = key_arg(&keys, "admin");
    let unlock = fake.groupn(&["admin", "--key", &key, "unlock"]);
    assert!(unlock.status.success(), "{}", stderr(&unlock));
    assert!(stdout(&unlock).contains("unlocked"), "{}", stdout(&unlock));

    let audit = fake.groupn(&["admin", "audit"]);
    assert!(audit.status.success(), "{}", stderr(&audit));
    assert!(
        stdout(&audit).contains(r#"{"action":"unlock"}"#),
        "{}",
        stdout(&audit)
    );
    assert!(stdout(&audit).contains("done"), "{}", stdout(&audit));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_key_off_the_list_is_refused() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    make_key(keys.path(), "stranger").unwrap();
    let key = key_arg(&keys, "stranger");
    let unlock = fake.groupn(&["admin", "--key", &key, "unlock"]);
    assert!(!unlock.status.success());
    assert!(
        stderr(&unlock).contains("refused: the key is not on the admin list"),
        "{}",
        stderr(&unlock)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_bundle_is_written_once_into_the_folder() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    let key = key_arg(&keys, "admin");
    let out = tempfile::tempdir().unwrap();
    let folder = out.path().display().to_string();
    let args = [
        "admin",
        "--key",
        &key,
        "bundle",
        "laptop-07",
        "--out",
        &folder,
    ];
    let first = fake.groupn(&args);
    assert!(first.status.success(), "{}", stderr(&first));
    assert!(out.path().join("laptop-07.groupn").is_file());
    let second = fake.groupn(&args);
    assert!(
        !second.status.success(),
        "an existing bundle is never overwritten"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_names_are_set_listed_and_removed() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    let key = key_arg(&keys, "admin");
    let set = |names: &[&str]| {
        let args = ["admin", "--key", &key, "names", "nas-04"];
        fake.groupn(&[&args[..], names].concat())
    };
    // Other peers have names set by hand from the start, and nas-04 has bank and files.
    let by_hand = |listed: &str, name: &str| {
        listed
            .lines()
            .any(|line| line.starts_with(name) && line.ends_with(", set by hand"))
    };
    let done = set(&["bank", "cloud"]);
    assert!(done.status.success(), "{}", stderr(&done));
    let listed = stdout(&fake.groupn(&["names"]));
    assert!(by_hand(&listed, "bank"), "{listed}");
    assert!(by_hand(&listed, "cloud"), "{listed}");
    assert!(!by_hand(&listed, "files"), "{listed}");

    let taken = set(&["laptop-02"]);
    assert!(
        stderr(&taken).contains("the peer name laptop-02 is taken"),
        "{}",
        stderr(&taken)
    );
    assert!(!set(&["Bank"]).status.success());

    assert!(set(&[]).status.success());
    let listed = stdout(&fake.groupn(&["names"]));
    assert!(!by_hand(&listed, "bank"), "{listed}");
    assert!(!by_hand(&listed, "cloud"), "{listed}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_revoke_asks_first_and_needs_a_key() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    let key = key_arg(&keys, "admin");
    let unanswered = fake.groupn(&["admin", "--key", &key, "peer", "revoke", "laptop-02"]);
    assert!(!unanswered.status.success());
    assert!(
        stderr(&unanswered).contains("not signed"),
        "{}",
        stderr(&unanswered)
    );

    let yes = fake.groupn(&[
        "admin",
        "--key",
        &key,
        "--yes",
        "peer",
        "revoke",
        "laptop-02",
    ]);
    assert!(yes.status.success(), "{}", stderr(&yes));
    assert!(
        stdout(&yes).contains("revoked laptop-02"),
        "{}",
        stdout(&yes)
    );

    let keyless = Command::new(env!("CARGO_BIN_EXE_groupn"))
        .arg("--endpoint")
        .arg(fake.0.path())
        .args(["admin", "unlock"])
        .env_remove("GROUPN_ADMIN_KEY")
        .output()
        .unwrap();
    assert!(stderr(&keyless).contains("--key"), "{}", stderr(&keyless));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_admin_cdn_prints_the_root_step_only_when_it_turns_on_or_off() {
    let Some((fake, keys)) = admin_fake() else {
        return;
    };
    let key = key_arg(&keys, "admin");
    let cdn = |args: &[&str]| {
        let mut all = vec!["admin", "--key", &key, "--yes", "cdn"];
        all.extend_from_slice(args);
        fake.groupn(&all)
    };
    let on = cdn(&["set", "cdn.example.com", "--port", "2053"]);
    assert!(on.status.success(), "{}", stderr(&on));
    assert!(stdout(&on).contains("enable --now"), "{}", stdout(&on));

    let changed = cdn(&["set", "cdn2.example.com", "--port", "2053"]);
    assert!(changed.status.success(), "{}", stderr(&changed));
    assert!(
        !stdout(&changed).contains("as root"),
        "{}",
        stdout(&changed)
    );

    let moved = cdn(&["set", "cdn2.example.com", "--port", "8443"]);
    assert!(!moved.status.success());
    assert!(
        stderr(&moved).contains("turn the CDN fallback off"),
        "{}",
        stderr(&moved)
    );

    let off = cdn(&["off"]);
    assert!(off.status.success(), "{}", stderr(&off));
    assert!(stdout(&off).contains("disable --now"), "{}", stdout(&off));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_services_show_levels_and_level_sets_and_clears_this_devices_own() {
    let fake = Fake::start(Scenario::Connected);
    let line = |text: &str, port: &str| {
        text.lines()
            .find(|line| line.contains(port))
            .unwrap_or_else(|| panic!("no {port} in {text}"))
            .to_owned()
    };
    let listed = fake.groupn(&["services"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert!(line(&stdout(&listed), "tcp/22 ").contains("full"));
    assert!(line(&stdout(&listed), "tcp/445").contains("internet"));
    assert!(!line(&stdout(&listed), "tcp/8080").contains("yours"));

    let set = fake.groupn(&["services", "level", "nas-04", "tcp/8080", "full"]);
    assert!(set.status.success(), "{}", stderr(&set));
    assert_eq!(stdout(&set), "nas-04 tcp/8080 is full on this device\n");
    let listed = fake.groupn(&["services"]);
    assert!(
        line(&stdout(&listed), "tcp/8080").contains("full (yours; announced lan)"),
        "{}",
        stdout(&listed)
    );
    let json = fake.groupn(&["services", "--json"]);
    assert!(
        stdout(&json).contains(r#""local_level":"full""#),
        "{}",
        stdout(&json)
    );

    let cleared = fake.groupn(&["services", "level", "nas-04", "tcp/8080", "default"]);
    assert!(cleared.status.success(), "{}", stderr(&cleared));
    assert_eq!(
        stdout(&cleared),
        "nas-04 tcp/8080 has the level its peer announced\n"
    );
    let listed = fake.groupn(&["services"]);
    assert!(!line(&stdout(&listed), "tcp/8080").contains("yours"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_services_level_for_an_unknown_service_or_a_bad_word_fails() {
    let fake = Fake::start(Scenario::Connected);
    let unknown = fake.groupn(&["services", "level", "nas-04", "tcp/9", "full"]);
    assert!(!unknown.status.success());
    assert!(
        stderr(&unknown).contains("announces no tcp service on port 9"),
        "{}",
        stderr(&unknown)
    );
    let word = fake.groupn(&["services", "level", "nas-04", "tcp/22", "wan"]);
    assert!(!word.status.success());
    let key = fake.groupn(&["services", "level", "nas-04", "22", "full"]);
    assert!(!key.status.success());
    assert!(
        stderr(&key).contains("name a service as tcp/22"),
        "{}",
        stderr(&key)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_local_services_add_takes_a_level_suffix_and_lists_it() {
    let fake = Fake::start(Scenario::Ready);
    let added = fake.groupn(&["services", "add", "tcp/445=Files@full"]);
    assert!(added.status.success(), "{}", stderr(&added));
    assert!(stdout(&added).contains("full"), "{}", stdout(&added));
    let plain = fake.groupn(&["services", "add", "tcp/8000=me@home", "--hidden"]);
    assert!(plain.status.success(), "{}", stderr(&plain));
    let local = stdout(&fake.groupn(&["services", "local"]));
    let files = local.lines().find(|line| line.contains("tcp/445")).unwrap();
    assert!(files.contains("Files") && files.contains("full"), "{local}");
    let home = local
        .lines()
        .find(|line| line.contains("tcp/8000"))
        .unwrap();
    assert!(home.contains("me@home") && home.contains("lan"), "{local}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_status_says_how_many_services_are_kept_while_off() {
    let fake = Fake::start(Scenario::Kept);
    let status = fake.groupn(&["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(
        stdout(&status).contains("connection  off, 1 service kept"),
        "{}",
        stdout(&status)
    );
    let ready = Fake::start(Scenario::Ready);
    assert!(stdout(&ready.groupn(&["status"])).contains("connection  off\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_services_while_off_or_in_internet_come_from_the_saved_list() {
    let fake = Fake::start(Scenario::Connected);
    let live = fake.groupn(&["services"]);
    assert!(live.status.success(), "{}", stderr(&live));
    assert!(!stdout(&live).contains("saved list"), "{}", stdout(&live));

    let internet = fake.groupn(&["profile", "internet"]);
    assert!(internet.status.success(), "{}", stderr(&internet));
    let saved = fake.groupn(&["services"]);
    assert!(saved.status.success(), "{}", stderr(&saved));
    assert!(stdout(&saved).contains("tcp/8080"), "{}", stdout(&saved));
    assert!(
        stdout(&saved).contains("(saved list, as of "),
        "{}",
        stdout(&saved)
    );
    let set = fake.groupn(&["services", "level", "nas-04", "tcp/8080", "full"]);
    assert!(set.status.success(), "{}", stderr(&set));
    let json = fake.groupn(&["services", "--json"]);
    assert!(stdout(&json).contains(r#""as_of":"#), "{}", stdout(&json));
    assert!(!stdout(&json).contains(r#""as_of":null"#));

    assert!(fake.groupn(&["disconnect"]).status.success());
    let off = fake.groupn(&["services"]);
    assert!(off.status.success(), "{}", stderr(&off));
    assert!(stdout(&off).contains("full (yours; announced lan)"));
    assert!(stdout(&off).contains("(saved list, as of "));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_device_that_never_synced_lists_no_services_and_no_note() {
    let fake = Fake::start(Scenario::FirstRun);
    let listed = fake.groupn(&["services"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(stdout(&listed), "(no services)\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_peers_list_both_hubs_and_each_address_of_one_device() {
    let agent = Fake::agent(Scenario::Hubs);
    let fake = Fake::serve(agent.clone());
    let peers = |args: &[&str]| {
        let output = fake.groupn(args);
        assert!(output.status.success(), "{}", stderr(&output));
        stdout(&output)
    };

    let both = peers(&["peers"]);
    assert!(
        both.contains(
            "nas-04          node   10.66.0.24      home    online, handshake 48s ago, \
             publishes 192.168.50.0/24\n\
             \x20                      10.67.0.40      office  online, handshake 20s ago\n"
        ),
        "{both}"
    );
    assert!(
        both.contains("10.67.0.42      office  online, handshake 20s ago, as work-phone\n"),
        "{both}"
    );

    agent.set_hub_answers("office", false).unwrap();
    let down = peers(&["peers"]);
    assert!(
        down.contains("build-01        node   10.67.0.15      office  unknown\n"),
        "{down}"
    );
    assert!(down.ends_with("(office can't be reached: its peers are the last it listed)\n"));

    let json: serde_json::Value = serde_json::from_str(&peers(&["peers", "--json"])).unwrap();
    assert_eq!(json["peers"].as_array().unwrap().len(), 6, "home's alone");
    assert!(json.get("devices").is_none());

    agent.set_lists_devices(false);
    let older = peers(&["peers"]);
    assert!(
        older.contains("nas-04") && !older.contains("10.67."),
        "{older}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_peers_while_off_are_refused_as_not_connected() {
    let fake = Fake::start(Scenario::Ready);
    let peers = fake.groupn(&["peers"]);
    assert!(!peers.status.success());
    assert!(
        stderr(&peers).contains("needs a connected tunnel"),
        "{}",
        stderr(&peers)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_macos_agent_lists_a_safari_rule_as_not_enforceable_and_says_so_in_the_status() {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_app_enforcement(shared::AppEnforcement::BestEffort);
    agent.set_app_platform(shared::AppPlatform::MacOs);
    let fake = Fake::serve(agent);
    for rule in ["app:com.apple.Safari", "app:org.mozilla.firefox"] {
        let add = fake.groupn(&["rules", "add", "always", rule]);
        assert!(add.status.success(), "{}", stderr(&add));
    }

    let list = stdout(&fake.groupn(&["rules", "list"]));
    let status = stdout(&fake.groupn(&["status"]));

    let safari = "  app:com.apple.Safari  (app, NOT ENFORCEABLE on this device: \
                  other apps share its network process)\n";
    assert!(list.contains(safari), "{list}");
    assert!(
        list.contains("  app:org.mozilla.firefox  (app, best-effort)\n"),
        "{list}"
    );
    let line = "app rules   2 stored, 1 active (best-effort); 1 cannot be enforced here\n";
    assert!(status.contains(line), "{status}");
}

fn machine_adapter(id: &str, name: &str, carries: bool) -> shared::AdapterStatus {
    shared::AdapterStatus {
        id: id.parse().unwrap(),
        name: name.to_owned(),
        kind: Some(shared::AdapterKind::Wired),
        present: true,
        usable: true,
        rule: shared::AdapterRule::Automatic,
        skipped: None,
        carries_tunnel: carries,
        carries_direct: carries,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_adapters_say_none_known_in_the_list_and_the_status_until_an_os_reads_some() {
    let fake = Fake::start(Scenario::Ready);

    let list = fake.groupn(&["adapters", "list"]);
    let status = fake.groupn(&["status"]);

    assert!(list.status.success(), "{}", stderr(&list));
    assert_eq!(
        stdout(&list),
        "adapter rules: only stored; this device does not enforce them yet\n\
         no adapters known on this device\n"
    );
    assert!(
        stdout(&status).contains("adapters    not enforced on this device yet\n"),
        "{}",
        stdout(&status)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_adapters_say_none_known_when_the_agent_enforces_and_reads_no_adapter() {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_adapter_enforcement(shared::AdapterEnforcement::Exact);
    let fake = Fake::serve(agent);

    let list = fake.groupn(&["adapters", "list"]);
    let status = fake.groupn(&["status"]);

    assert_eq!(
        stdout(&list),
        "adapter rules: enforced on this device\nno adapters known on this device\n"
    );
    assert!(
        stdout(&status).contains("adapters    none known\n"),
        "{}",
        stdout(&status)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_adapter_rules_are_set_by_name_or_id_listed_and_cleared() {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_adapters(vec![
        machine_adapter("aa:bb:cc:dd:ee:01", "eth0", true),
        machine_adapter("{3F25}", "Wi-Fi", false),
    ]);
    let fake = Fake::serve(agent);

    let prefer = fake.groupn(&["adapters", "prefer", "Wi-Fi", "1"]);
    let never = fake.groupn(&["adapters", "never", "AA:BB:CC:DD:EE:01"]);
    let waiting = fake.groupn(&["adapters", "prefer", "{GONE}", "7"]);

    assert_eq!(stdout(&prefer), "stored: Wi-Fi is tried at priority 1\n");
    assert_eq!(stdout(&never), "stored: eth0 is never used\n");
    assert_eq!(
        stdout(&waiting),
        "stored: {GONE} is tried at priority 7 (not present now; the rule waits for it)\n"
    );
    let list = stdout(&fake.groupn(&["adapters", "list"]));
    assert!(list.contains("Wi-Fi  wired  priority 1  {3F25}"), "{list}");
    assert!(list.contains("eth0   wired  never"), "{list}");
    assert!(list.contains("skipped: never, by its rule"), "{list}");
    assert!(
        list.contains("-      -      priority 7  {GONE}") && list.contains("not present now"),
        "{list}"
    );
    let json = fake.groupn(&["adapters", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    let wifi = parsed
        .as_array()
        .and_then(|adapters| adapters.iter().find(|adapter| adapter["id"] == "{3F25}"))
        .unwrap_or_else(|| panic!("no {{3F25}} in {parsed}"));
    assert_eq!(wifi["rule"]["kind"], "prefer", "{parsed}");
    let status = stdout(&fake.groupn(&["status"]));
    assert!(status.contains("adapters    "), "{status}");

    let auto = fake.groupn(&["adapters", "auto", "eth0"]);
    let none = fake.groupn(&["adapters", "auto", "eth0"]);
    assert_eq!(stdout(&auto), "stored: eth0 is automatic\n");
    assert_eq!(stdout(&none), "eth0 had no rule\n");
    let relisted = stdout(&fake.groupn(&["adapters", "list"]));
    assert!(!relisted.contains("never"), "{relisted}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_an_adapter_name_two_adapters_share_is_refused_and_a_zero_priority_is_not_taken() {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_adapters(vec![
        machine_adapter("{1}", "Ethernet", false),
        machine_adapter("{2}", "Ethernet", false),
    ]);
    let fake = Fake::serve(agent);

    let shared_name = fake.groupn(&["adapters", "never", "Ethernet"]);
    let zero = fake.groupn(&["adapters", "prefer", "{1}", "0"]);
    let by_id = fake.groupn(&["adapters", "never", "{2}"]);

    assert!(!shared_name.status.success());
    assert!(
        stderr(&shared_name).contains("\"Ethernet\" names 2 adapters; give an id: {1}, {2}"),
        "{}",
        stderr(&shared_name)
    );
    assert!(!zero.status.success());
    assert!(by_id.status.success(), "{}", stderr(&by_id));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_a_rules_file_with_adapters_is_imported_and_exported_by_the_cli() {
    let fake = Fake::start(Scenario::Ready);
    let folder = TempDir::new().unwrap();
    let path = folder.path().join("rules.txt");
    std::fs::write(
        &path,
        "[adapters]\nprefer 1 {3F25}\nnever eth0\nprefer x eth1\n",
    )
    .unwrap();

    let dry = fake.groupn(&["rules", "import", "--dry-run", path.to_str().unwrap()]);
    let import = fake.groupn(&["rules", "import", path.to_str().unwrap()]);
    let exported = stdout(&fake.groupn(&["rules", "export"]));

    assert!(
        stdout(&dry).starts_with("would add 0 always and 0 never\nwould set 2 adapter rules\n"),
        "{}",
        stdout(&dry)
    );
    let text = stdout(&import);
    assert!(text.contains("\nset 2 adapter rules\n"), "{text}");
    assert!(text.contains("skipped line 4: prefer x eth1"), "{text}");
    assert!(exported.contains("(groupn-rules/5)"), "{exported}");
    assert!(
        exported.ends_with("\n[adapters]\nprefer 1 {3F25}\nnever eth0\n"),
        "{exported}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_an_application_is_given_adapters_by_name_listed_exported_and_cleared() {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_app_enforcement(shared::AppEnforcement::BestEffort);
    agent.set_adapter_enforcement(shared::AdapterEnforcement::Exact);
    agent.set_adapters(vec![
        machine_adapter("aa:bb:cc:dd:ee:01", "eth0", true),
        machine_adapter("wlan0", "wlan0", false),
    ]);
    let fake = Fake::serve(agent.clone());

    let set = fake.groupn(&["adapters", "app", "set", "app:/bin/x", "WLAN0", "eth0"]);
    let text = stdout(&set);
    assert!(
        text.starts_with("stored: /bin/x prefers wlan0, then eth0\n"),
        "{text}{}",
        stderr(&set)
    );
    let list = stdout(&fake.groupn(&["adapters", "app", "list"]));
    assert!(list.starts_with("best-effort on this device"), "{list}");
    let line = "/bin/x  prefers wlan0, then eth0  (uses wlan0)\n";
    assert!(list.ends_with(line), "{list}");
    assert!(stdout(&fake.groupn(&["adapters", "list"])).ends_with(line));

    agent.set_exception_fault("wlan0", ExceptionFault::Failing);
    let status = stdout(&fake.groupn(&["status"]));
    assert!(
        status.contains("/bin/x: uses eth0; wlan0: connections failed through it"),
        "{status}"
    );
    let exported = stdout(&fake.groupn(&["rules", "export"]));
    assert!(
        exported.ends_with(
            "\n[app adapters]\napp:/bin/x\nprefer 1 wlan0\nprefer 2 aa:bb:cc:dd:ee:01\n"
        ),
        "{exported}"
    );

    let clear = || stdout(&fake.groupn(&["adapters", "app", "clear", "/bin/x"]));
    assert_eq!(
        clear(),
        "stored: /bin/x follows the device's adapter order\n"
    );
    assert_eq!(clear(), "/bin/x preferred no adapter\n");
    let none = fake.groupn(&["adapters", "app", "set", "/bin/x"]);
    assert!(!none.status.success(), "an exception names an adapter");
}

/// A fake agent that places callers, as the Linux agent does, and the handle to see whom it
/// placed.
#[cfg(unix)]
fn placing_fake() -> (Fake, FakeAgent) {
    let agent = Fake::agent(Scenario::Ready);
    agent.set_app_enforcement(shared::AppEnforcement::Exact);
    (Fake::serve(agent.clone()), agent)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_places_the_process_in_the_flagged_list_and_starts_the_application() {
    let (fake, agent) = placing_fake();
    assert!(
        fake.groupn(&["rules", "add", "never", "app:/usr/bin/curl"])
            .status
            .success()
    );

    let run = fake.groupn(&["run", "--direct", "--", "/bin/echo", "hello", "--world"]);

    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        stdout(&run),
        "hello --world\n",
        "the CLI became the application"
    );
    assert_eq!(agent.placed(), [shared::RuleListKind::Never]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_without_a_flag_follows_the_applications_own_rule() {
    let (fake, agent) = placing_fake();
    assert!(
        fake.groupn(&["rules", "add", "always", "app:/bin/echo"])
            .status
            .success()
    );

    let run = fake.groupn(&["run", "--", "/bin/echo", "through"]);

    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "through\n");
    assert_eq!(agent.placed(), [shared::RuleListKind::Always]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_places_an_application_that_prefers_an_adapter_on_its_own() {
    let (fake, agent) = placing_fake();
    agent.set_adapter_enforcement(shared::AdapterEnforcement::Exact);
    let set = fake.groupn(&["adapters", "app", "set", "/bin/echo", "wlan0"]);
    assert!(set.status.success(), "{}", stderr(&set));

    let run = fake.groupn(&["run", "--", "/bin/echo", "by wlan0"]);

    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run), "by wlan0\n");
    assert!(agent.placed().is_empty(), "in no list's group");
    assert_eq!(agent.placed_apps(), ["/bin/echo".parse().unwrap()]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_refuses_an_application_with_no_rule_and_no_flag_before_placing_anything() {
    let (fake, agent) = placing_fake();

    let run = fake.groupn(&["run", "--", "/bin/echo", "never printed"]);

    assert!(!run.status.success());
    assert!(stdout(&run).is_empty());
    assert!(
        stderr(&run).contains("no application rule names"),
        "{}",
        stderr(&run)
    );
    assert!(stderr(&run).contains("--via-vpn or --direct"));
    assert!(agent.placed().is_empty());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_refuses_a_flag_that_contradicts_the_rule_and_a_list_with_no_rule() {
    let (fake, agent) = placing_fake();
    assert!(
        fake.groupn(&["rules", "add", "never", "app:/bin/echo"])
            .status
            .success()
    );

    let contradicts = fake.groupn(&["run", "--via-vpn", "--", "/bin/echo", "x"]);
    assert!(!contradicts.status.success());
    assert!(
        stderr(&contradicts).contains("app:/bin/echo is on the never list"),
        "{}",
        stderr(&contradicts)
    );

    let unruled = fake.groupn(&["run", "--via-vpn", "--", "/bin/ls"]);
    assert!(!unruled.status.success());
    assert!(
        stderr(&unruled).contains("no always application rule exists"),
        "{}",
        stderr(&unruled)
    );
    assert!(agent.placed().is_empty());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_says_when_the_agent_does_not_place_applications() {
    let fake = Fake::start(Scenario::Ready);
    assert!(
        fake.groupn(&["rules", "add", "never", "app:/bin/echo"])
            .status
            .success()
    );

    let run = fake.groupn(&["run", "--direct", "--", "/bin/echo", "x"]);

    assert!(!run.status.success());
    assert!(stdout(&run).is_empty());
    assert!(
        stderr(&run).contains("does not place applications"),
        "{}",
        stderr(&run)
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn test_run_names_an_application_that_cannot_be_found_or_started() {
    let (fake, _agent) = placing_fake();

    let missing = fake.groupn(&["run", "--direct", "--", "groupn-no-such-program"]);
    let not_a_program = fake.groupn(&["run", "--direct", "--", "/etc/hosts"]);

    assert!(stderr(&missing).contains("groupn-no-such-program is not on PATH"));
    assert!(stderr(&not_a_program).contains("/etc/hosts is not an executable file"));
}

#[tokio::test(flavor = "multi_thread")]
async fn test_run_needs_an_application_after_the_double_dash_and_one_flag_at_most() {
    let fake = Fake::start(Scenario::Ready);

    let bare = fake.groupn(&["run"]);
    let both = fake.groupn(&["run", "--direct", "--via-vpn", "--", "x"]);

    assert!(!bare.status.success());
    assert!(!both.status.success());
    assert!(
        stderr(&both).contains("cannot be used with"),
        "{}",
        stderr(&both)
    );
}

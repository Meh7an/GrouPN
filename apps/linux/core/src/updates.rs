//! The Preferences dialog's Updates and About groups: the agent's automatic updates, worded from
//! its result codes (the agent's own `detail` sentence is never shown), and the app's and the
//! agent's versions.

use std::time::Duration;

use contract::v1::{self, UpdateResult};
use shared::Timestamp;

use crate::{CallFailure, lan::LanText, names, status::TimeText, strings};

/// The first contract revision with `GetUpdates`, `SetAutoUpdate` and `CheckForUpdates`.
pub const UPDATES_REVISION: u32 = 10;
/// How often the group reads the agent again while the dialog is open.
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// How often the group reads again after Check Now, until the result changes or
/// [`CHECK_READS`] reads have passed (about 30 s).
pub const CHECK_INTERVAL: Duration = Duration::from_secs(3);
pub const CHECK_READS: u32 = 10;
const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

/// Whether an agent serving `revision` has automatic updates; an older one answers their calls
/// with UNIMPLEMENTED.
pub fn serves_updates(revision: u32) -> bool {
    revision >= UPDATES_REVISION
}

/// What one read brings back: the agent's version and revision, and its update state.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdatesRead {
    pub info: v1::AgentInfo,
    /// `None` from an agent before [`UPDATES_REVISION`], which is not asked.
    pub updates: Option<Result<v1::Updates, CallFailure>>,
}

/// How a result reads at a glance; the sentence beside the icon says it in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Done,
    Info,
    Progress,
    Warning,
    Error,
}

impl Tone {
    /// The icon's accessible name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Done => strings::TONE_DONE,
            Self::Info => strings::TONE_INFO,
            Self::Progress => strings::TONE_PROGRESS,
            Self::Warning => strings::TONE_WARNING,
            Self::Error => strings::TONE_ERROR,
        }
    }
}

/// The result row's sentence and its tone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultLine {
    pub sentence: String,
    pub tone: Tone,
}

/// Which outcome the group words: the last install when it ended after the last check as
/// installed, rolled back or failed, else the last check.
pub fn shown_outcome(updates: &v1::Updates) -> Option<&v1::UpdateOutcome> {
    let check = updates.last_check.as_ref();
    let install = updates.last_install.as_ref().filter(|install| {
        matches!(
            result_of(install),
            Some(UpdateResult::Installed | UpdateResult::RolledBack | UpdateResult::Failed)
        ) && check.is_none_or(|check| seconds(install) > seconds(check))
    });
    install.or(check)
}

/// A switch change or Check Now sent and not answered yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Watch {
    reads_left: u32,
    from: Option<(Option<i64>, i32)>,
}

/// The dialog's state: the agent's latest answer and the change on its way.
pub struct UpdatesModel {
    agent_version: Option<String>,
    served: Option<bool>,
    updates: Option<v1::Updates>,
    /// The switch's value sent and not answered yet.
    pending: Option<bool>,
    checking: bool,
    reading: bool,
    watch: Option<Watch>,
    read_error: Option<String>,
    action_error: Option<String>,
    time: Box<dyn TimeText>,
}

impl std::fmt::Debug for UpdatesModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdatesModel")
            .field("agent_version", &self.agent_version)
            .field("served", &self.served)
            .field("updates", &self.updates)
            .field("pending", &self.pending)
            .field("checking", &self.checking)
            .field("watch", &self.watch)
            .finish_non_exhaustive()
    }
}

impl UpdatesModel {
    pub fn new(time: Box<dyn TimeText>) -> Self {
        Self {
            agent_version: None,
            served: None,
            updates: None,
            pending: None,
            checking: false,
            reading: false,
            watch: None,
            read_error: None,
            action_error: None,
            time,
        }
    }

    /// Starts a read; `false` while one is on its way.
    pub fn begin_read(&mut self) -> bool {
        !std::mem::replace(&mut self.reading, true)
    }

    /// Takes a read's answer. A Check Now watch counts it, and ends once the result changed.
    pub fn finish_read(&mut self, answer: Result<UpdatesRead, CallFailure>) {
        self.reading = false;
        let read = match answer {
            Ok(read) => read,
            Err(failure) => {
                self.read_error = Some(names::describe(&failure));
                return;
            }
        };
        self.served = Some(serves_updates(read.info.contract_revision));
        self.agent_version = Some(read.info.version);
        match read.updates {
            Some(Ok(updates)) => {
                self.updates = Some(updates);
                self.read_error = None;
                self.follow_watch();
            }
            Some(Err(failure)) => self.read_error = Some(names::describe(&failure)),
            None => {
                self.updates = None;
                self.watch = None;
                self.read_error = None;
            }
        }
    }

    /// The agent is older than [`UPDATES_REVISION`]: the group says it needs a newer service.
    pub fn is_old_agent(&self) -> bool {
        self.served == Some(false)
    }

    /// The switch's value: the one on its way, else the agent's; `None` before the first read.
    pub fn enabled(&self) -> Option<bool> {
        self.pending
            .or_else(|| self.updates.as_ref().map(|updates| updates.enabled))
    }

    /// Whether the switch takes a change: read, and no change on its way.
    pub fn can_set(&self) -> bool {
        self.updates.is_some() && self.pending.is_none()
    }

    /// Starts turning automatic updates on or off; `None` when nothing changes or a change is
    /// on its way.
    pub fn begin_set_auto(&mut self, enabled: bool) -> Option<bool> {
        if !self.can_set() || self.enabled() == Some(enabled) {
            return None;
        }
        self.pending = Some(enabled);
        self.action_error = None;
        Some(enabled)
    }

    /// Takes the agent's answer to the switch; the app reads again after it.
    pub fn finish_set_auto(&mut self, answer: Result<(), CallFailure>) {
        let pending = self.pending.take();
        match answer {
            Ok(()) => {
                if let (Some(updates), Some(enabled)) = (&mut self.updates, pending) {
                    updates.enabled = enabled;
                }
            }
            Err(failure) => self.action_error = Some(names::describe(&failure)),
        }
    }

    /// Whether Check Now takes a press: read, no check on its way, and nothing installing.
    pub fn can_check(&self) -> bool {
        self.updates.is_some()
            && !self.checking
            && self.result_kind() != Some(UpdateResult::Installing)
    }

    /// Starts Check Now; `false` when it can't take a press.
    pub fn begin_check(&mut self) -> bool {
        if !self.can_check() {
            return false;
        }
        self.checking = true;
        self.action_error = None;
        self.watch = Some(Watch {
            reads_left: CHECK_READS,
            from: self.seen(),
        });
        true
    }

    /// Takes the agent's answer to Check Now. It answers at once; the reads that follow show
    /// how the check went.
    pub fn finish_check(&mut self, answer: Result<(), CallFailure>) {
        self.checking = false;
        if let Err(failure) = answer {
            self.watch = None;
            self.action_error = Some(names::describe(&failure));
        }
    }

    /// Whether the app still reads every [`CHECK_INTERVAL`] after Check Now.
    pub fn is_watching(&self) -> bool {
        self.watch.is_some() && !self.checking
    }

    /// The Installed row's value: "GrouPN 0.2.0".
    pub fn installed(&self) -> Option<String> {
        self.installed_version().map(strings::product_version)
    }

    /// The Installed row's subtitle while the service that runs is older than this app, as after
    /// an update that replaced the app and not the service.
    pub fn older_service(&self, app_version: &str) -> Option<String> {
        self.installed_version()
            .filter(|service| shared::is_older_version(service, app_version))
            .map(|service| strings::older_service(service, app_version))
    }

    /// The result row's title: "Last checked 12 min ago", or "Never checked"; `None` before the
    /// first read.
    pub fn checked_title(&self) -> Option<String> {
        let updates = self.updates.as_ref()?;
        Some(
            match updates
                .last_check
                .as_ref()
                .and_then(|check| self.when(check))
            {
                Some(when) => strings::last_checked(&when),
                None => strings::NEVER_CHECKED.to_owned(),
            },
        )
    }

    /// The result row's sentence, from the result code of the outcome [`shown_outcome`] picks.
    pub fn result(&self) -> Option<ResultLine> {
        let updates = self.updates.as_ref()?;
        let outcome = shown_outcome(updates)?;
        let version = outcome.version.as_deref();
        let latest = updates.latest_version.as_deref();
        let installed = self.installed_version().unwrap_or_default();
        let (sentence, tone) = match result_of(outcome)? {
            UpdateResult::UpToDate => (strings::UPDATE_UP_TO_DATE.to_owned(), Tone::Done),
            UpdateResult::Available => (strings::update_available(latest.or(version)), Tone::Info),
            UpdateResult::Installing => (
                strings::update_installing(version.or(latest)),
                Tone::Progress,
            ),
            UpdateResult::Installed => (
                strings::update_installed(
                    version.unwrap_or(installed),
                    self.when(outcome).as_deref(),
                ),
                Tone::Done,
            ),
            UpdateResult::RolledBack => (
                strings::update_rolled_back(version, installed),
                Tone::Warning,
            ),
            UpdateResult::Failed => (strings::update_failed(), Tone::Info),
            UpdateResult::Refused => (strings::update_refused(), Tone::Error),
            UpdateResult::NoBuild => (strings::update_no_build(), Tone::Info),
            UpdateResult::Unspecified => return None,
        };
        Some(ResultLine { sentence, tone })
    }

    /// Why the last read, switch change or check failed.
    pub fn error(&self) -> Option<&str> {
        self.action_error.as_deref().or(self.read_error.as_deref())
    }

    /// The About group's Versions value: "app 0.1.2 · service 0.2.0".
    pub fn versions(&self, app_version: &str) -> String {
        strings::versions(app_version, self.agent_version.as_deref())
    }

    fn installed_version(&self) -> Option<&str> {
        self.updates
            .as_ref()
            .map(|updates| updates.installed_version.as_str())
            .filter(|version| !version.is_empty())
            .or(self.agent_version.as_deref())
    }

    fn result_kind(&self) -> Option<UpdateResult> {
        self.updates
            .as_ref()
            .and_then(shown_outcome)
            .and_then(result_of)
    }

    fn seen(&self) -> Option<(Option<i64>, i32)> {
        self.updates
            .as_ref()
            .and_then(shown_outcome)
            .map(|outcome| (seconds(outcome), outcome.result))
    }

    fn follow_watch(&mut self) {
        let seen = self.seen();
        if let Some(watch) = &mut self.watch
            && !self.checking
        {
            watch.reads_left = watch.reads_left.saturating_sub(1);
            if watch.reads_left == 0 || seen != watch.from {
                self.watch = None;
            }
        }
    }

    /// "12 min ago" under a day, else "on December 3".
    fn when(&self, outcome: &v1::UpdateOutcome) -> Option<String> {
        let at = Timestamp::from_unix_seconds(seconds(outcome)?);
        Some(if self.time.now().seconds_since(at) < SECONDS_PER_DAY {
            LanText::new(&*self.time).ago(at)
        } else {
            strings::on_date(&self.time.describe(at))
        })
    }
}

fn result_of(outcome: &v1::UpdateOutcome) -> Option<UpdateResult> {
    UpdateResult::try_from(outcome.result).ok()
}

fn seconds(outcome: &v1::UpdateOutcome) -> Option<i64> {
    outcome.at.as_ref().map(|at| at.seconds)
}

#[cfg(test)]
mod tests {
    use contract::timestamp_to_proto;

    use super::*;
    use crate::status::tests::{FixedTime, NOW};

    const MINUTE: i64 = 60;

    fn outcome(result: UpdateResult, minutes_ago: i64, version: Option<&str>) -> v1::UpdateOutcome {
        v1::UpdateOutcome {
            at: Some(timestamp_to_proto(Timestamp::from_unix_seconds(
                NOW.unix_seconds() - minutes_ago * MINUTE,
            ))),
            result: result.into(),
            version: version.map(str::to_owned),
            detail: "The agent's own sentence.".to_owned(),
        }
    }

    fn updates(
        check: Option<v1::UpdateOutcome>,
        install: Option<v1::UpdateOutcome>,
    ) -> v1::Updates {
        v1::Updates {
            enabled: false,
            installed_version: "0.2.0".to_owned(),
            latest_version: Some("0.2.1".to_owned()),
            last_check: check,
            last_install: install,
        }
    }

    fn info(revision: u32) -> v1::AgentInfo {
        v1::AgentInfo {
            version: "0.2.0".to_owned(),
            contract_revision: revision,
        }
    }

    fn model_with(updates: v1::Updates) -> UpdatesModel {
        let mut model = UpdatesModel::new(Box::new(FixedTime));
        assert!(model.begin_read());
        model.finish_read(Ok(UpdatesRead {
            info: info(UPDATES_REVISION),
            updates: Some(Ok(updates)),
        }));
        model
    }

    fn checked(result: UpdateResult, version: Option<&str>) -> UpdatesModel {
        model_with(updates(Some(outcome(result, 12, version)), None))
    }

    fn line(model: &UpdatesModel) -> (String, Tone) {
        let line = model.result().unwrap();
        (line.sentence, line.tone)
    }

    fn pair(sentence: &str, tone: Tone) -> (String, Tone) {
        (sentence.to_owned(), tone)
    }

    #[test]
    fn test_an_older_service_is_named_only_while_it_is_older() {
        let model = checked(UpdateResult::UpToDate, None);
        assert_eq!(
            model.older_service("0.2.1").as_deref(),
            Some("The GrouPN service is still 0.2.0. This app is 0.2.1.")
        );
        assert_eq!(model.older_service("0.2.0"), None);
        assert_eq!(model.older_service("0.1.2"), None);
        let unread = UpdatesModel::new(Box::new(FixedTime));
        assert_eq!(unread.older_service("0.2.1"), None);
    }

    #[test]
    fn test_each_check_result_reads_as_its_sentence() {
        let cases = [
            (
                UpdateResult::UpToDate,
                None,
                pair("You have the newest release.", Tone::Done),
            ),
            (
                UpdateResult::Available,
                Some("0.2.1"),
                pair(
                    "GrouPN 0.2.1 is out. Turn on automatic updates to install it.",
                    Tone::Info,
                ),
            ),
            (
                UpdateResult::Installing,
                Some("0.2.1"),
                pair(
                    "Installing GrouPN 0.2.1. Your connection stays up.",
                    Tone::Progress,
                ),
            ),
            (
                UpdateResult::Failed,
                None,
                pair(
                    "Couldn't check or install the update. GrouPN tries again later.",
                    Tone::Info,
                ),
            ),
            (
                UpdateResult::Refused,
                Some("0.2.1"),
                pair(
                    "The newest release isn't signed by GrouPN, so nothing was installed.",
                    Tone::Error,
                ),
            ),
            (
                UpdateResult::NoBuild,
                None,
                pair(
                    "This copy of GrouPN wasn't installed from a release package, so it \
                     doesn't update itself.",
                    Tone::Info,
                ),
            ),
        ];
        for (result, version, expected) in cases {
            assert_eq!(line(&checked(result, version)), expected, "{result:?}");
        }
    }

    #[test]
    fn test_each_install_result_reads_as_its_sentence() {
        let installed = |result, version| {
            model_with(updates(
                Some(outcome(UpdateResult::Available, 30, Some("0.2.1"))),
                Some(outcome(result, 12, version)),
            ))
        };

        assert_eq!(
            line(&installed(UpdateResult::Installed, Some("0.2.1"))),
            pair("GrouPN 0.2.1 was installed 12 min ago.", Tone::Done)
        );
        assert_eq!(
            line(&installed(UpdateResult::RolledBack, Some("0.2.1"))),
            pair(
                "GrouPN 0.2.1 couldn't reach your hub, so 0.2.0 came back. This device skips \
                 0.2.1.",
                Tone::Warning
            )
        );
        assert_eq!(line(&installed(UpdateResult::Failed, None)).1, Tone::Info);
    }

    #[test]
    fn test_the_agents_detail_sentence_is_never_shown() {
        let model = checked(UpdateResult::Failed, None);

        assert!(!line(&model).0.contains("agent's own"));
    }

    #[test]
    fn test_an_unknown_or_unspecified_result_has_no_sentence() {
        let mut unknown = outcome(UpdateResult::UpToDate, 12, None);
        unknown.result = 99;

        assert_eq!(model_with(updates(Some(unknown), None)).result(), None);
        assert_eq!(checked(UpdateResult::Unspecified, None).result(), None);
    }

    #[test]
    fn test_an_install_newer_than_the_check_is_shown() {
        let check = outcome(UpdateResult::Available, 30, Some("0.2.1"));
        let install = outcome(UpdateResult::Installed, 12, Some("0.2.1"));

        let shown = updates(Some(check), Some(install.clone()));
        assert_eq!(shown_outcome(&shown), Some(&install));
    }

    #[test]
    fn test_an_install_older_than_the_check_gives_way_to_it() {
        let check = outcome(UpdateResult::UpToDate, 5, None);
        let install = outcome(UpdateResult::Installed, 12, Some("0.2.1"));

        let shown = updates(Some(check.clone()), Some(install));
        assert_eq!(shown_outcome(&shown), Some(&check));
    }

    #[test]
    fn test_only_an_ended_install_counts() {
        let check = outcome(UpdateResult::Available, 30, Some("0.2.1"));
        for result in [
            UpdateResult::Installing,
            UpdateResult::Refused,
            UpdateResult::NoBuild,
            UpdateResult::UpToDate,
        ] {
            let install = outcome(result, 12, Some("0.2.1"));
            let shown = updates(Some(check.clone()), Some(install));
            assert_eq!(shown_outcome(&shown), Some(&check), "{result:?}");
        }
        for result in [
            UpdateResult::Installed,
            UpdateResult::RolledBack,
            UpdateResult::Failed,
        ] {
            let install = outcome(result, 12, Some("0.2.1"));
            let shown = updates(Some(check.clone()), Some(install.clone()));
            assert_eq!(shown_outcome(&shown), Some(&install), "{result:?}");
        }
    }

    #[test]
    fn test_an_install_without_a_check_is_shown() {
        let install = outcome(UpdateResult::RolledBack, 12, Some("0.2.1"));

        let shown = updates(None, Some(install.clone()));
        assert_eq!(shown_outcome(&shown), Some(&install));
    }

    #[test]
    fn test_the_checked_title_is_relative_or_never() {
        assert_eq!(
            checked(UpdateResult::UpToDate, None)
                .checked_title()
                .as_deref(),
            Some("Last checked 12 min ago")
        );
        let old = model_with(updates(
            Some(outcome(UpdateResult::UpToDate, 3 * 24 * 60, None)),
            None,
        ));
        assert_eq!(
            old.checked_title().as_deref(),
            Some("Last checked on 09:14")
        );
        let never = model_with(updates(None, None));
        assert_eq!(never.checked_title().as_deref(), Some("Never checked"));
        assert_eq!(never.result(), None);
        assert_eq!(
            UpdatesModel::new(Box::new(FixedTime)).checked_title(),
            None,
            "nothing before the first read"
        );
    }

    #[test]
    fn test_an_old_agent_needs_a_newer_service() {
        assert!(!serves_updates(9));
        assert!(serves_updates(UPDATES_REVISION));
        let mut model = UpdatesModel::new(Box::new(FixedTime));
        model.begin_read();
        model.finish_read(Ok(UpdatesRead {
            info: info(9),
            updates: None,
        }));

        assert!(model.is_old_agent());
        assert_eq!(
            strings::updates_need_newer_service(),
            "Automatic updates need a newer GrouPN service."
        );
        assert!(!model.can_check());
        assert!(!model.can_set());
        assert_eq!(model.error(), None);
        assert_eq!(model.versions("0.1.2"), "app 0.1.2 · service 0.2.0");
    }

    #[test]
    fn test_versions_name_the_app_alone_before_the_agent_answers() {
        let mut model = UpdatesModel::new(Box::new(FixedTime));
        assert_eq!(model.versions("0.1.2"), "app 0.1.2");

        model.begin_read();
        model.finish_read(Err(CallFailure::Unavailable));
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
        assert!(!model.is_old_agent());
        assert_eq!(model.installed(), None);
    }

    #[test]
    fn test_one_read_at_a_time() {
        let mut model = UpdatesModel::new(Box::new(FixedTime));
        assert!(model.begin_read());
        assert!(!model.begin_read());
        model.finish_read(Err(CallFailure::Unavailable));
        assert!(model.begin_read());
    }

    #[test]
    fn test_the_switch_sends_a_change_once_and_keeps_a_refusal() {
        let mut model = checked(UpdateResult::Available, Some("0.2.1"));
        assert_eq!(model.enabled(), Some(false));
        assert_eq!(model.installed().as_deref(), Some("GrouPN 0.2.0"));
        assert_eq!(model.begin_set_auto(false), None, "no change");

        assert_eq!(model.begin_set_auto(true), Some(true));
        assert_eq!(model.enabled(), Some(true));
        assert!(!model.can_set());
        assert_eq!(model.begin_set_auto(false), None, "one change at a time");
        model.finish_set_auto(Ok(()));
        assert_eq!(model.enabled(), Some(true));

        model.begin_set_auto(false);
        model.finish_set_auto(Err(CallFailure::Fault));
        assert_eq!(model.enabled(), Some(true));
        let refused = Some("The GrouPN service ran into a problem. Try again.");
        assert_eq!(model.error(), refused);
        model.begin_read();
        model.finish_read(Ok(UpdatesRead {
            info: info(UPDATES_REVISION),
            updates: Some(Ok(updates(None, None))),
        }));
        assert_eq!(
            model.error(),
            refused,
            "the read after it keeps the refusal"
        );
    }

    #[test]
    fn test_check_now_reads_until_the_result_changes() {
        let mut model = checked(UpdateResult::UpToDate, None);
        assert!(model.begin_check());
        assert!(!model.can_check());
        assert!(!model.is_watching(), "not before the agent answers");
        model.finish_check(Ok(()));
        assert!(model.is_watching());

        let read = |model: &mut UpdatesModel, check| {
            model.begin_read();
            model.finish_read(Ok(UpdatesRead {
                info: info(UPDATES_REVISION),
                updates: Some(Ok(updates(Some(check), None))),
            }));
        };
        read(&mut model, outcome(UpdateResult::UpToDate, 12, None));
        assert!(model.is_watching(), "the same result");
        read(
            &mut model,
            outcome(UpdateResult::Installing, 0, Some("0.2.1")),
        );
        assert!(!model.is_watching());
        assert!(!model.can_check(), "no check while installing");
    }

    #[test]
    fn test_check_now_stops_reading_after_its_reads() {
        let mut model = checked(UpdateResult::UpToDate, None);
        model.begin_check();
        model.finish_check(Ok(()));
        for _ in 0..CHECK_READS {
            assert!(model.is_watching());
            model.begin_read();
            model.finish_read(Ok(UpdatesRead {
                info: info(UPDATES_REVISION),
                updates: Some(Ok(updates(
                    Some(outcome(UpdateResult::UpToDate, 12, None)),
                    None,
                ))),
            }));
        }
        assert!(!model.is_watching());
    }

    #[test]
    fn test_a_refused_check_says_why_and_stops_watching() {
        let mut model = checked(UpdateResult::UpToDate, None);
        model.begin_check();
        model.finish_check(Err(CallFailure::Unavailable));

        assert!(!model.is_watching());
        assert!(model.can_check());
        assert_eq!(model.error(), Some("Can't reach the GrouPN service."));
    }
}

//! The agent over its Unix socket: which socket to use, the calls the app makes, and the status
//! stream with its retry loop.
//!
//! Every call opens its own channel, as the macOS app does (M0.4), so a restarted agent is found
//! again with no connection backoff in the way.

use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};

use contract::{
    BundleSummary,
    v1::{self, agent_client::AgentClient},
};
use shared::{AgentStatus, Profile};
use tokio::{sync::Notify, time};
use tonic::{Code, Response, Status, transport::Channel};

use crate::CallFailure;

/// How long opening the socket may take before the agent counts as not there.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a call may take before the agent counts as not answering.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the app waits before asking a missing agent again.
pub const RETRY_INTERVAL: Duration = Duration::from_secs(5);

/// The command-line option that names the socket.
pub const SOCKET_OPTION: &str = "--agent-socket";
/// The environment variable that names the socket.
pub const SOCKET_VARIABLE: &str = "GROUPN_AGENT_SOCKET";
/// The word that stands for the fake agent's socket: `--agent-socket fake`.
pub const FAKE_AGENT_NAME: &str = "fake";
/// The fake agent's socket file in the temporary folder, as `fake-agent` makes it.
pub const FAKE_AGENT_FILE: &str = "groupn-fake-agent.sock";

/// Picks the socket: `--agent-socket PATH`, then `GROUPN_AGENT_SOCKET`, then the agent
/// service's socket. `fake` stands for the fake agent's socket in `temp_dir`.
pub fn resolve_socket(arguments: &[String], variable: Option<&str>, temp_dir: &Path) -> PathBuf {
    let from_arguments = arguments
        .iter()
        .position(|argument| argument == SOCKET_OPTION)
        .and_then(|index| arguments.get(index + 1));
    let named = from_arguments
        .map(String::as_str)
        .or(variable)
        .unwrap_or_default()
        .trim();
    match named {
        "" => PathBuf::from(ipc::DEFAULT_SOCKET),
        FAKE_AGENT_NAME => temp_dir.join(FAKE_AGENT_FILE),
        path => PathBuf::from(path),
    }
}

/// What the status stream reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusEvent {
    Status(Box<AgentStatus>),
    /// The stream ended or could not start; the agent is asked again later.
    Unreachable,
}

/// The calls the app makes to the agent at one socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    socket: PathBuf,
}

impl Gateway {
    pub fn new(socket: PathBuf) -> Self {
        Self { socket }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Connects with the selection the agent keeps.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn connect(&self) -> Result<(), CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent.connect(v1::ConnectRequest { selection: None }).await
            })
            .await?;
        answer(response.result.map(|result| match result {
            v1::connect_response::Result::Done(_) => Ok(()),
            v1::connect_response::Result::Error(error) => Err(error),
        }))
    }

    /// Disconnects, which also cancels a connect in progress.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn disconnect(&self) -> Result<(), CallFailure> {
        let response = self
            .unary(|mut agent| async move { agent.disconnect(v1::DisconnectRequest {}).await })
            .await?;
        answer(response.result.map(|result| match result {
            v1::disconnect_response::Result::Done(_) => Ok(()),
            v1::disconnect_response::Result::Error(error) => Err(error),
        }))
    }

    /// Asks the agent what a bundle file holds, without importing it.
    ///
    /// # Errors
    /// The agent's refusal (not a bundle, a phone's bundle), or why it did not answer.
    pub async fn preview_bundle(&self, bundle: Vec<u8>) -> Result<BundleSummary, CallFailure> {
        let response = self
            .unary(|mut agent| async move {
                agent
                    .preview_bundle(v1::PreviewBundleRequest { bundle })
                    .await
            })
            .await?;
        summary(response.result.map(|result| match result {
            v1::preview_bundle_response::Result::Summary(summary) => Ok(summary),
            v1::preview_bundle_response::Result::Error(error) => Err(error),
        }))
    }

    /// Imports a bundle, and connects with `start_profile` when `connect` is set.
    ///
    /// # Errors
    /// The agent's refusal, or why it did not answer.
    pub async fn import_bundle(
        &self,
        bundle: Vec<u8>,
        start_profile: Profile,
        connect: bool,
    ) -> Result<BundleSummary, CallFailure> {
        let request = v1::ImportBundleRequest {
            bundle,
            start_profile: profile_value(start_profile),
            connect,
        };
        let response = self
            .unary(|mut agent| async move { agent.import_bundle(request).await })
            .await?;
        summary(response.result.map(|result| match result {
            v1::import_bundle_response::Result::Summary(summary) => Ok(summary),
            v1::import_bundle_response::Result::Error(error) => Err(error),
        }))
    }

    /// Hands every status of the agent's stream to `on_status` until the stream ends, and
    /// returns why it ended.
    pub async fn watch_status(&self, mut on_status: impl FnMut(AgentStatus)) -> CallFailure {
        let mut agent = match self.client().await {
            Ok(agent) => agent,
            Err(failure) => return failure,
        };
        let started =
            time::timeout(CALL_TIMEOUT, agent.watch_status(v1::WatchStatusRequest {})).await;
        let mut stream = match started {
            Ok(Ok(response)) => response.into_inner(),
            Ok(Err(status)) => return failure_of(&status),
            Err(_) => return CallFailure::Unavailable,
        };
        loop {
            match stream.message().await {
                Ok(Some(message)) => match message.status.map(AgentStatus::try_from) {
                    Some(Ok(status)) => on_status(status),
                    Some(Err(_)) | None => return CallFailure::Fault,
                },
                // The agent ends the stream when it stops (M3.1).
                Ok(None) => return CallFailure::Unavailable,
                Err(status) => return failure_of(&status),
            }
        }
    }

    async fn client(&self) -> Result<AgentClient<Channel>, CallFailure> {
        match time::timeout(CONNECT_TIMEOUT, ipc::uds::channel(&self.socket)).await {
            Ok(Ok(channel)) => Ok(AgentClient::new(channel)),
            Ok(Err(_)) | Err(_) => Err(CallFailure::Unavailable),
        }
    }

    async fn unary<T, F, Fut>(&self, call: F) -> Result<T, CallFailure>
    where
        F: FnOnce(AgentClient<Channel>) -> Fut,
        Fut: Future<Output = Result<Response<T>, Status>>,
    {
        let agent = self.client().await?;
        match time::timeout(CALL_TIMEOUT, call(agent)).await {
            Ok(Ok(response)) => Ok(response.into_inner()),
            Ok(Err(status)) => Err(failure_of(&status)),
            Err(_) => Err(CallFailure::Unavailable),
        }
    }
}

/// Follows the agent's status for as long as the future runs. While the agent is away it
/// reports [`StatusEvent::Unreachable`] and asks again after `interval`, or at once when `retry`
/// is notified (Try Again).
pub async fn follow_status(
    gateway: &Gateway,
    retry: &Notify,
    interval: Duration,
    mut sink: impl FnMut(StatusEvent),
) {
    loop {
        gateway
            .watch_status(|status| sink(StatusEvent::Status(Box::new(status))))
            .await;
        sink(StatusEvent::Unreachable);
        tokio::select! {
            () = time::sleep(interval) => {}
            () = retry.notified() => {}
        }
    }
}

/// Reads a failure below the contract: the agent away, or a fault.
pub fn failure_of(status: &Status) -> CallFailure {
    match status.code() {
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled => CallFailure::Unavailable,
        _ => CallFailure::Fault,
    }
}

fn answer<T>(result: Option<Result<T, v1::Error>>) -> Result<T, CallFailure> {
    match result {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => {
            Err(contract::Error::try_from(error).map_or(CallFailure::Fault, CallFailure::Refused))
        }
        None => Err(CallFailure::Fault),
    }
}

fn summary(
    result: Option<Result<v1::BundleSummary, v1::Error>>,
) -> Result<BundleSummary, CallFailure> {
    answer(result)
        .and_then(|summary| BundleSummary::try_from(summary).map_err(|_| CallFailure::Fault))
}

fn profile_value(profile: Profile) -> i32 {
    let value = match profile {
        Profile::Lan => v1::Profile::Lan,
        Profile::Internet => v1::Profile::Internet,
        Profile::Full => v1::Profile::Full,
    };
    value.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(items: &[&str]) -> Vec<String> {
        items.iter().map(|&item| item.to_owned()).collect()
    }

    #[test]
    fn test_resolve_socket_defaults_to_the_agent_service() {
        let socket = resolve_socket(&arguments(&["groupn-linux"]), None, Path::new("/tmp"));

        assert_eq!(socket, Path::new(ipc::DEFAULT_SOCKET));
    }

    #[test]
    fn test_resolve_socket_option_wins_over_variable() {
        let socket = resolve_socket(
            &arguments(&["groupn-linux", "--agent-socket", "/run/a.sock"]),
            Some("/run/b.sock"),
            Path::new("/tmp"),
        );

        assert_eq!(socket, Path::new("/run/a.sock"));
    }

    #[test]
    fn test_resolve_socket_variable_and_fake_name() {
        let temp = Path::new("/tmp/x");

        assert_eq!(
            resolve_socket(&arguments(&["app"]), Some(" /run/b.sock "), temp),
            Path::new("/run/b.sock")
        );
        assert_eq!(
            resolve_socket(&arguments(&["app", "--agent-socket", "fake"]), None, temp),
            Path::new("/tmp/x/groupn-fake-agent.sock")
        );
        assert_eq!(
            resolve_socket(&arguments(&["app", "--agent-socket"]), Some("  "), temp),
            Path::new(ipc::DEFAULT_SOCKET)
        );
    }

    #[test]
    fn test_failure_of_reads_away_codes_as_unavailable() {
        assert_eq!(
            failure_of(&Status::unavailable("gone")),
            CallFailure::Unavailable
        );
        assert_eq!(
            failure_of(&Status::deadline_exceeded("slow")),
            CallFailure::Unavailable
        );
        assert_eq!(failure_of(&Status::internal("bug")), CallFailure::Fault);
        assert_eq!(
            failure_of(&Status::unimplemented("M5.2")),
            CallFailure::Fault
        );
    }

    #[test]
    fn test_answer_without_a_result_is_a_fault() {
        assert_eq!(answer::<()>(None), Err(CallFailure::Fault));
    }
}

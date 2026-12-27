//! Admin calls relayed to a stub companion (M3.3): the requests the agent sends, the answers
//! it maps, refusals and an unreachable server, exported bundles rendered as files, and the
//! server settings read.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
};

use contract::{AgentError, v1};
use serde_json::json;
use shared::{
    AdminOutcome, DeviceKind, Exit, Peer, Profile, Selection,
    api::{ApiError, CDN_OFF_STEP},
    bundle::BundleFile,
};
use tempfile::TempDir;
use tokio::sync::watch;
use tonic::Request;
use v1::agent_server::Agent as _;

use crate::{
    Agent, AgentHandle, Parts, Settings,
    companion::{Companion, stub},
    fake::{FakeClock, FakeProbe, FakeRouter, FakeTransport, FakeTunnel, sample_profile},
    resume::Start,
    rpc::AgentService,
    store::Store,
};

/// A companion address no test expects an answer from (the discard port).
const UNUSED: SocketAddr = SocketAddr::V4(std::net::SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9));

/// An agent on fake parts; admin calls only read its status, so most tests never run it.
fn agent_handle(running: bool) -> AgentHandle {
    let parts = Parts {
        transport: Arc::new(FakeTransport::default()),
        router: Arc::new(FakeRouter::default()),
        tunnel: Arc::new(FakeTunnel::default()),
        probe: Arc::new(FakeProbe::default()),
        clock: FakeClock::default(),
    };
    let settings = Settings {
        frame_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        ..Settings::default()
    };
    let (agent, handle) = Agent::new(parts, settings);
    if running {
        tokio::spawn(agent.run());
    }
    handle
}

/// The service over `handle`, relaying to `companion`, with its state folder.
async fn service_on(handle: AgentHandle, companion: Companion) -> (AgentService, TempDir) {
    let state = tempfile::tempdir().unwrap();
    let (_stop, stopping) = watch::channel(false);
    let service = AgentService::restore(
        handle,
        Store::in_dir(state.path()),
        stopping,
        Start::default(),
    )
    .await
    .unwrap()
    .with_companion(companion);
    (service, state)
}

/// The service over an agent connected in the lan profile, where the companion is reached.
async fn service(companion: Companion) -> (AgentService, TempDir) {
    let handle = agent_handle(true);
    let selection = Selection {
        profile: Profile::Lan,
        exit: Exit::Reality,
    };
    handle.import(sample_profile(), selection).await.unwrap();
    handle.connect(None).await.unwrap();
    service_on(handle, companion).await
}

fn signed() -> v1::RunAdminActionRequest {
    v1::RunAdminActionRequest {
        nonce: "0f".repeat(32),
        signature: "-----BEGIN SSH SIGNATURE-----\nU1NIU0lH\n-----END SSH SIGNATURE-----\n"
            .to_owned(),
    }
}

fn exported(profile: &shared::ClientProfile) -> String {
    serde_json::to_string(&AdminOutcome::BundleExported {
        profile: Box::new(profile.clone()),
    })
    .unwrap()
}

fn outcome(response: v1::RunAdminActionResponse) -> v1::admin_outcome::Outcome {
    match response.result.unwrap() {
        v1::run_admin_action_response::Result::Outcome(outcome) => outcome.outcome.unwrap(),
        v1::run_admin_action_response::Result::Error(error) => panic!("refused: {error:?}"),
    }
}

#[tokio::test]
async fn test_challenge_is_relayed_and_mapped() {
    let answer = json!({"nonce": "0f".repeat(32), "action": {"action": "unlock"},
        "issued_at": 1_764_800_000, "expires_at": 1_764_800_060,
        "message": "GrouPN admin challenge v1\n"});
    let stub = stub::serve(vec![("200 OK", answer.to_string())]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let request = v1::CreateAdminChallengeRequest {
        action: Some(v1::AdminAction {
            action: Some(v1::admin_action::Action::Unlock(
                v1::admin_action::Unlock {},
            )),
        }),
    };
    let response = service
        .create_admin_challenge(Request::new(request))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::create_admin_challenge_response::Result::Challenge(challenge)) = response.result
    else {
        panic!("expected a challenge: {response:?}");
    };
    assert_eq!(challenge.message, "GrouPN admin challenge v1\n");
    assert_eq!(challenge.nonce, "0f".repeat(32));
    assert_eq!(
        stub.seen.lock().unwrap()[0].body,
        r#"{"action":{"action":"unlock"}}"#
    );
}

#[tokio::test]
async fn test_refusal_of_the_server_comes_back_typed() {
    let body = json!({"error": {"code": "key_not_admin"}}).to_string();
    let stub = stub::serve(vec![("401 Unauthorized", body)]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .run_admin_action(Request::new(signed()))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::run_admin_action_response::Result::Error(error)) = response.result else {
        panic!("expected a refusal: {response:?}");
    };
    assert_eq!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Server(ApiError::KeyNotAdmin)
    );
    let seen = stub.seen.lock().unwrap()[0].clone();
    assert_eq!(seen.line, "POST /v1/admin/action HTTP/1.1");
    assert!(seen.body.contains(r#""nonce":"0f0f"#), "{}", seen.body);
}

#[tokio::test]
async fn test_unreachable_server_is_server_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let (service, _state) = service(Companion::new(address)).await;
    let response = service
        .get_audit_log(Request::new(v1::GetAuditLogRequest { limit: 0 }))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_audit_log_response::Result::Error(error)) = response.result else {
        panic!("expected a refusal: {response:?}");
    };
    assert_eq!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Agent(AgentError::ServerUnreachable)
    );
}

fn set_names() -> v1::CreateAdminChallengeRequest {
    let action = v1::admin_action::SetPeerNames {
        name: "nas-04".to_owned(),
        names: vec!["bank".to_owned()],
    };
    v1::CreateAdminChallengeRequest {
        action: Some(v1::AdminAction {
            action: Some(v1::admin_action::Action::SetPeerNames(action)),
        }),
    }
}

#[tokio::test]
async fn test_names_for_a_hub_that_is_too_old_are_refused_before_a_challenge() {
    let older = json!({"peers": []}).to_string();
    let stub = stub::serve(vec![("200 OK", older)]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .create_admin_challenge(Request::new(set_names()))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::create_admin_challenge_response::Result::Error(error)) = response.result else {
        panic!("expected a refusal: {response:?}");
    };
    let contract::Error::Agent(AgentError::ApplyFailed { detail }) =
        contract::Error::try_from(error).unwrap()
    else {
        panic!("expected a sentence");
    };
    assert!(detail.contains("too old for names set by hand"), "{detail}");
    let seen = stub.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].line, "GET /v1/peers HTTP/1.1");
}

#[tokio::test]
async fn test_names_for_a_hub_that_takes_them_get_their_challenge() {
    let newer = json!({"peers": [], "names": []}).to_string();
    let action = json!({"action": "set_peer_names", "name": "nas-04", "names": ["bank"]});
    let answer = json!({"nonce": "0f".repeat(32), "action": action,
        "issued_at": 1, "expires_at": 61, "message": "text\n"});
    let stub = stub::serve(vec![("200 OK", newer), ("200 OK", answer.to_string())]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .create_admin_challenge(Request::new(set_names()))
        .await
        .unwrap()
        .into_inner();
    assert!(matches!(
        response.result,
        Some(v1::create_admin_challenge_response::Result::Challenge(_))
    ));
    let seen = stub.seen.lock().unwrap();
    assert_eq!(seen[1].body, json!({"action": action}).to_string());
}

#[tokio::test]
async fn test_audit_log_of_a_newer_hub_is_read_but_for_what_is_unknown() {
    let log = json!({"entries": [
        {"at": 6, "action": {"action": "added_later", "name": "nas-04"},
            "signer": null, "outcome": {"result": "done"}},
        {"at": 5, "action": {"action": "unlock"},
            "signer": null, "outcome": {"result": "done"}},
    ]});
    let stub = stub::serve(vec![("200 OK", log.to_string())]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .get_audit_log(Request::new(v1::GetAuditLogRequest { limit: 0 }))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_audit_log_response::Result::Log(log)) = response.result else {
        panic!("expected the log: {response:?}");
    };
    assert_eq!(log.entries.len(), 2);
    assert!(log.entries[0].action.is_none());
    assert!(log.entries[1].action.is_some());
    assert_eq!(
        stub.seen.lock().unwrap()[0].line,
        "GET /v1/admin/audit?newer=true HTTP/1.1"
    );
}

#[tokio::test]
async fn test_malformed_signature_never_reaches_the_server() {
    let (service, _state) = service(Companion::new(UNUSED)).await;
    let mut request = signed();
    request.signature = "not armored".to_owned();
    let status = service
        .run_admin_action(Request::new(request))
        .await
        .unwrap_err();
    assert_eq!(status.code(), tonic::Code::InvalidArgument);
}

#[tokio::test]
async fn test_exported_node_bundle_is_one_groupn_file() {
    let profile = sample_profile();
    let stub = stub::serve(vec![("200 OK", exported(&profile))]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .run_admin_action(Request::new(signed()))
        .await
        .unwrap()
        .into_inner();
    let v1::admin_outcome::Outcome::BundleExported(bundle) = outcome(response) else {
        panic!("expected a bundle");
    };
    let file = bundle.file.unwrap();
    assert_eq!(file.name, "desk-01.groupn");
    assert_eq!(bundle.files, std::slice::from_ref(&file));
    assert_eq!(BundleFile::read(&file.content).unwrap(), profile);
}

#[tokio::test]
async fn test_internet_profile_has_no_path_to_the_server() {
    let handle = agent_handle(true);
    let internet = Selection {
        profile: Profile::Internet,
        exit: Exit::Reality,
    };
    handle.import(sample_profile(), internet).await.unwrap();
    handle.connect(None).await.unwrap();
    let (service, _state) = service_on(handle, Companion::new(UNUSED)).await;
    let response = service
        .get_audit_log(Request::new(v1::GetAuditLogRequest { limit: 0 }))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_audit_log_response::Result::Error(error)) = response.result else {
        panic!("expected a refusal: {response:?}");
    };
    assert_eq!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Agent(AgentError::LanUnavailable {
            profile: Profile::Internet
        })
    );
}

/// What every call that reaches the companion answers, as the contract's refusal; `None` where
/// the call was answered.
async fn refusals(service: &AgentService) -> Vec<(&'static str, Option<contract::Error>)> {
    fn error(error: Option<v1::Error>) -> Option<contract::Error> {
        error.map(|error| contract::Error::try_from(error).unwrap())
    }
    let challenge = v1::CreateAdminChallengeRequest {
        action: Some(v1::AdminAction {
            action: Some(v1::admin_action::Action::Unlock(
                v1::admin_action::Unlock {},
            )),
        }),
    };
    let peers = service.list_peers(Request::new(v1::ListPeersRequest {}));
    let free = service.list_free_addresses(Request::new(v1::ListFreeAddressesRequest {}));
    let moved = service.request_address(Request::new(v1::RequestAddressRequest { host: 40 }));
    let audit = service.get_audit_log(Request::new(v1::GetAuditLogRequest { limit: 0 }));
    let settings = service.get_server_settings(Request::new(v1::GetServerSettingsRequest {}));
    let asked = service.create_admin_challenge(Request::new(challenge));
    let run = service.run_admin_action(Request::new(signed()));
    let (peers, free, moved, audit, settings, asked, run) =
        tokio::join!(peers, free, moved, audit, settings, asked, run);
    vec![
        (
            "peers",
            error(match peers.unwrap().into_inner().result {
                Some(v1::list_peers_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "free addresses",
            error(match free.unwrap().into_inner().result {
                Some(v1::list_free_addresses_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "request address",
            error(match moved.unwrap().into_inner().result {
                Some(v1::request_address_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "audit log",
            error(match audit.unwrap().into_inner().result {
                Some(v1::get_audit_log_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "server settings",
            error(match settings.unwrap().into_inner().result {
                Some(v1::get_server_settings_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "admin challenge",
            error(match asked.unwrap().into_inner().result {
                Some(v1::create_admin_challenge_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
        (
            "admin action",
            error(match run.unwrap().into_inner().result {
                Some(v1::run_admin_action_response::Result::Error(e)) => Some(e),
                _ => None,
            }),
        ),
    ]
}

/// nas-04 announcing tcp/22 at `level`, for the agent to keep a pin for.
fn nas_known(level: shared::AccessLevel) -> crate::pins::Known {
    let peer = Peer::new(
        "nas-04".parse().unwrap(),
        DeviceKind::Node,
        21.try_into().unwrap(),
        Vec::new(),
    )
    .unwrap();
    let service = shared::ServiceSpec {
        name: "SSH".parse().unwrap(),
        protocol: shared::Protocol::Tcp,
        port: std::num::NonZeroU16::new(22).unwrap(),
        level,
    };
    let entry = shared::ServiceEntry {
        peer: peer.name().clone(),
        service,
        reachability: shared::Reachability::NotChecked,
    };
    crate::pins::Known {
        peers: vec![peer],
        services: vec![contract::ServiceView::from(entry)],
    }
}

#[tokio::test]
async fn test_no_call_reaches_the_companion_outside_lan_and_full() {
    use shared::AccessLevel::{Full, Internet};

    let not_connected = contract::Error::Agent(AgentError::NotConnected);
    let internet_only = contract::Error::Agent(AgentError::LanUnavailable {
        profile: Profile::Internet,
    });
    // (the profile, whether it is connected, the level of the service kept, the refusal)
    let cases = [
        (Profile::Lan, false, None, &not_connected),
        (Profile::Full, false, Some(Full), &not_connected),
        (Profile::Internet, false, Some(Full), &not_connected),
        (Profile::Internet, true, None, &internet_only),
        (Profile::Internet, true, Some(Internet), &internet_only),
    ];
    for (profile, connected, kept, wanted) in cases {
        let stub = stub::serve(Vec::new()).await;
        let handle = agent_handle(true);
        let selection = Selection {
            profile,
            exit: Exit::Reality,
        };
        handle.import(sample_profile(), selection).await.unwrap();
        if let Some(level) = kept {
            handle.set_services(nas_known(level)).await.unwrap();
        }
        if connected {
            handle.connect(None).await.unwrap();
        }
        let status = handle.status().borrow().clone();
        assert_eq!(
            status.services_kept,
            u32::from(kept.is_some()),
            "{profile} connected {connected}"
        );
        let (service, _state) = service_on(handle, Companion::new(stub.address)).await;

        for (call, refused) in refusals(&service).await {
            assert_eq!(
                refused.as_ref(),
                Some(wanted),
                "{call}: {profile} connected {connected} kept {kept:?}"
            );
        }
        let announce = v1::SetLocalServicesRequest {
            services: Vec::new(),
        };
        service
            .set_local_services(Request::new(announce))
            .await
            .unwrap();

        assert!(
            stub.seen.lock().unwrap().is_empty(),
            "a call went out in {profile}, connected {connected}, kept {kept:?}"
        );
    }
}

#[tokio::test]
async fn test_the_companion_is_called_while_connected_in_lan_and_full() {
    for profile in [Profile::Lan, Profile::Full] {
        let stub = stub::serve(vec![("200 OK", r#"{"peers":[]}"#.to_owned())]).await;
        let handle = agent_handle(true);
        let selection = Selection {
            profile,
            exit: Exit::Reality,
        };
        handle.import(sample_profile(), selection).await.unwrap();
        handle.connect(None).await.unwrap();
        let (service, _state) = service_on(handle, Companion::new(stub.address)).await;

        let response = service
            .list_peers(Request::new(v1::ListPeersRequest {}))
            .await
            .unwrap()
            .into_inner();

        assert!(
            matches!(
                response.result,
                Some(v1::list_peers_response::Result::Peers(_))
            ),
            "{profile}: {response:?}"
        );
        assert_eq!(stub.seen.lock().unwrap().len(), 1, "{profile}");
    }
}

#[tokio::test]
async fn test_exported_phone_bundle_is_its_sing_box_profiles() {
    let mut profile = sample_profile();
    profile.peer = Peer::new(
        "phone-05".parse().unwrap(),
        DeviceKind::App,
        profile.peer.host(),
        vec![],
    )
    .unwrap();
    let stub = stub::serve(vec![("200 OK", exported(&profile))]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .run_admin_action(Request::new(signed()))
        .await
        .unwrap()
        .into_inner();
    let v1::admin_outcome::Outcome::BundleExported(bundle) = outcome(response) else {
        panic!("expected a bundle");
    };
    assert_eq!(bundle.file, None);
    let names: Vec<&str> = bundle.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    assert!(names.contains(&"sing-box-full.json"));
    assert!(names.contains(&"sing-box-lan-cdn.json"));
}

#[tokio::test]
async fn test_server_settings_are_relayed_and_mapped() {
    let answer = json!({"reality_sni": "www.example.com",
        "cdn": {"domain": "cdn.example.com", "origin_port": 2053, "edge": null}});
    let stub = stub::serve(vec![("200 OK", answer.to_string())]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .get_server_settings(Request::new(v1::GetServerSettingsRequest {}))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_server_settings_response::Result::Settings(settings)) = response.result else {
        panic!("expected the settings: {response:?}");
    };
    assert_eq!(settings.reality_sni, "www.example.com");
    let cdn = settings.cdn.unwrap();
    assert_eq!(
        (cdn.domain.as_str(), cdn.origin_port),
        ("cdn.example.com", 2053)
    );
    assert_eq!(cdn.edge, None);
    assert_eq!(
        stub.seen.lock().unwrap()[0].line,
        "GET /v1/admin/settings HTTP/1.1"
    );
}

#[tokio::test]
async fn test_server_settings_refusal_comes_back_typed() {
    let body = json!({"error": {"code": "admin_only"}}).to_string();
    let stub = stub::serve(vec![("403 Forbidden", body)]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .get_server_settings(Request::new(v1::GetServerSettingsRequest {}))
        .await
        .unwrap()
        .into_inner();
    let Some(v1::get_server_settings_response::Result::Error(error)) = response.result else {
        panic!("expected a refusal: {response:?}");
    };
    assert_eq!(
        contract::Error::try_from(error).unwrap(),
        contract::Error::Server(ApiError::AdminOnly)
    );
}

#[tokio::test]
async fn test_cdn_root_step_reaches_the_app() {
    let answer = json!({"outcome": "settings_changed", "root_step": CDN_OFF_STEP});
    let stub = stub::serve(vec![("200 OK", answer.to_string())]).await;
    let (service, _state) = service(Companion::new(stub.address)).await;
    let response = service
        .run_admin_action(Request::new(signed()))
        .await
        .unwrap()
        .into_inner();
    let v1::admin_outcome::Outcome::SettingsChanged(changed) = outcome(response) else {
        panic!("expected SettingsChanged");
    };
    assert_eq!(changed.root_step.as_deref(), Some(CDN_OFF_STEP));
}

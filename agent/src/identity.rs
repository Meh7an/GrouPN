//! Telling this device's hubs which device it is (v0.3 M3.5), so that a device that knows it from
//! two of them can show one entry. Each hub gets a proof of its own ([`shared::device`]), once per
//! connection and again whenever it changes.
//!
//! Whoever sees two hubs' lists can link the two entries by it, so a device tells nothing while it
//! has one hub. Back at one, it withdraws the proof from it and forgets its key.

use std::{collections::BTreeMap, time::Duration};

use shared::{
    AgentStatus, HubProfile, Overlay, ProfileId, WgPublicKey,
    api::ApiError,
    device::{DeviceAnnouncement, DeviceKey, DeviceProof},
};
use tokio::time::{Instant, sleep};
use tracing::{debug, info};

use crate::{
    companion::{Companion, CompanionError},
    direct::carried,
    rpc::AgentService,
};

/// How often it is checked that every hub has what it should.
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// How long a hub that refused, or that is too old for this, is left alone.
const REFUSED_FOR: Duration = Duration::from_secs(600);

/// What this device tells its hubs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Identity {
    /// It has several hubs: each gets a proof made with the key.
    Proven(DeviceKey),
    /// It is back at one hub, which may still list its proof.
    Withdrawn,
    /// It has one hub, or none, and never told it anything.
    Untold,
}

/// What a hub was last told, and when it is told again without a change.
#[derive(Debug)]
struct Told {
    proof: Option<DeviceProof>,
    again: Option<Instant>,
}

/// Keeps each hub this device is connected to at what it should know, until the agent stops.
pub(crate) async fn run(service: AgentService, companion: Companion) {
    let mut status = service.status();
    let mut told = BTreeMap::new();
    loop {
        let reachable = reachable(&status.borrow_and_update());
        told.retain(|id, _| reachable.contains_key(id));
        tell(&service, &companion, &reachable, &mut told).await;
        let changed = status.wait_for(|status| self::reachable(status) != reachable);
        tokio::select! {
            changed = changed => {
                if changed.is_err() {
                    return;
                }
            }
            () = sleep(CHECK_EVERY) => {}
        }
    }
}

/// The hubs whose companion can be called now.
fn reachable(status: &AgentStatus) -> BTreeMap<ProfileId, Overlay> {
    carried(status)
        .into_iter()
        .filter(|(_, hub)| hub.reachable)
        .map(|(id, hub)| (id, hub.overlay))
        .collect()
}

async fn tell(
    service: &AgentService,
    companion: &Companion,
    reachable: &BTreeMap<ProfileId, Overlay>,
    told: &mut BTreeMap<ProfileId, Told>,
) {
    let (identity, hubs) = service.identity().await;
    if identity == Identity::Untold {
        return;
    }
    let mut withdrawn = identity == Identity::Withdrawn;
    for hub in &hubs {
        let id = hub.id();
        let proof = proof(&identity, hub);
        let Some(overlay) = reachable.get(&id) else {
            withdrawn = false;
            continue;
        };
        if told.get(&id).is_some_and(|told| !told.is_due(proof)) {
            continue;
        }
        let outcome = companion
            .on(*overlay)
            .announce_device(&DeviceAnnouncement { proof })
            .await;
        withdrawn &= matches!(outcome, Ok(_) | Err(CompanionError::NotOffered));
        match &outcome {
            Ok(_) if proof.is_some() => info!(hub = %hub.name, "the hub has this device's proof"),
            Ok(_) => info!(hub = %hub.name, "withdrew this device's proof from the hub"),
            Err(error) => debug!(hub = %hub.name, %error, "the hub did not take the proof"),
        }
        told.insert(
            id,
            Told {
                proof,
                again: retry_after(&outcome).map(|wait| Instant::now() + wait),
            },
        );
    }
    if withdrawn {
        service.forget_device_key().await;
    }
}

impl Told {
    fn is_due(&self, proof: Option<DeviceProof>) -> bool {
        self.proof != proof || self.again.is_some_and(|again| again <= Instant::now())
    }
}

/// When to call again after `outcome`; `None` once the hub knows.
fn retry_after(outcome: &Result<DeviceAnnouncement, CompanionError>) -> Option<Duration> {
    match outcome {
        Ok(_) => None,
        Err(CompanionError::Refused(ApiError::Internal))
        | Err(CompanionError::Unreachable(_) | CompanionError::Malformed(_)) => Some(CHECK_EVERY),
        Err(CompanionError::Refused(_) | CompanionError::NotOffered) => Some(REFUSED_FOR),
    }
}

/// What `hub` should list of this device: nothing, or a proof for this device's key there.
fn proof(identity: &Identity, hub: &HubProfile) -> Option<DeviceProof> {
    let Identity::Proven(key) = identity else {
        return None;
    };
    let private_key = hub.profile.wg_private_key.expose_bytes();
    let own = WgPublicKey::from_bytes(overlay_core::x25519_public_key(private_key));
    Some(key.prove(hub.id(), own))
}

#[cfg(test)]
mod tests {
    use tokio::time::advance;

    use super::*;

    fn proof_of(seed: u8) -> Option<DeviceProof> {
        let key = WgPublicKey::from_bytes([9; 32]);
        Some(DeviceKey::from_bytes([seed; 32]).prove(ProfileId::from_hub_key(key), key))
    }

    fn told(outcome: &Result<DeviceAnnouncement, CompanionError>) -> Told {
        Told {
            proof: proof_of(1),
            again: retry_after(outcome).map(|wait| Instant::now() + wait),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn test_a_hub_that_knows_is_told_again_only_when_the_proof_changes() {
        let known = told(&Ok(DeviceAnnouncement { proof: proof_of(1) }));
        advance(REFUSED_FOR * 10).await;

        assert!(!known.is_due(proof_of(1)));
        assert!(known.is_due(proof_of(2)));
        assert!(known.is_due(None), "it is withdrawn");
    }

    #[tokio::test(start_paused = true)]
    async fn test_an_older_hub_is_left_alone_longer_than_one_that_did_not_answer() {
        let older = told(&Err(CompanionError::NotOffered));
        let silent = told(&Err(CompanionError::Unreachable("no answer".to_owned())));

        advance(CHECK_EVERY).await;
        assert!(silent.is_due(proof_of(1)));
        assert!(!older.is_due(proof_of(1)));

        advance(REFUSED_FOR - CHECK_EVERY).await;
        assert!(older.is_due(proof_of(1)));
    }
}

//! The adapters that applications prefer (v0.3 M4.1), as the fake shows them: the exceptions kept,
//! over the machine's adapters and what the console says is wrong with one of them.

use contract::v1;
use shared::{
    AdapterException, AdapterExceptionStatus, AdapterId, AdapterSkip, AppId, PreferredAdapter,
};

use super::{FakeAgent, World};

/// What is wrong with an adapter for the applications that prefer it; the device's own order does
/// not notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionFault {
    /// Its link is down.
    Down,
    /// Direct connections failed through it and then worked another way.
    Failing,
    /// Every connected hub fails to answer through it, and direct connections work.
    HubBlocked,
}

impl World {
    /// The exceptions as the real agent shows them: each application uses the first of its
    /// adapters that nothing is wrong with.
    pub(super) fn adapter_exceptions(&self) -> Vec<AdapterExceptionStatus> {
        if !self.has_exceptions {
            return Vec::new();
        }
        self.exceptions
            .entries()
            .iter()
            .map(|exception| self.exception_status(exception))
            .collect()
    }

    fn exception_status(&self, exception: &AdapterException) -> AdapterExceptionStatus {
        let adapters: Vec<PreferredAdapter> = exception
            .adapters()
            .iter()
            .map(|id| self.preferred(id))
            .collect();
        let not_enforceable = exception.app().not_enforceable(self.app_platform);
        let in_use = adapters
            .iter()
            .find(|adapter| adapter.present && adapter.skipped.is_none())
            .filter(|_| !not_enforceable)
            .map(|adapter| adapter.id.clone());
        AdapterExceptionStatus {
            app: exception.app().clone(),
            adapters,
            in_use,
            not_enforceable,
        }
    }

    fn preferred(&self, id: &AdapterId) -> PreferredAdapter {
        let machine = self
            .machine_adapters
            .iter()
            .find(|adapter| adapter.present && adapter.id == *id);
        let fault = self
            .exception_faults
            .iter()
            .find(|(faulty, _)| faulty == id)
            .map(|(_, fault)| *fault)
            .filter(|_| machine.is_some());
        let skipped = match fault {
            Some(ExceptionFault::Down) => Some(AdapterSkip::LinkDown),
            Some(ExceptionFault::Failing) => Some(AdapterSkip::Failing),
            Some(ExceptionFault::HubBlocked) | None => machine
                .filter(|adapter| !adapter.usable)
                .and_then(|adapter| adapter.skipped),
        };
        let failing_hubs = match fault {
            Some(ExceptionFault::HubBlocked) => self
                .profiles()
                .into_iter()
                .filter(|hub| hub.connection.selection().is_some())
                .map(|hub| hub.id)
                .collect(),
            _ => Vec::new(),
        };
        PreferredAdapter {
            id: id.clone(),
            name: machine.map_or_else(String::new, |adapter| adapter.name.clone()),
            present: machine.is_some(),
            skipped,
            failing_hubs,
        }
    }
}

impl FakeAgent {
    /// Has something go wrong with the adapter `adapter`, by its id or its name, for the
    /// applications that prefer it.
    pub fn set_exception_fault(&self, adapter: &str, fault: ExceptionFault) {
        self.change_faults(adapter, Some(fault));
    }

    /// Mends the adapter `adapter` again.
    pub fn clear_exception_fault(&self, adapter: &str) {
        self.change_faults(adapter, None);
    }

    fn change_faults(&self, adapter: &str, fault: Option<ExceptionFault>) {
        let mut world = self.world();
        let named = world
            .machine_adapters
            .iter()
            .find(|known| known.name == adapter || known.id.as_str() == adapter)
            .map(|known| known.id.clone());
        let Some(id) = named else {
            return;
        };
        world.exception_faults.retain(|(faulty, _)| *faulty != id);
        world
            .exception_faults
            .extend(fault.map(|fault| (id, fault)));
        self.publish(&world);
    }

    /// Plays an agent that knows adapter exceptions (`true`), or one from before revision 28.
    pub fn set_has_exceptions(&self, known: bool) {
        let mut world = self.world();
        world.has_exceptions = known;
        self.publish(&world);
    }

    /// Each application a caller was placed as, oldest first.
    pub fn placed_apps(&self) -> Vec<AppId> {
        self.world().placed_apps.clone()
    }

    /// The exceptions kept.
    ///
    /// # Errors
    /// The error the console set for this call.
    pub(super) fn exceptions(&self) -> Result<v1::AdapterExceptions, contract::Error> {
        Ok(self.begin()?.exceptions.clone().into())
    }

    pub(super) fn set_exception(
        &self,
        exception: AdapterException,
    ) -> Result<v1::AdapterException, contract::Error> {
        let mut world = self.begin()?;
        world.exceptions.set(exception.clone());
        self.publish(&world);
        Ok(exception.into())
    }

    pub(super) fn clear_exception(&self, app: &AppId) -> Result<bool, contract::Error> {
        let mut world = self.begin()?;
        let cleared = world.exceptions.clear(app);
        self.publish(&world);
        Ok(cleared)
    }
}

#[cfg(test)]
mod tests {
    use shared::{AdapterKind, AdapterRule, AdapterStatus, AppPlatform};

    use super::*;
    use crate::{Options, Scenario, Timings};

    fn agent(scenario: Scenario) -> FakeAgent {
        let agent = FakeAgent::new(Options {
            scenario,
            connect_fails: false,
            timings: Timings::default(),
            log: false,
        });
        agent.set_adapters(vec![adapter("eth0"), adapter("wlan0")]);
        agent
    }

    fn adapter(name: &str) -> AdapterStatus {
        AdapterStatus {
            id: name.parse().unwrap(),
            name: name.to_owned(),
            kind: Some(AdapterKind::Wired),
            present: true,
            usable: true,
            rule: AdapterRule::Automatic,
            skipped: None,
            carries_tunnel: name == "eth0",
            carries_direct: name == "eth0",
        }
    }

    fn prefer(agent: &FakeAgent, app: &str, adapters: &[&str]) {
        let adapters = adapters.iter().map(|id| id.parse().unwrap());
        let exception = AdapterException::new(app.parse().unwrap(), adapters).unwrap();
        agent.set_exception(exception).unwrap();
    }

    fn shown(agent: &FakeAgent) -> AdapterExceptionStatus {
        agent.status().adapter_exceptions[0].clone()
    }

    #[tokio::test]
    async fn test_an_application_uses_the_first_adapter_nothing_is_wrong_with() {
        let agent = agent(Scenario::Connected);
        prefer(&agent, "/usr/bin/firefox", &["usb0", "wlan0", "eth0"]);

        assert!(!shown(&agent).adapters[0].present);
        assert_eq!(shown(&agent).in_use, Some("wlan0".parse().unwrap()));

        for (fault, skip) in [
            (ExceptionFault::Down, AdapterSkip::LinkDown),
            (ExceptionFault::Failing, AdapterSkip::Failing),
        ] {
            agent.set_exception_fault("wlan0", fault);
            assert_eq!(shown(&agent).adapters[1].skipped, Some(skip));
            assert_eq!(shown(&agent).in_use, Some("eth0".parse().unwrap()));
        }
        agent.set_exception_fault("wlan0", ExceptionFault::HubBlocked);
        let blocked = shown(&agent);
        assert_eq!(blocked.adapters[1].failing_hubs.len(), 1);
        assert_eq!(blocked.in_use, Some("wlan0".parse().unwrap()));
        agent.clear_exception_fault("wlan0");
        assert!(shown(&agent).adapters[1].failing_hubs.is_empty());
    }

    #[tokio::test]
    async fn test_a_shared_process_and_an_older_agent_hold_no_application() {
        let agent = agent(Scenario::Ready);
        agent.set_app_platform(AppPlatform::MacOs);
        prefer(&agent, "com.apple.Safari", &["wlan0"]);

        assert!(shown(&agent).not_enforceable);
        assert_eq!(shown(&agent).in_use, None);
        agent.set_has_exceptions(false);
        assert!(agent.status().adapter_exceptions.is_empty());
        agent.set_has_exceptions(true);
        let safari: AppId = "com.apple.Safari".parse().unwrap();
        assert!(agent.clear_exception(&safari).unwrap());
        assert!(!agent.clear_exception(&safari).unwrap());
    }
}

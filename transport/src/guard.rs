use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tokio::sync::Notify;

/// Ends an exit's connections when the exit is replaced or disconnected.
#[derive(Debug, Default)]
pub(crate) struct Kill {
    killed: AtomicBool,
    notify: Notify,
}

/// A future that ends once the exit is killed; each stream half polls its own.
pub(crate) type Killed = Pin<Box<dyn Future<Output = ()> + Send>>;

impl Kill {
    /// Ends every connection made under this exit.
    pub(crate) fn kill(&self) {
        self.killed.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    /// Whether the exit was killed.
    pub(crate) fn is_killed(&self) -> bool {
        self.killed.load(Ordering::Acquire)
    }

    /// Waits for the kill.
    pub(crate) fn wait(kill: &Arc<Self>) -> Killed {
        let kill = Arc::clone(kill);
        Box::pin(async move {
            loop {
                // The waiter exists before the check, so a kill in between still wakes it.
                let notified = kill.notify.notified();
                if kill.is_killed() {
                    return;
                }
                notified.await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn test_kill_ends_waiters_made_before_and_after() {
        let kill = Arc::new(Kill::default());
        let early = tokio::spawn(Kill::wait(&kill));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!early.is_finished());
        kill.kill();
        early.await.unwrap();
        Kill::wait(&kill).await;
        assert!(kill.is_killed());
    }
}

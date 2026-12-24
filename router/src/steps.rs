//! Where the parts of a starting agent report each step they finish. An upgrade waits for as long
//! as these keep coming (M2.6), and the log says how long each one took.

use std::{fmt, sync::Arc};

/// Takes finished steps. Clones report to the same place; the default one drops them.
#[derive(Clone, Default)]
pub struct Steps(Option<Arc<dyn Fn(&'static str) + Send + Sync>>);

impl Steps {
    /// Reports each step to `report`, by a fixed name that holds nothing of the user's.
    pub fn new(report: impl Fn(&'static str) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(report)))
    }

    /// `step` is done.
    pub fn done(&self, step: &'static str) {
        if let Some(report) = &self.0 {
            report(step);
        }
    }
}

impl fmt::Debug for Steps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Steps").field(&self.0.is_some()).finish()
    }
}

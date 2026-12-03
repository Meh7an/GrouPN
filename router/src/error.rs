use std::io;

/// Why the router could not switch to a plan.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The plan itself is malformed.
    #[error("the plan is malformed: {0}")]
    Plan(String),
    /// The TUN could not be opened.
    #[error("opening the TUN failed")]
    Open(#[source] io::Error),
    /// The stack's thread could not be started.
    #[error("starting the stack failed")]
    Stack(#[source] io::Error),
    /// Routes or DNS could not be set; what had been set was taken back.
    #[error("setting the TUN's routes and DNS failed")]
    Configure(#[source] io::Error),
    /// Routes or DNS could not be removed.
    #[error("removing the TUN's routes and DNS failed")]
    Clear(#[source] io::Error),
}

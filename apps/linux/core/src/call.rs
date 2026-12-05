//! Why a call to the agent did not do what was asked.

/// Why a call to the agent failed: refused with a typed answer, or not answered at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallFailure {
    /// The agent answered and refused, with the contract's typed error.
    Refused(contract::Error),
    /// The agent is not there: no socket, not allowed to connect, or no answer in time.
    Unavailable,
    /// The agent answered something this build cannot read, or failed below the contract.
    Fault,
}

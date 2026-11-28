//! Results the contract carries that have no `shared` counterpart.

use shared::{Exit, Peer, RuleCounts, RuleListKind, ValidationError};

/// What a rules-file import adds, or would add with a dry run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleImport {
    pub added: RuleCounts,
    pub skipped: Vec<SkippedLine>,
}

/// A line of a rules file that an import skips.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLine {
    /// The line number, from 1.
    pub line: u32,
    /// The line's value, as the file has it.
    pub text: String,
    pub reason: SkipReason,
}

/// Why an import skips a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The rule is in this list already, or earlier in the same file.
    AlreadyIn(RuleListKind),
    /// The value is not a valid rule.
    Invalid(ValidationError),
}

/// What a bundle file holds, for the review step before import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSummary {
    /// The device the bundle is for.
    pub peer: Peer,
    /// The exit routes it can use.
    pub exits: Vec<Exit>,
}

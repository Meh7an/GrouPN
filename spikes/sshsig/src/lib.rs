//! Throwaway spike for M0.6: the server's half of the SSHSIG admin challenge (decision 6).
//!
//! - [`ChallengeStore`] issues a challenge for one action to one caller and redeems it once.
//! - [`AdminKeys`] holds the keys allowed to sign and checks a signature over a challenge's
//!   message: ssh-ed25519 and sk-ssh-ed25519@openssh.com only, and a hardware key's touch.
//!
//! M3.3 moves what survives into the server companion, with the nonces in `admin_nonces`.

mod challenge;
mod keys;
#[cfg(test)]
mod test_keys;

pub use challenge::{CHALLENGE_LIFETIME_SECONDS, ChallengeStore, Redeemed, challenge_message};
pub use keys::{AdminKeys, KeyError};

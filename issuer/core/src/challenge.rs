//! The one-time value a device signs to show that it holds its key.

use serde::Serialize;

use crate::hex;

/// How long a challenge can be used after it is handed out: 5 minutes.
pub const LIFETIME_SECONDS: u64 = 5 * 60;

/// The number of random bytes in a challenge.
pub const BYTES: usize = 32;

/// A challenge: [`BYTES`] random bytes in lowercase hexadecimal. The device
/// signs these characters, as UTF-8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge(String);

impl Challenge {
    /// The challenge of `random`, which the caller draws from a
    /// cryptographic source.
    #[must_use]
    pub fn new(random: [u8; BYTES]) -> Self {
        Self(hex::encode(&random))
    }

    /// The challenge `text` spells, when it has the form of one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        hex::is_lower_hex(text, BYTES).then(|| Self(text.to_owned()))
    }

    /// The challenge as it is handed out and signed.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The answer to `POST /challenge`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChallengeResponse {
    /// The challenge.
    pub challenge: String,
    /// When it expires, in Unix seconds.
    pub expires_at: u64,
}

#[cfg(test)]
mod tests {
    use super::Challenge;

    #[test]
    fn a_challenge_reads_back() {
        let challenge = Challenge::new([7; 32]);
        assert_eq!(challenge.as_str().len(), 64);
        assert_eq!(Challenge::parse(challenge.as_str()), Some(challenge));
    }

    #[test]
    fn other_text_is_not_a_challenge() {
        assert_eq!(Challenge::parse(""), None);
        assert_eq!(Challenge::parse(&"0".repeat(63)), None);
        assert_eq!(Challenge::parse(&"A".repeat(64)), None);
    }
}

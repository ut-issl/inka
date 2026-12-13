//! The account number, transformed with a secret of the issuer's own.
//!
//! The issuer keeps, per key fingerprint, the account the key was certified
//! for — so that the owner of a lost device can later find the keys of their
//! account and stop one — but not the account number itself: it keeps
//! HMAC-SHA256 of `<provider>:<account number>` (the certificate's key id)
//! under the secret `ACCOUNT_HMAC_KEY`, in lowercase hexadecimal. Without the
//! secret the stored value names no account.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use ssh_key::encoding::base64::{Base64, Encoding};

use crate::hex;

/// The shortest secret accepted, in bytes.
pub const MIN_KEY_BYTES: usize = 32;

/// The secret the account numbers are transformed with.
#[derive(Clone)]
pub struct AccountKey(Vec<u8>);

/// Why the secret cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountKeyError {
    #[error("the secret is not base64")]
    NotBase64,
    #[error("the secret is shorter than {MIN_KEY_BYTES} bytes")]
    TooShort,
}

impl AccountKey {
    /// The secret as the Worker holds it: base64 of at least
    /// [`MIN_KEY_BYTES`] bytes, as `openssl rand -base64 32` writes it.
    /// Whitespace around it is passed over.
    ///
    /// # Errors
    ///
    /// Returns an [`AccountKeyError`] when the text is not base64 or too
    /// short.
    pub fn from_secret(text: &str) -> Result<Self, AccountKeyError> {
        let bytes = Base64::decode_vec(text.trim()).map_err(|_| AccountKeyError::NotBase64)?;
        if bytes.len() < MIN_KEY_BYTES {
            return Err(AccountKeyError::TooShort);
        }
        Ok(Self(bytes))
    }

    /// The secret `bytes`, for tests.
    ///
    /// # Panics
    ///
    /// Panics when `bytes` is shorter than [`MIN_KEY_BYTES`].
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        assert!(bytes.len() >= MIN_KEY_BYTES, "a secret of 32 bytes or more");
        Self(bytes.to_vec())
    }

    /// `key_id`, `<provider>:<account number>`, transformed: HMAC-SHA256
    /// under the secret, in lowercase hexadecimal.
    ///
    /// # Panics
    ///
    /// Never: HMAC takes a key of any length.
    #[must_use]
    pub fn transform(&self, key_id: &str) -> String {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.0).expect("HMAC takes a key of any length");
        mac.update(key_id.as_bytes());
        hex::encode(&mac.finalize().into_bytes())
    }
}

/// The secret is left out.
impl std::fmt::Debug for AccountKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountKey(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::{AccountKey, AccountKeyError};

    #[test]
    fn transforms_as_hmac_sha256() {
        // The message of RFC 4231, test case 2, under a key of 32 bytes; checked
        // against `openssl dgst -sha256 -mac HMAC`.
        let key = AccountKey::from_bytes(b"JefeJefeJefeJefeJefeJefeJefeJefe");
        assert_eq!(
            key.transform("what do ya want for nothing?"),
            "167f928588c5cc2eef8e3093caa0e87c9ff566a14794aa61648d81621a2a40c6"
        );
    }

    #[test]
    fn reads_the_secret_as_base64() {
        let key = AccountKey::from_secret(" AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\n")
            .expect("a secret");
        assert_eq!(
            key.transform("github:1"),
            AccountKey::from_bytes(&[0; 32]).transform("github:1")
        );
        assert_eq!(
            AccountKey::from_secret("AAAA").map(|_| ()),
            Err(AccountKeyError::TooShort)
        );
        assert_eq!(
            AccountKey::from_secret("not base64!").map(|_| ()),
            Err(AccountKeyError::NotBase64)
        );
    }

    #[test]
    fn another_account_or_provider_transforms_otherwise() {
        let key = AccountKey::from_bytes(&[1; 32]);
        assert_ne!(key.transform("github:1"), key.transform("github:2"));
        assert_ne!(key.transform("github:1"), key.transform("google:1"));
    }
}

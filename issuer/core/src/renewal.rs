//! The body of `POST /renew`, and what is checked of the certificate it
//! brings before a new one is issued in its place.
//!
//! A certificate is renewed without the provider: the device proves it
//! holds the certified key by signing a challenge, and the certificate
//! itself says who it is for and when the login was. So the issuer renews
//! only what it issued itself, under its current key or an earlier key it
//! still renews for ([`RenewalKeys`]), before it expires, while the login is
//! less than [`LOGIN_DAYS`] days old.

use serde::Deserialize;
use ssh_key::certificate::CertType;
use ssh_key::{Algorithm, Certificate, Fingerprint, HashAlg, PublicKey};

use crate::log::day_start;
use crate::request::parse_json;
use crate::{DISPLAY_NAME_EXTENSION, Error, LOGGED_IN_EXTENSION, LOGIN_DAYS};

/// The earlier issuer keys whose certificates the issuer still renews, and
/// the keys whose certificates it never renews, from the Worker's secrets
/// `RENEWABLE_ISSUER_KEYS` and `UNRENEWABLE_ISSUER_KEYS`.
///
/// `promote` in `issuer-keys.yaml` adds the key it replaces to the first, so
/// that a planned change of key asks no one to log in again; `emergency`
/// adds the key it replaces to the second, and takes it out of the first,
/// since that key may be known to others. A key of the second list is never
/// renewed for, even when it is the current key or in the first list. Keys
/// are never read from a request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenewalKeys {
    renewable: Vec<PublicKey>,
    not_renewable: Vec<PublicKey>,
}

/// Why a list of issuer keys in a secret cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {0} is not an OpenSSH ed25519 public key")]
pub struct KeyListError(pub usize);

impl RenewalKeys {
    /// The lists `renewable` and `not_renewable`.
    #[must_use]
    pub fn new(renewable: &[PublicKey], not_renewable: &[PublicKey]) -> Self {
        Self {
            renewable: renewable.iter().map(bare).collect(),
            not_renewable: not_renewable.iter().map(bare).collect(),
        }
    }

    /// The lists as the secrets hold them, either missing: one OpenSSH
    /// ed25519 public key a line, a comment after it passed over, blank
    /// lines and lines starting with `#` passed over.
    ///
    /// # Errors
    ///
    /// Returns the [`KeyListError`] of the first line that is not such a
    /// key.
    pub fn from_secrets(
        renewable: Option<&str>,
        not_renewable: Option<&str>,
    ) -> Result<Self, KeyListError> {
        Ok(Self::new(
            &parse_list(renewable.unwrap_or(""))?,
            &parse_list(not_renewable.unwrap_or(""))?,
        ))
    }

    /// The earlier keys renewed for, as given.
    #[must_use]
    pub fn renewable(&self) -> &[PublicKey] {
        &self.renewable
    }

    /// The keys never renewed for, as given.
    #[must_use]
    pub fn not_renewable(&self) -> &[PublicKey] {
        &self.not_renewable
    }

    /// The fingerprints of the keys a certificate to renew may be signed
    /// with: `current` and the renewable keys, less every key never renewed
    /// for.
    #[must_use]
    pub fn accepted(&self, current: &PublicKey) -> Vec<Fingerprint> {
        let current = bare(current);
        std::iter::once(&current)
            .chain(&self.renewable)
            .filter(|key| !self.not_renewable.contains(key))
            .map(|key| key.fingerprint(HashAlg::Sha256))
            .collect()
    }
}

/// `key` without its comment, so that keys compare by their key alone.
fn bare(key: &PublicKey) -> PublicKey {
    PublicKey::new(key.key_data().clone(), "")
}

/// The keys of `text`, one OpenSSH ed25519 public key a line.
fn parse_list(text: &str) -> Result<Vec<PublicKey>, KeyListError> {
    let mut keys = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let key = PublicKey::from_openssh(line)
            .ok()
            .filter(|key| key.algorithm() == Algorithm::Ed25519)
            .ok_or(KeyListError(index + 1))?;
        keys.push(bare(&key));
    }
    Ok(keys)
}

/// The body of `POST /renew`.
///
/// ```json
/// {
///   "certificate": "ssh-ed25519-cert-v01@openssh.com AAAA…",
///   "challenge": "<the value of POST /challenge>",
///   "signature": "<sshsig blob in base64>"
/// }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewalRequest {
    /// The certificate to renew, an OpenSSH certificate line; a comment is
    /// passed over.
    pub certificate: String,
    /// A challenge from `POST /challenge`.
    pub challenge: String,
    /// The sshsig the certified key made over the challenge's characters,
    /// under the namespace [`crate::RENEWAL_NAMESPACE`]: the binary blob in
    /// base64.
    pub signature: String,
}

impl RenewalRequest {
    /// The request in `body`.
    ///
    /// # Errors
    ///
    /// As [`parse_json`].
    pub fn parse(body: &[u8]) -> Result<Self, Error> {
        parse_json(body, "a renewal request")
    }
}

/// What a certificate the issuer renews states, carried over into the new
/// one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renewable {
    /// The certified key.
    pub device: PublicKey,
    /// The key id, `<provider>:<account number>`.
    pub key_id: String,
    /// The one principal, the reviewer name.
    pub reviewer: String,
    /// The display name.
    pub display_name: String,
    /// The UTC day of the login, `YYYY-MM-DD`.
    pub logged_in: String,
}

/// What `certificate` states, when the issuer renews it at `now` (Unix
/// seconds): an OpenSSH user certificate of an ed25519 key with no critical
/// option, one principal, a key id and a display name, signed with one of
/// the keys `accepted` ([`RenewalKeys::accepted`]), valid at `now`, whose
/// [`LOGGED_IN_EXTENSION`] day began less than [`LOGIN_DAYS`] days before
/// `now`.
///
/// An expired certificate is not renewed, however little past its
/// expiry: the device logs in again.
///
/// # Errors
///
/// Returns [`Error::Certificate`] for a certificate the issuer did not
/// issue in this form, under a key it renews for, or that is not valid at
/// `now`, and [`Error::LoginExpired`] when the login is too old or the
/// certificate does not say when it was.
pub fn renewable(
    certificate: &Certificate,
    accepted: &[Fingerprint],
    now: u64,
) -> Result<Renewable, Error> {
    let refused = |why: &str| Error::Certificate(format!("the certificate {why}"));
    if certificate.algorithm() != Algorithm::Ed25519
        || certificate.cert_type() != CertType::User
        || !certificate.critical_options().is_empty()
    {
        return Err(refused(
            "is not a user certificate of an ed25519 key without critical options",
        ));
    }
    if now >= certificate.valid_before() {
        return Err(refused(
            "has expired, and an expired certificate is not renewed; log in again",
        ));
    }
    certificate.validate_at(now, accepted).map_err(|_| {
        refused(
            "does not verify under the issuer's current key or an earlier key it renews for, \
             or is not valid yet",
        )
    })?;
    let [reviewer] = certificate.valid_principals() else {
        return Err(refused("does not name one reviewer"));
    };
    let display_name = certificate
        .extensions()
        .get(DISPLAY_NAME_EXTENSION)
        .ok_or_else(|| refused("has no display name"))?;
    let logged_in = certificate
        .extensions()
        .get(LOGGED_IN_EXTENSION)
        .ok_or(Error::LoginExpired)?;
    let login_day = day_start(logged_in).ok_or(Error::LoginExpired)?;
    if now >= login_day.saturating_add(LOGIN_DAYS * 86_400) {
        return Err(Error::LoginExpired);
    }
    Ok(Renewable {
        device: PublicKey::new(certificate.public_key().clone(), ""),
        key_id: certificate.key_id().to_owned(),
        reviewer: reviewer.clone(),
        display_name: display_name.clone(),
        logged_in: logged_in.clone(),
    })
}

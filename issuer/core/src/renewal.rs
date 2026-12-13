//! The body of `POST /renew`, and what is checked of the certificate it
//! brings before a new one is issued in its place.
//!
//! A certificate is renewed without the provider: the device proves it
//! holds the certified key by signing a challenge, and the certificate
//! itself says who it is for and when the login was. So the issuer renews
//! only what it issued itself, under its current key, before it expires,
//! while the login is less than [`LOGIN_DAYS`] days old.

use serde::Deserialize;
use ssh_key::certificate::CertType;
use ssh_key::{Algorithm, Certificate, HashAlg, PublicKey};

use crate::log::day_start;
use crate::request::parse_json;
use crate::{DISPLAY_NAME_EXTENSION, Error, IssuerKey, LOGGED_IN_EXTENSION, LOGIN_DAYS};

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
/// option, one principal, a key id and a display name, signed with
/// `current`, valid at `now`, whose [`LOGGED_IN_EXTENSION`] day began less
/// than [`LOGIN_DAYS`] days before `now`.
///
/// An expired certificate is not renewed, however little past its
/// expiry: the device logs in again.
///
/// # Errors
///
/// Returns [`Error::Certificate`] for a certificate the issuer did not
/// issue in this form, under its current key, or that is not valid at
/// `now`, and [`Error::LoginExpired`] when the login is too old or the
/// certificate does not say when it was.
pub fn renewable(
    certificate: &Certificate,
    current: &IssuerKey,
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
    let issuer = current.public_key().fingerprint(HashAlg::Sha256);
    certificate.validate_at(now, [&issuer]).map_err(|_| {
        refused("does not verify under the issuer's current key, or is not valid yet")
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

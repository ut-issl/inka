//! Signed records: who signed one, and whether its signature holds.
//!
//! A signed record carries three fields (`spec.md` → *Records (v2)* and
//! *Identity*):
//!
//! - `cert`, an OpenSSH user certificate of an ed25519 key, as a public-key
//!   line without a comment (`ssh-ed25519-cert-v01@openssh.com AAAA…`). Its
//!   one principal is the reviewer name, its key id is
//!   `<provider>:<account number>` (`github:12345`), its extension
//!   [`DISPLAY_NAME_EXTENSION`] holds the display name, its `valid after`
//!   and `valid before` are its validity, and its signature key is the key of
//!   the issuer.
//! - `key_id`, the SHA-256 fingerprint of the certified key, as OpenSSH
//!   spells it (`SHA256:<base64>`).
//! - `sig`, an sshsig of the record's canonical bytes under the namespace
//!   [`NAMESPACE`], by the certified key: the binary blob in base64, on one
//!   line.
//!
//! The issuer keys a record is verified under are an argument, [`Issuers`],
//! never read from anywhere else: inka passes the keys it ships
//! ([`Issuers::shipped`]). Verifying reads no clock and makes no request: the
//! record's own `timestamp` is what is held against the certificate's
//! validity.

pub mod outside;

use std::fmt;
use std::sync::LazyLock;

use ssh_key::certificate::CertType;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::encoding::{Decode, Decoder, Encode};
use ssh_key::{Algorithm, Certificate, Fingerprint, HashAlg, PrivateKey, PublicKey, SshSig};

use crate::record::Timestamp;
use crate::record::v2::{
    ApproverNameError, Record, RecordError, RecordFields, Signature, approver_name, same_name,
};
use crate::record::v3::{NodeFields, PartFields, PartRecord};

/// A record as a signature sees it: the bytes signed, who it names as its
/// reviewer, the instant it states, and the three fields of its signature.
/// A record v2, a record v3 on a node and a record on a part are signed and
/// verified alike.
pub trait Signable {
    /// The bytes the signature is over.
    fn canonical_bytes(&self) -> Vec<u8>;
    /// The reviewer the certificate must name: the `approver` of a record
    /// v2, the `reviewer` of a record v3.
    fn reviewer(&self) -> &str;
    /// The instant held against the certificate's validity.
    fn timestamp(&self) -> &Timestamp;
    /// The signature fields as written, `None` on an unsigned record.
    fn signature(&self) -> Option<&Signature>;
    /// The record with its signature verified under `issuers`, carrying who
    /// signed it.
    ///
    /// # Errors
    ///
    /// Returns the [`SignatureError`] that says why it does not verify.
    fn verified(self, issuers: &Issuers) -> Result<Self, SignatureError>
    where
        Self: Sized;
}

impl Signable for Record {
    fn canonical_bytes(&self) -> Vec<u8> {
        Record::canonical_bytes(self)
    }
    fn reviewer(&self) -> &str {
        self.approver()
    }
    fn timestamp(&self) -> &Timestamp {
        Record::timestamp(self)
    }
    fn signature(&self) -> Option<&Signature> {
        Record::signature(self)
    }
    fn verified(self, issuers: &Issuers) -> Result<Self, SignatureError> {
        Record::verified(self, issuers)
    }
}

impl Signable for PartRecord {
    fn canonical_bytes(&self) -> Vec<u8> {
        PartRecord::canonical_bytes(self)
    }
    fn reviewer(&self) -> &str {
        PartRecord::reviewer(self)
    }
    fn timestamp(&self) -> &Timestamp {
        PartRecord::timestamp(self)
    }
    fn signature(&self) -> Option<&Signature> {
        PartRecord::signature(self)
    }
    fn verified(self, issuers: &Issuers) -> Result<Self, SignatureError> {
        PartRecord::verified(self, issuers)
    }
}

/// The fields a record is built from, before it is signed: what [`sign`]
/// takes.
pub trait Unsigned: Clone {
    /// The record the fields build.
    type Record: Signable;
    /// The reviewer the fields name.
    fn reviewer(&self) -> &str;
    /// The record of these fields with `signature` in place of theirs.
    ///
    /// # Errors
    ///
    /// Returns the [`RecordError`] of fields that make no record.
    fn build(self, signature: Option<Signature>) -> Result<Self::Record, RecordError>;
}

impl Unsigned for RecordFields {
    type Record = Record;
    fn reviewer(&self) -> &str {
        &self.approver
    }
    fn build(self, signature: Option<Signature>) -> Result<Record, RecordError> {
        Record::new(RecordFields { signature, ..self })
    }
}

impl Unsigned for NodeFields {
    type Record = Record;
    fn reviewer(&self) -> &str {
        &self.reviewer
    }
    fn build(self, signature: Option<Signature>) -> Result<Record, RecordError> {
        Record::new_v3(NodeFields { signature, ..self })
    }
}

impl Unsigned for PartFields {
    type Record = PartRecord;
    fn reviewer(&self) -> &str {
        &self.reviewer
    }
    fn build(self, signature: Option<Signature>) -> Result<PartRecord, RecordError> {
        PartRecord::new(PartFields { signature, ..self })
    }
}

/// The sshsig namespace of a record's signature, so that a signature the
/// same key made for another purpose — a git commit, say — is not the
/// signature of a record.
pub const NAMESPACE: &str = "record@inka-project.org";

/// The `sig` of a record written for a key that is not where it is written
/// ([`Device::certified`]): the record carries the `key_id` and the `cert`
/// its signature will, and this in place of the signature, which the key
/// fills in where it is kept. Such a record does not verify.
pub const UNSIGNED_SIG: &str = "-";

/// The certificate extension that holds the display name of the reviewer.
pub const DISPLAY_NAME_EXTENSION: &str = "display-name@inka-project.org";

/// The certificate extension that holds the UTC day the issuer confirmed the
/// login with the provider, as an RFC 3339 `full-date` (`2026-12-13`). The
/// issuer reads it to renew a certificate only while the login is recent;
/// verifying a record does not read it, and a certificate verifies with or
/// without it.
pub const LOGGED_IN_EXTENSION: &str = "logged-in@inka-project.org";

/// Whether this build trusts the keys of [`test_issuer`] beside the shipped
/// ones: true only when built with the feature `test-issuer`, which only
/// tests enable. A released inka is built without it.
pub const TRUSTS_TEST_ISSUER: bool = cfg!(feature = "test-issuer");

/// The issuer keys inka ships, one OpenSSH public-key line each: the file
/// `issuer-keys` beside this crate's manifest.
const SHIPPED: &str = include_str!("../issuer-keys");

/// The issuer keys a certificate is trusted under.
///
/// Past keys belong here too: a record signed under a certificate from a key
/// that has since been replaced still verifies.
#[derive(Debug, Clone, Default)]
pub struct Issuers {
    keys: Vec<PublicKey>,
}

impl Issuers {
    /// No issuer key: every signed record fails to verify.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// The keys given.
    #[must_use]
    pub fn new(keys: impl IntoIterator<Item = PublicKey>) -> Self {
        Self {
            keys: keys.into_iter().collect(),
        }
    }

    /// The keys in `text`, one OpenSSH public-key line each; blank lines and
    /// lines starting with `#` are passed over.
    ///
    /// # Errors
    ///
    /// Returns an [`InvalidIssuerKey`] naming the first line that is not a
    /// public key.
    pub fn parse(text: &str) -> Result<Self, InvalidIssuerKey> {
        let mut keys = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let key = PublicKey::from_openssh(line).map_err(|error| InvalidIssuerKey {
                line: index + 1,
                message: error.to_string(),
            })?;
            keys.push(key);
        }
        Ok(Self { keys })
    }

    /// The issuer keys inka ships: those of the file `issuer-keys` of this
    /// crate, compiled in, read once. Built with the feature `test-issuer`,
    /// which only tests enable, the keys of `test_issuer` are trusted too.
    ///
    /// Nothing in this crate reads them by itself: a caller passes them, or
    /// other keys, to what loads records.
    ///
    /// # Panics
    ///
    /// Panics if the shipped file does not parse, which a test rules out.
    #[must_use]
    pub fn shipped() -> &'static Self {
        static SHIPPED_ISSUERS: LazyLock<Issuers> = LazyLock::new(|| {
            #[cfg_attr(not(feature = "test-issuer"), allow(unused_mut))]
            let mut issuers = Issuers::parse(SHIPPED).expect("the shipped issuer keys parse");
            #[cfg(feature = "test-issuer")]
            issuers.keys.extend(test_issuer::issuers().keys);
            issuers
        });
        &SHIPPED_ISSUERS
    }

    /// The keys, in the order given.
    #[must_use]
    pub fn keys(&self) -> &[PublicKey] {
        &self.keys
    }

    fn fingerprints(&self) -> Vec<Fingerprint> {
        self.keys
            .iter()
            .map(|key| key.fingerprint(HashAlg::Sha256))
            .collect()
    }
}

/// A line of a list of issuer keys that is not an OpenSSH public key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line} is not an OpenSSH public key: {message}")]
pub struct InvalidIssuerKey {
    pub line: usize,
    pub message: String,
}

/// The provider of the account a certificate was issued for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    GitHub,
    Google,
}

impl Provider {
    /// The provider's one spelling in a certificate's key id.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Provider::GitHub => "github",
            Provider::Google => "google",
        }
    }

    /// The provider `name` spells, as [`Provider::name`] spells it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "github" => Some(Provider::GitHub),
            "google" => Some(Provider::Google),
            _ => None,
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Who signed a record, as its verified certificate says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signer {
    provider: Provider,
    account: String,
    reviewer: String,
    display_name: String,
}

impl Signer {
    /// The provider of the account.
    #[must_use]
    pub fn provider(&self) -> Provider {
        self.provider
    }

    /// The account's unchanging number at the provider, in decimal digits.
    #[must_use]
    pub fn account(&self) -> &str {
        &self.account
    }

    /// The reviewer name: the certificate's principal, which is the record's
    /// `approver`.
    #[must_use]
    pub fn reviewer(&self) -> &str {
        &self.reviewer
    }

    /// The display name: a label, which plays no part in whose a record is.
    #[must_use]
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    /// Whether `self` and `other` are one reviewer: the reviewer name, the
    /// provider and the account number are all equal. A name is compared as
    /// every approver name is ([`same_name`]).
    #[must_use]
    pub fn same_reviewer(&self, other: &Signer) -> bool {
        self.provider == other.provider
            && self.account == other.account
            && same_name(&self.reviewer, &other.reviewer)
    }
}

/// Why the signature of a record does not verify.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    #[error("`cert` is not an OpenSSH certificate line: {0}")]
    UnreadableCertificate(String),
    #[error("`cert` carries a comment; a certificate is stored without one")]
    CertificateComment,
    #[error("the certificate is of a {0} key; a record is signed with an ed25519 key")]
    NotEd25519(String),
    #[error("the certificate is a host certificate; a record is signed under a user certificate")]
    NotUserCertificate,
    #[error("the certificate has the critical option `{0}`, which inka does not know")]
    UnknownCriticalOption(String),
    #[error("the certificate does not verify under any of the issuer keys inka trusts")]
    UntrustedCertificate,
    #[error(
        "the record's timestamp {0} cannot be held against the certificate's validity: it is \
         not an instant inka can compare"
    )]
    UnreadableTimestamp(String),
    #[error(
        "the record's timestamp {timestamp} lies outside the certificate's validity, \
         {valid_after} to {valid_before}"
    )]
    OutsideValidity {
        timestamp: String,
        valid_after: String,
        valid_before: String,
    },
    #[error("the certificate names {0} reviewers; it names one")]
    Principals(usize),
    #[error("the certificate names the reviewer `{certified}`, not `{approver}`")]
    AnotherReviewer { certified: String, approver: String },
    #[error(
        "the certificate's key id `{0}` is not `<provider>:<account number>`, with the provider \
         `github` or `google`"
    )]
    InvalidKeyId(String),
    #[error("the certificate has no extension `{DISPLAY_NAME_EXTENSION}`")]
    MissingDisplayName,
    #[error("`key_id` is `{key_id}`, but the certificate certifies the key {fingerprint}")]
    KeyIdMismatch { key_id: String, fingerprint: String },
    #[error("`sig` is not an sshsig blob in base64: {0}")]
    UnreadableSignature(String),
    #[error("`sig` is a signature for `{0}`, not for `{NAMESPACE}`")]
    Namespace(String),
    #[error("`sig` is made by another key than the one the certificate certifies")]
    SignatureKey,
    #[error("the signature does not match the record")]
    Mismatch,
}

/// Verifies the signature of `record` under `issuers`, and says who signed
/// it: `None` for an unsigned record.
///
/// A signed record verifies when all of these hold:
///
/// - `cert` is an OpenSSH user certificate of an ed25519 key, stored without
///   a comment, with no critical option;
/// - it verifies under one of `issuers`;
/// - the record's `timestamp` is an instant that can be compared, and lies
///   within its validity, `valid after` included and `valid before` not;
/// - its one principal is the record's `approver`, its key id is
///   `<provider>:<account number>` with the provider `github` or `google`,
///   and it has the extension [`DISPLAY_NAME_EXTENSION`];
/// - `key_id` is the SHA-256 fingerprint of the certified key;
/// - `sig` is an sshsig of the record's canonical bytes, under
///   [`NAMESPACE`], by the certified key.
///
/// No clock is read and no request is made.
///
/// # Errors
///
/// Returns the first [`SignatureError`] found, in the order above.
pub fn verify(record: &impl Signable, issuers: &Issuers) -> Result<Option<Signer>, SignatureError> {
    let Some(signature) = record.signature() else {
        return Ok(None);
    };
    let certificate = Certificate::from_openssh(&signature.cert)
        .map_err(|error| SignatureError::UnreadableCertificate(error.to_string()))?;
    if !certificate.comment().is_empty() {
        return Err(SignatureError::CertificateComment);
    }
    issued(&certificate, issuers)?;
    let valid_after = certificate.valid_after();
    let valid_before = certificate.valid_before();
    // A record's timestamp need not be one jiff reads: it may have more
    // digits of a second than jiff keeps, or lie past jiff's last instant.
    // Such a record is unsigned or refused here, never placed in a validity.
    let instant = record
        .timestamp()
        .as_str()
        .parse::<jiff::Timestamp>()
        .map_err(|_| SignatureError::UnreadableTimestamp(record.timestamp().to_string()))?;
    // One before 1970 lies before every validity, its fraction included:
    // the whole seconds of `1969-12-31T23:59:59.5Z` are 0, which is not
    // where it lies. From 1970 on, its whole seconds are within the validity
    // exactly when it is, since the bounds are whole seconds.
    let within = instant >= jiff::Timestamp::UNIX_EPOCH
        && u64::try_from(instant.as_second())
            .is_ok_and(|second| valid_after <= second && second < valid_before);
    if !within {
        return Err(SignatureError::OutsideValidity {
            timestamp: record.timestamp().to_string(),
            valid_after: unix_time(valid_after),
            valid_before: unix_time(valid_before),
        });
    }

    let signer = signer(&certificate, record.reviewer())?;

    let certified = PublicKey::new(certificate.public_key().clone(), "");
    let fingerprint = certified.fingerprint(HashAlg::Sha256).to_string();
    if signature.key_id != fingerprint {
        return Err(SignatureError::KeyIdMismatch {
            key_id: signature.key_id.clone(),
            fingerprint,
        });
    }

    let sig = decode_sig(&signature.sig)?;
    if sig.namespace() != NAMESPACE {
        return Err(SignatureError::Namespace(sig.namespace().to_owned()));
    }
    if sig.public_key() != certified.key_data() {
        return Err(SignatureError::SignatureKey);
    }
    certified
        .verify(NAMESPACE, &record.canonical_bytes(), &sig)
        .map_err(|_| SignatureError::Mismatch)?;
    Ok(Some(signer))
}

/// The certificate a session signs under, read from `text`, one OpenSSH
/// certificate line as a record's `cert` holds it or as `inka auth` stores
/// it: held to the form of a certificate inka signs under and to an issuer
/// of `issuers`. No clock is read: whether it is valid now is not asked.
///
/// # Errors
///
/// Returns the first [`SignatureError`] found.
pub fn certificate_of(text: &str, issuers: &Issuers) -> Result<Certificate, SignatureError> {
    let certificate = Certificate::from_openssh(text.trim())
        .map_err(|error| SignatureError::UnreadableCertificate(error.to_string()))?;
    issued(&certificate, issuers)?;
    Ok(certificate)
}

/// Whether `text`, one OpenSSH certificate line, names as its signer a key
/// that is none of `issuers`: the one way a certificate fails
/// [`certificate_of`] that a newer list of issuer keys could mend. It says
/// nothing of whether the certificate verifies: one that names a trusted
/// key and is forged, or has an empty validity, is not such a certificate,
/// and neither is text that does not read as a certificate.
#[must_use]
pub fn names_unknown_issuer(text: &str, issuers: &Issuers) -> bool {
    Certificate::from_openssh(text.trim()).is_ok_and(|certificate| {
        !issuers
            .fingerprints()
            .contains(&certificate.signature_key().fingerprint(HashAlg::Sha256))
    })
}

/// Who signs under the certificate `text` holds, read as
/// [`certificate_of`] reads it: its principal is the reviewer.
///
/// # Errors
///
/// Returns the first [`SignatureError`] found.
pub fn certified_signer(text: &str, issuers: &Issuers) -> Result<Signer, SignatureError> {
    let certificate = certificate_of(text, issuers)?;
    let reviewer = match certificate.valid_principals() {
        [reviewer] => reviewer.clone(),
        principals => return Err(SignatureError::Principals(principals.len())),
    };
    signer(&certificate, &reviewer)
}

/// Holds `certificate` to the form of a certificate inka signs under — a
/// user certificate of an ed25519 key with no critical option — and to an
/// issuer of `issuers`.
fn issued(certificate: &Certificate, issuers: &Issuers) -> Result<(), SignatureError> {
    if certificate.algorithm() != Algorithm::Ed25519 {
        return Err(SignatureError::NotEd25519(
            certificate.algorithm().as_str().to_owned(),
        ));
    }
    if certificate.cert_type() != CertType::User {
        return Err(SignatureError::NotUserCertificate);
    }
    if let Some(option) = certificate.critical_options().keys().next() {
        return Err(SignatureError::UnknownCriticalOption(option.clone()));
    }
    // The issuer first: what a certificate says counts for nothing unless an
    // issuer said it. `validate_at` also holds the instant it is given
    // against the validity, which `valid after` itself always passes when
    // the validity is not empty; the instant a certificate is used at is
    // checked apart, so each failure says which it is. A certificate whose
    // validity is empty or inverted is valid at no instant, and so cannot be
    // held against its issuer at all: it is refused here, never passed
    // through unchecked.
    let valid_after = certificate.valid_after();
    if valid_after >= certificate.valid_before()
        || certificate
            .validate_at(valid_after, &issuers.fingerprints())
            .is_err()
    {
        return Err(SignatureError::UntrustedCertificate);
    }
    Ok(())
}

/// Who the certificate says signed a record under the name `approver`.
fn signer(certificate: &Certificate, approver: &str) -> Result<Signer, SignatureError> {
    let [reviewer] = certificate.valid_principals() else {
        return Err(SignatureError::Principals(
            certificate.valid_principals().len(),
        ));
    };
    if reviewer != approver {
        return Err(SignatureError::AnotherReviewer {
            certified: reviewer.clone(),
            approver: approver.to_owned(),
        });
    }
    let key_id = certificate.key_id();
    let (provider, account) = key_id
        .split_once(':')
        .and_then(|(provider, account)| {
            let provider = Provider::from_name(provider)?;
            let digits = !account.is_empty() && account.bytes().all(|byte| byte.is_ascii_digit());
            digits.then(|| (provider, account.to_owned()))
        })
        .ok_or_else(|| SignatureError::InvalidKeyId(key_id.to_owned()))?;
    let display_name = certificate
        .extensions()
        .get(DISPLAY_NAME_EXTENSION)
        .ok_or(SignatureError::MissingDisplayName)?
        .clone();
    Ok(Signer {
        provider,
        account,
        reviewer: reviewer.clone(),
        display_name,
    })
}

/// The sshsig blob that `sig` holds in base64.
fn decode_sig(sig: &str) -> Result<SshSig, SignatureError> {
    let unreadable =
        |error: &dyn fmt::Display| SignatureError::UnreadableSignature(error.to_string());
    let bytes = Base64::decode_vec(sig).map_err(|error| unreadable(&error))?;
    let mut decoder = Decoder::from_bytes(&bytes).map_err(|error| unreadable(&error))?;
    let sshsig = SshSig::decode(&mut decoder).map_err(|error| unreadable(&error))?;
    decoder.finish(sshsig).map_err(|error| unreadable(&error))
}

/// A Unix time as an RFC3339 UTC instant, or the number when it is out of
/// that range (`valid before` is often "forever").
fn unix_time(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map_or_else(|| seconds.to_string(), |instant| instant.to_string())
}

/// Why a record cannot be signed.
#[derive(Debug, thiserror::Error)]
pub enum SignError {
    #[error("the signing key is not an ed25519 key")]
    NotEd25519,
    #[error("the certificate certifies another key than the signing key")]
    AnotherKey,
    #[error("the certificate cannot be written as a line: {0}")]
    Certificate(String),
    #[error("signing failed: {0}")]
    Signing(String),
    #[error("only a record is signed under the namespace `{NAMESPACE}`")]
    Namespace,
    #[error("this device holds the certificate alone, not the key that signs")]
    NoKey,
    #[error(transparent)]
    Record(#[from] RecordError),
}

/// Signs the record `fields` describe with `key`, under `certificate`, its
/// certificate: the record with `key_id`, `sig` and `cert` filled in as
/// [`verify`] reads them. A signature the fields carry is replaced.
///
/// The record is not verified: whether `certificate` holds under an issuer
/// key, names the record's approver and covers its timestamp is for
/// [`Record::verified`] to say.
///
/// # Errors
///
/// Returns [`SignError::NotEd25519`] when `key` is not an ed25519 key,
/// [`SignError::AnotherKey`] when `certificate` does not certify it, and
/// [`SignError::Record`] when the fields do not make a record.
pub fn sign<F: Unsigned>(
    fields: F,
    key: &PrivateKey,
    certificate: &Certificate,
) -> Result<F::Record, SignError> {
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(SignError::NotEd25519);
    }
    if certificate.public_key() != key.public_key().key_data() {
        return Err(SignError::AnotherKey);
    }
    let key_id = key.fingerprint(HashAlg::Sha256).to_string();
    let mut cert = certificate.clone();
    cert.set_comment("");
    let cert = cert
        .to_openssh()
        .map_err(|error| SignError::Certificate(error.to_string()))?;
    // The canonical bytes leave `sig` and `cert` out, so they are those of
    // the record with any value in their place.
    let unsigned = fields.clone().build(Some(Signature {
        key_id: key_id.clone(),
        sig: "-".to_owned(),
        cert: cert.clone(),
    }))?;
    let sig = key
        .sign(NAMESPACE, HashAlg::Sha512, &unsigned.canonical_bytes())
        .map_err(|error| SignError::Signing(error.to_string()))?;
    let sig = sig
        .encode_vec()
        .map_err(|error| SignError::Signing(error.to_string()))?;
    Ok(fields.build(Some(Signature {
        key_id,
        sig: Base64::encode_string(&sig),
        cert,
    }))?)
}

/// The key on a device and its certificate, found fit to sign records at an
/// instant: what `inka review` and `inka serve` sign with.
///
/// The certificate's principal is the reviewer every record it signs is
/// written under.
///
/// A device may also hold the certificate alone ([`Device::certified`]):
/// what a page that computes in a browser holds of the session it records
/// for, the key staying with the server. Such a device writes each record
/// with the key id and the certificate its signature will carry, and the
/// signature left empty ([`Device::sign`]); the record's identifier is then
/// already the signed record's, and the key fills the signature in where it
/// is kept ([`UNSIGNED_SIG`] stands in for it until then).
#[derive(Clone)]
pub struct Device {
    key: Option<PrivateKey>,
    certificate: Certificate,
    signer: Signer,
}

/// Why the key and the certificate on a device do not sign records.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    #[error("the key is protected by a passphrase, which inka does not ask for")]
    Encrypted,
    #[error("the key is not an ed25519 key")]
    NotEd25519,
    #[error("the certificate is for another key than the one on this device")]
    AnotherKey,
    #[error("the certificate expired at {0}")]
    Expired(String),
    #[error("the certificate is not valid until {0}")]
    NotYetValid(String),
    #[error("the certificate's reviewer `{name}` is not a reviewer name: {reason}")]
    ReviewerName {
        name: String,
        reason: ApproverNameError,
    },
    #[error(transparent)]
    Certificate(SignatureError),
}

impl Device {
    /// The device that signs with `key` under `certificate`, when the
    /// certificate certifies `key`, verifies under `issuers`, is valid at
    /// `now` (Unix seconds) and has the form a record's certificate has.
    ///
    /// `now` is the caller's: what writes a record reads the clock, and
    /// what verifies one never does.
    ///
    /// # Errors
    ///
    /// Returns the first [`DeviceError`] found: about the key, then about
    /// the certificate's issuer and form, then about its validity.
    pub fn new(
        key: PrivateKey,
        certificate: Certificate,
        issuers: &Issuers,
        now: u64,
    ) -> Result<Self, DeviceError> {
        if key.is_encrypted() {
            return Err(DeviceError::Encrypted);
        }
        if key.algorithm() != Algorithm::Ed25519 {
            return Err(DeviceError::NotEd25519);
        }
        if certificate.public_key() != key.public_key().key_data() {
            return Err(DeviceError::AnotherKey);
        }
        Self::checked(Some(key), certificate, issuers, now)
    }

    /// The device that holds `certificate` alone, without the key it
    /// certifies, when the certificate verifies under `issuers`, is valid at
    /// `now` (Unix seconds) and has the form a record's certificate has: the
    /// session a page records for, whose key is kept elsewhere.
    ///
    /// # Errors
    ///
    /// Returns the first [`DeviceError`] found about the certificate, as
    /// [`Device::new`] does.
    pub fn certified(
        certificate: Certificate,
        issuers: &Issuers,
        now: u64,
    ) -> Result<Self, DeviceError> {
        Self::checked(None, certificate, issuers, now)
    }

    /// The checks of the certificate [`Device::new`] and
    /// [`Device::certified`] share.
    fn checked(
        key: Option<PrivateKey>,
        certificate: Certificate,
        issuers: &Issuers,
        now: u64,
    ) -> Result<Self, DeviceError> {
        issued(&certificate, issuers).map_err(DeviceError::Certificate)?;
        let reviewer = match certificate.valid_principals() {
            [reviewer] => reviewer.clone(),
            principals => {
                return Err(DeviceError::Certificate(SignatureError::Principals(
                    principals.len(),
                )));
            }
        };
        // A record under the name could not be written: inka refuses it as
        // the approver of a record.
        approver_name(&reviewer).map_err(|reason| DeviceError::ReviewerName {
            name: reviewer.clone(),
            reason,
        })?;
        let signer = signer(&certificate, &reviewer).map_err(DeviceError::Certificate)?;
        if now < certificate.valid_after() {
            return Err(DeviceError::NotYetValid(unix_time(
                certificate.valid_after(),
            )));
        }
        if now >= certificate.valid_before() {
            return Err(DeviceError::Expired(unix_time(certificate.valid_before())));
        }
        Ok(Self {
            key,
            certificate,
            signer,
        })
    }

    /// Who the certificate says signs: its principal is the reviewer.
    #[must_use]
    pub fn signer(&self) -> &Signer {
        &self.signer
    }

    /// Holds the device's certificate to an issuer of `issuers`, as a record
    /// carrying it is held when it is read. A device is made under one set
    /// of issuer keys; what it drafts under another set is checked against
    /// that set, so a draft that would not load is never handed out.
    ///
    /// # Errors
    ///
    /// Returns the first [`SignatureError`] found.
    pub fn issued_under(&self, issuers: &Issuers) -> Result<(), SignatureError> {
        issued(&self.certificate, issuers)
    }

    /// Whether the device holds the key, and so signs: `false` for one made
    /// by [`Device::certified`].
    #[must_use]
    pub fn signs(&self) -> bool {
        self.key.is_some()
    }

    /// The fingerprint of the certified key, as a record's `key_id` names
    /// it.
    #[must_use]
    pub fn key_id(&self) -> String {
        PublicKey::new(self.certificate.public_key().clone(), "")
            .fingerprint(HashAlg::Sha256)
            .to_string()
    }

    /// The certificate as a record's `cert` holds it: one OpenSSH line,
    /// without a comment.
    ///
    /// # Errors
    ///
    /// Returns [`SignError::Certificate`] when it cannot be written as a
    /// line.
    pub fn certificate_line(&self) -> Result<String, SignError> {
        let mut certificate = self.certificate.clone();
        certificate.set_comment("");
        certificate
            .to_openssh()
            .map_err(|error| SignError::Certificate(error.to_string()))
    }

    /// The certificate the device signs under.
    #[must_use]
    pub fn certificate(&self) -> &Certificate {
        &self.certificate
    }

    /// The device of the same key under `certificate`, as [`Device::new`]
    /// takes it: a renewed certificate, say.
    ///
    /// # Errors
    ///
    /// As [`Device::new`].
    pub fn with_certificate(
        &self,
        certificate: Certificate,
        issuers: &Issuers,
        now: u64,
    ) -> Result<Self, DeviceError> {
        if let Some(key) = &self.key {
            return Self::new(key.clone(), certificate, issuers, now);
        }
        // With no private key to check it against, the key is the one the
        // certificate held: a replacement must certify that key.
        if certificate.public_key() != self.certificate.public_key() {
            return Err(DeviceError::AnotherKey);
        }
        Self::certified(certificate, issuers, now)
    }

    /// The UTC day of the login the certificate records in its extension
    /// [`LOGGED_IN_EXTENSION`], as written there; `None` when it has none.
    #[must_use]
    pub fn logged_in(&self) -> Option<&str> {
        self.certificate
            .extensions()
            .get(LOGGED_IN_EXTENSION)
            .map(String::as_str)
    }

    /// An sshsig by the device key over `message`, under `namespace`, as
    /// the issuer asks for one over a challenge: never under [`NAMESPACE`],
    /// which only a record's signature is made under.
    ///
    /// # Errors
    ///
    /// Returns [`SignError::Signing`] when the key cannot sign, and
    /// [`SignError::Namespace`] for [`NAMESPACE`].
    pub fn prove(&self, namespace: &str, message: &[u8]) -> Result<SshSig, SignError> {
        if namespace == NAMESPACE {
            return Err(SignError::Namespace);
        }
        let Some(key) = &self.key else {
            return Err(SignError::NoKey);
        };
        key.sign(namespace, HashAlg::Sha512, message)
            .map_err(|error| SignError::Signing(error.to_string()))
    }

    /// Signs the record `fields` describe, as [`sign`] does.
    ///
    /// A device that holds the certificate alone writes the record with the
    /// `key_id` and the `cert` its signature will carry and `sig`
    /// [`UNSIGNED_SIG`]:
    /// the record the key signs, whose identifier is already the signed
    /// one's. It does not verify until the key fills `sig` in.
    ///
    /// # Errors
    ///
    /// As [`sign`].
    pub fn sign<F: Unsigned>(&self, fields: F) -> Result<F::Record, SignError> {
        match &self.key {
            Some(key) => sign(fields, key, &self.certificate),
            None => Ok(fields.build(Some(Signature {
                key_id: self.key_id(),
                sig: UNSIGNED_SIG.to_owned(),
                cert: self.certificate_line()?,
            }))?),
        }
    }

    /// [`Device::sign`] of the fields of `record`, in the layout it is
    /// written in: the record a page drafted, signed by this device.
    ///
    /// # Errors
    ///
    /// As [`sign`].
    pub fn sign_record(&self, record: &Record) -> Result<Record, SignError> {
        match (record.v3_fields(), record.fields()) {
            (Some(fields), _) => self.sign(fields),
            (None, Some(fields)) => self.sign(fields),
            (None, None) => Err(SignError::Record(RecordError::UnsupportedVersion {
                found: record.version(),
            })),
        }
    }
}

/// The private key is left out.
impl fmt::Debug for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Device")
            .field(
                "key",
                &self
                    .key
                    .as_ref()
                    .map(|key| key.fingerprint(HashAlg::Sha256)),
            )
            .field("signer", &self.signer)
            .finish_non_exhaustive()
    }
}

/// Issuer keys and certificates for tests, which no released inka trusts.
///
/// Built with the feature `test-issuer` — which only tests enable — or for
/// this crate's own unit tests. The private keys are public on purpose:
/// anyone can issue a certificate under them, so nothing signed under them
/// means anything outside a test.
#[cfg(any(test, feature = "test-issuer"))]
pub mod test_issuer {
    use ssh_key::certificate::{Builder, CertType};
    use ssh_key::private::Ed25519Keypair;
    use ssh_key::{Certificate, PrivateKey, PublicKey};

    use super::{DISPLAY_NAME_EXTENSION, Issuers, Provider, Signable, Unsigned, sign};

    /// The seeds of the test issuer keys: an earlier one and the one that
    /// replaced it, so a test can tell that a record certified under a
    /// replaced key still verifies.
    const SEEDS: [[u8; 32]; 2] = [[0x15; 32], [0x16; 32]];

    /// The earlier test issuer key.
    #[must_use]
    pub fn earlier() -> PrivateKey {
        key(SEEDS[0])
    }

    /// The test issuer key that replaced [`earlier`].
    #[must_use]
    pub fn current() -> PrivateKey {
        key(SEEDS[1])
    }

    /// Both test issuer keys, as trusted.
    #[must_use]
    pub fn issuers() -> Issuers {
        Issuers::new([earlier(), current()].map(|key| key.public_key().clone()))
    }

    /// An ed25519 key made from `seed`: a device key of a test.
    #[must_use]
    pub fn device_key(seed: u8) -> PrivateKey {
        key([seed; 32])
    }

    /// [`device_key`]`(seed)` protected by the passphrase `passphrase`, as
    /// `ssh-keygen -N` protects one: a key inka cannot use.
    ///
    /// # Panics
    ///
    /// Panics if the key cannot be encrypted.
    #[must_use]
    pub fn encrypted_device_key(seed: u8, passphrase: &str) -> PrivateKey {
        // A fixed salt and few rounds: the same key every run, made fast.
        let kdf = ssh_key::Kdf::Bcrypt {
            salt: vec![seed; 16],
            rounds: 1,
        };
        device_key(seed)
            .encrypt_with(ssh_key::Cipher::Aes256Ctr, kdf, u32::from(seed), passphrase)
            .expect("a test key encrypts")
    }

    fn key(seed: [u8; 32]) -> PrivateKey {
        PrivateKey::from(Ed25519Keypair::from_seed(&seed))
    }

    /// What a test certificate states.
    #[derive(Debug, Clone)]
    pub struct Grant<'a> {
        pub reviewer: &'a str,
        pub provider: Provider,
        pub account: &'a str,
        pub display_name: &'a str,
        /// Unix seconds.
        pub valid_after: u64,
        /// Unix seconds.
        pub valid_before: u64,
    }

    impl Grant<'_> {
        /// A builder of the certificate of `device` this grant states, to be
        /// changed before it is signed.
        ///
        /// # Panics
        ///
        /// Panics if the validity ends before it starts.
        #[must_use]
        pub fn builder(&self, device: &PublicKey) -> Builder {
            let mut builder = Builder::new(
                [0; 16],
                device.key_data().clone(),
                self.valid_after,
                self.valid_before,
            )
            .expect("a validity that does not end before it starts");
            builder
                .cert_type(CertType::User)
                .and_then(|builder| {
                    builder.key_id(format!("{}:{}", self.provider.name(), self.account))
                })
                .and_then(|builder| builder.valid_principal(self.reviewer))
                .and_then(|builder| builder.extension(DISPLAY_NAME_EXTENSION, self.display_name))
                .expect("the fields of a test certificate");
            builder
        }

        /// The certificate of `device` this grant states, issued under
        /// `issuer`.
        ///
        /// # Panics
        ///
        /// Panics if the certificate cannot be signed.
        #[must_use]
        pub fn issue(&self, device: &PublicKey, issuer: &PrivateKey) -> Certificate {
            self.builder(device)
                .sign(issuer)
                .expect("a test certificate signs")
        }
    }

    /// The record `fields` describe, signed with the device key
    /// `device_key(device)` of the GitHub account `account`, under a
    /// certificate the [`current`] test issuer key gave it for the reviewer
    /// the fields name, valid at any time; verified under [`issuers`].
    ///
    /// # Panics
    ///
    /// Panics if the fields do not make a record.
    #[must_use]
    pub fn signed<F: Unsigned>(fields: F, account: &str, device: u8) -> F::Record {
        let display_name = fields.reviewer().to_owned();
        signed_as(fields, account, device, &display_name)
    }

    /// As [`signed`], under a certificate whose display name is
    /// `display_name`.
    ///
    /// # Panics
    ///
    /// Panics if the fields do not make a record.
    #[must_use]
    pub fn signed_as<F: Unsigned>(
        fields: F,
        account: &str,
        device: u8,
        display_name: &str,
    ) -> F::Record {
        let key = device_key(device);
        let certificate = Grant {
            reviewer: fields.reviewer(),
            provider: Provider::GitHub,
            account,
            display_name,
            valid_after: 0,
            valid_before: u64::MAX,
        }
        .issue(key.public_key(), &current());
        Signable::verified(
            sign(fields, &key, &certificate).expect("the fields make a record"),
            &issuers(),
        )
        .expect("a record signed under a test issuer key verifies")
    }
}

#[cfg(test)]
mod tests {
    use ssh_key::certificate::{Builder, CertType};
    use ssh_key::encoding::Encode;
    use ssh_key::encoding::base64::{Base64, Encoding};
    use ssh_key::{Certificate, HashAlg, PrivateKey};

    use super::test_issuer::{self, Grant, device_key};
    use super::{
        DISPLAY_NAME_EXTENSION, Device, DeviceError, Issuers, LOGGED_IN_EXTENSION, NAMESPACE,
        Provider, SHIPPED, SignError, SignatureError, sign, verify,
    };
    use crate::graph::Side;
    use crate::record::Target;
    use crate::record::v2::{Frontend, Label, Record, RecordFields, Signature};
    use crate::view::Mode;

    /// 2026-12-07T08:30:00Z, the timestamp of [`fields`].
    const AT: u64 = 1_796_632_200;

    /// The fields of an unsigned accept by `iwata` at [`AT`].
    fn fields() -> RecordFields {
        RecordFields {
            target: Target::new(Mode::Fiat, "mass_margin").expect("a valid target"),
            view_hash: "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
                .parse()
                .expect("a valid digest"),
            side: Side::Pro,
            label: Label::Accept,
            comment: None,
            re: None,
            ancestors: vec![["root".to_owned(), "mass_margin".to_owned()]],
            tags: Vec::new(),
            approver: "iwata".to_owned(),
            timestamp: "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
            phase: "M3".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        }
    }

    /// The grant of a certificate to `iwata`, of the GitHub account 1001,
    /// valid for a day either side of [`AT`].
    fn grant() -> Grant<'static> {
        Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: AT - 86_400,
            valid_before: AT + 86_400,
        }
    }

    fn key() -> PrivateKey {
        device_key(1)
    }

    /// A certificate builder for the device key with the validity around
    /// [`AT`] and nothing else set.
    fn bare_builder() -> Builder {
        Builder::new(
            [0; 16],
            key().public_key().key_data().clone(),
            AT - 1,
            AT + 1,
        )
        .expect("a builder")
    }

    /// The record of [`fields`] signed under `certificate`.
    fn signed_under(certificate: &Certificate) -> Record {
        sign(fields(), &key(), certificate).expect("the record signs")
    }

    /// The record of [`fields`] signed under a certificate built from
    /// `builder` and issued under the current test issuer key.
    fn signed_by(builder: Builder) -> Record {
        signed_under(&builder.sign(&test_issuer::current()).expect("signs"))
    }

    fn signed() -> Record {
        signed_under(&grant().issue(key().public_key(), &test_issuer::current()))
    }

    /// `record` with its signature fields replaced by `change`.
    fn with_signature(record: &Record, change: impl FnOnce(&mut Signature)) -> Record {
        let mut signature = record.signature().cloned().expect("a signed record");
        change(&mut signature);
        Record::new(RecordFields {
            signature: Some(signature),
            ..fields()
        })
        .expect("a valid record")
    }

    fn error(record: &Record) -> SignatureError {
        verify(record, &test_issuer::issuers()).expect_err("the signature does not verify")
    }

    #[test]
    fn a_record_signed_under_a_certificate_of_a_trusted_issuer_verifies_and_says_who_signed() {
        // Act
        let signer = verify(&signed(), &test_issuer::issuers())
            .expect("verifies")
            .expect("a signer");

        // Assert
        assert_eq!(signer.provider(), Provider::GitHub);
        assert_eq!(signer.account(), "1001");
        assert_eq!(signer.reviewer(), "iwata");
        assert_eq!(signer.display_name(), "Iwata Satoru");
        let verified = signed()
            .verified(&test_issuer::issuers())
            .expect("verifies");
        assert_eq!(verified.signer(), Some(&signer));
    }

    /// The certificate line of `iwata`'s device key, valid from `valid_after`
    /// up to `valid_before`, issued under `issuer`.
    fn certificate_line(valid_after: u64, valid_before: u64, issuer: &PrivateKey) -> String {
        Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after,
            valid_before,
        }
        .issue(device_key(3).public_key(), issuer)
        .to_openssh()
        .expect("a certificate line")
    }

    #[test]
    fn only_a_certificate_whose_signer_is_no_trusted_key_names_an_unknown_issuer() {
        // Arrange
        let issuers = test_issuer::issuers();
        let another = device_key(0x77);
        let trusted = certificate_line(0, u64::MAX, &test_issuer::current());
        let unknown = certificate_line(0, u64::MAX, &another);

        // Assert
        assert!(super::certificate_of(&trusted, &issuers).is_ok());
        assert_eq!(
            super::certificate_of(&unknown, &issuers).err(),
            Some(SignatureError::UntrustedCertificate)
        );
        assert!(!super::names_unknown_issuer(&trusted, &issuers));
        assert!(super::names_unknown_issuer(&unknown, &issuers));
        assert!(!super::names_unknown_issuer("not a certificate", &issuers));
        // Every key is unknown where none is trusted.
        assert!(super::names_unknown_issuer(&trusted, &Issuers::none()));
    }

    #[test]
    fn an_unsigned_record_has_no_signer_and_nothing_to_verify() {
        let record = Record::new(fields()).expect("a valid record");

        assert_eq!(verify(&record, &Issuers::none()), Ok(None));
        assert!(record.signer().is_none());
    }

    #[test]
    fn the_fields_are_written_as_one_line_each_in_the_decided_encodings() {
        // Act
        let record = signed();
        let signature = record.signature().expect("signed");

        // Assert: the key's fingerprint as OpenSSH spells it.
        assert_eq!(
            signature.key_id,
            key().fingerprint(HashAlg::Sha256).to_string()
        );
        assert!(signature.key_id.starts_with("SHA256:"));
        // The certificate as a public-key line, without a comment.
        let parts: Vec<&str> = signature.cert.split(' ').collect();
        assert_eq!(parts.len(), 2, "{}", signature.cert);
        assert_eq!(parts[0], "ssh-ed25519-cert-v01@openssh.com");
        // The sshsig blob, in base64 on one line.
        assert!(!signature.sig.contains(['\n', '\r', ' ']));
        let blob = Base64::decode_vec(&signature.sig).expect("base64");
        assert!(blob.starts_with(b"SSHSIG"));
    }

    #[test]
    fn a_certificate_comment_is_left_out_of_the_record() {
        // Arrange
        let mut certificate = grant().issue(key().public_key(), &test_issuer::current());
        certificate.set_comment("iwata@laptop");

        // Act
        let record = signed_under(&certificate);

        // Assert
        assert!(!record.signature().expect("signed").cert.contains("laptop"));
        assert!(verify(&record, &test_issuer::issuers()).is_ok());
    }

    #[test]
    fn a_certificate_from_an_issuer_key_since_replaced_still_verifies() {
        // Arrange: certified under the earlier of the two test issuer keys.
        let record = signed_under(&grant().issue(key().public_key(), &test_issuer::earlier()));

        // Assert: trusted while the earlier key is among those trusted.
        assert!(verify(&record, &test_issuer::issuers()).is_ok());
        let current_only = Issuers::new([test_issuer::current().public_key().clone()]);
        assert_eq!(
            verify(&record, &current_only),
            Err(SignatureError::UntrustedCertificate)
        );
    }

    #[test]
    fn a_certificate_of_an_issuer_not_trusted_does_not_verify() {
        let stranger = device_key(0x77);
        let record = signed_under(&grant().issue(key().public_key(), &stranger));

        assert_eq!(error(&record), SignatureError::UntrustedCertificate);
        assert_eq!(
            verify(&signed(), &Issuers::none()),
            Err(SignatureError::UntrustedCertificate)
        );
    }

    #[test]
    fn a_changed_record_does_not_match_its_signature() {
        // Arrange: the same signature on a record with a comment added.
        let original = signed();
        let changed = Record::new(RecordFields {
            comment: Some("added afterwards".to_owned()),
            signature: original.signature().cloned(),
            ..fields()
        })
        .expect("a valid record");

        // Assert
        assert_eq!(error(&changed), SignatureError::Mismatch);
    }

    #[test]
    fn the_timestamp_lies_within_the_validity_from_valid_after_up_to_valid_before() {
        let at = |valid_after: u64, valid_before: u64| {
            let grant = Grant {
                valid_after,
                valid_before,
                ..grant()
            };
            verify(
                &signed_under(&grant.issue(key().public_key(), &test_issuer::current())),
                &test_issuer::issuers(),
            )
        };

        assert!(at(AT, AT + 1).is_ok(), "valid after is included");
        assert!(at(0, u64::MAX).is_ok());
        let outside = |result: Result<_, SignatureError>| {
            matches!(result, Err(SignatureError::OutsideValidity { .. }))
        };
        assert!(outside(at(AT - 10, AT)), "valid before is not");
        assert!(outside(at(AT + 1, AT + 10)), "not yet valid");
        let Err(error) = at(AT + 1, AT + 10) else {
            panic!("outside");
        };
        assert_eq!(
            error.to_string(),
            "the record's timestamp 2026-12-07T08:30:00Z lies outside the certificate's \
             validity, 2026-12-07T08:30:01Z to 2026-12-07T08:30:10Z"
        );
    }

    #[test]
    fn a_certificate_for_another_reviewer_or_for_several_does_not_verify() {
        let other = Grant {
            reviewer: "yamada",
            ..grant()
        };
        assert_eq!(
            error(&signed_under(
                &other.issue(key().public_key(), &test_issuer::current())
            )),
            SignatureError::AnotherReviewer {
                certified: "yamada".to_owned(),
                approver: "iwata".to_owned(),
            }
        );
        // The case of a name too: the certificate names the approver as the
        // record writes it.
        let capital = Grant {
            reviewer: "Iwata",
            ..grant()
        };
        assert!(matches!(
            error(&signed_under(
                &capital.issue(key().public_key(), &test_issuer::current())
            )),
            SignatureError::AnotherReviewer { .. }
        ));
        let mut two = grant().builder(key().public_key());
        two.valid_principal("yamada").expect("a principal");
        assert_eq!(error(&signed_by(two)), SignatureError::Principals(2));
    }

    #[test]
    fn a_key_id_other_than_a_provider_and_an_account_number_does_not_verify() {
        for key_id in [
            "gitlab:1001",
            "github:",
            "github:10a1",
            "github",
            "1001",
            "GitHub:1001",
        ] {
            let mut builder = bare_builder();
            builder
                .cert_type(CertType::User)
                .and_then(|builder| builder.key_id(key_id))
                .and_then(|builder| builder.valid_principal("iwata"))
                .and_then(|builder| builder.extension(DISPLAY_NAME_EXTENSION, "Iwata"))
                .expect("fields");
            assert_eq!(
                error(&signed_by(builder)),
                SignatureError::InvalidKeyId(key_id.to_owned()),
                "{key_id}"
            );
        }
        let google = Grant {
            provider: Provider::Google,
            account: "123456789012345678901",
            ..grant()
        };
        let signer = verify(
            &signed_under(&google.issue(key().public_key(), &test_issuer::current())),
            &test_issuer::issuers(),
        )
        .expect("verifies")
        .expect("a signer");
        assert_eq!(signer.provider(), Provider::Google);
        assert_eq!(signer.account(), "123456789012345678901");
    }

    #[test]
    fn a_certificate_verifies_with_or_without_the_day_of_the_login_and_other_extensions() {
        for extensions in [
            &[][..],
            &[(LOGGED_IN_EXTENSION, "2026-12-01")],
            &[(LOGGED_IN_EXTENSION, "not a day")],
            &[(LOGGED_IN_EXTENSION, "2026-12-01"), ("permit-pty", "")],
        ] {
            let mut builder = grant().builder(key().public_key());
            for (name, value) in extensions {
                builder.extension(*name, *value).expect("an extension");
            }
            let certificate = builder.sign(&test_issuer::current()).expect("signs");
            let signer = verify(&signed_under(&certificate), &test_issuer::issuers())
                .expect("the record verifies")
                .expect("a signer");
            assert_eq!(signer.display_name(), "Iwata Satoru", "{extensions:?}");
            assert!(device_under(certificate).is_ok(), "{extensions:?}");
        }
    }

    #[test]
    fn a_certificate_without_a_display_name_does_not_verify() {
        let mut builder = bare_builder();
        builder
            .cert_type(CertType::User)
            .and_then(|builder| builder.key_id("github:1001"))
            .and_then(|builder| builder.valid_principal("iwata"))
            .and_then(|builder| builder.extension("permit-pty", ""))
            .expect("fields");

        assert_eq!(
            error(&signed_by(builder)),
            SignatureError::MissingDisplayName
        );
    }

    #[test]
    fn a_critical_option_inka_does_not_know_is_refused() {
        let mut builder = grant().builder(key().public_key());
        builder
            .critical_option("force-command", "/bin/true")
            .expect("an option");

        assert_eq!(
            error(&signed_by(builder)),
            SignatureError::UnknownCriticalOption("force-command".to_owned())
        );
    }

    #[test]
    fn a_host_certificate_is_refused() {
        let mut builder = bare_builder();
        builder
            .cert_type(CertType::Host)
            .and_then(|builder| builder.key_id("github:1001"))
            .and_then(|builder| builder.valid_principal("iwata"))
            .expect("fields");

        assert_eq!(
            error(&signed_by(builder)),
            SignatureError::NotUserCertificate
        );
    }

    #[test]
    fn a_key_id_that_is_not_the_certified_key_does_not_verify() {
        let record = with_signature(&signed(), |signature| {
            signature.key_id = device_key(2).fingerprint(HashAlg::Sha256).to_string();
        });

        assert!(matches!(
            error(&record),
            SignatureError::KeyIdMismatch { .. }
        ));
    }

    #[test]
    fn a_signature_for_another_namespace_or_by_another_key_does_not_verify() {
        // Arrange: signatures of the right bytes made otherwise.
        let original = signed();
        let bytes = original.canonical_bytes();
        let resigned = |key: &PrivateKey, namespace: &str, hash: HashAlg| {
            let sig = key
                .sign(namespace, hash, &bytes)
                .expect("signs")
                .encode_vec()
                .expect("encodes");
            with_signature(&original, |signature| {
                signature.sig = Base64::encode_string(&sig);
            })
        };

        // Assert
        assert_eq!(
            error(&resigned(&key(), "git", HashAlg::Sha512)),
            SignatureError::Namespace("git".to_owned())
        );
        assert_eq!(
            error(&resigned(&device_key(2), NAMESPACE, HashAlg::Sha512)),
            SignatureError::SignatureKey
        );
        // An sshsig over SHA-256 is one too.
        assert!(
            verify(
                &resigned(&key(), NAMESPACE, HashAlg::Sha256),
                &test_issuer::issuers()
            )
            .is_ok()
        );
    }

    #[test]
    fn fields_that_cannot_be_read_do_not_verify() {
        let original = signed();
        let unreadable_cert = with_signature(&original, |signature| {
            signature.cert = "certificate-of-2026-12".to_owned();
        });
        assert!(matches!(
            error(&unreadable_cert),
            SignatureError::UnreadableCertificate(_)
        ));
        let commented = with_signature(&original, |signature| {
            signature.cert.push_str(" iwata@laptop");
        });
        assert_eq!(error(&commented), SignatureError::CertificateComment);
        let plain_key = with_signature(&original, |signature| {
            signature.cert = key().public_key().to_openssh().expect("a line");
        });
        assert!(matches!(
            error(&plain_key),
            SignatureError::UnreadableCertificate(_)
        ));
        for sig in ["signature-of-the-canonical-bytes", "U1NIU0lH"] {
            let unreadable_sig = with_signature(&original, |signature| {
                signature.sig = sig.to_owned();
            });
            assert!(
                matches!(
                    error(&unreadable_sig),
                    SignatureError::UnreadableSignature(_)
                ),
                "{sig}"
            );
        }
    }

    /// An ECDSA (NIST P-256) key, of another algorithm than ed25519, made
    /// from a fixed scalar.
    fn ecdsa_key() -> PrivateKey {
        use p256::elliptic_curve::sec1::ToSec1Point;
        use ssh_key::private::{EcdsaKeypair, EcdsaPrivateKey};
        let secret = p256::SecretKey::from_slice(&[0x17; 32]).expect("a valid scalar");
        let public = secret.public_key().to_sec1_point(false);
        PrivateKey::from(EcdsaKeypair::NistP256 {
            public,
            private: EcdsaPrivateKey::from(secret),
        })
    }

    #[test]
    fn a_certificate_of_a_key_other_than_ed25519_does_not_verify() {
        // Arrange: a record signed as `sign` would, but with an ECDSA key
        // under a certificate of that key from a trusted issuer.
        let ecdsa = ecdsa_key();
        let certificate = grant().issue(ecdsa.public_key(), &test_issuer::current());
        let bytes = signed().canonical_bytes();
        let sig = ecdsa
            .sign(NAMESPACE, HashAlg::Sha512, &bytes)
            .expect("signs")
            .encode_vec()
            .expect("encodes");
        let record = with_signature(&signed(), |signature| {
            signature.key_id = ecdsa.fingerprint(HashAlg::Sha256).to_string();
            signature.sig = Base64::encode_string(&sig);
            signature.cert = certificate.to_openssh().expect("a line");
        });

        // Assert
        assert_eq!(
            error(&record),
            SignatureError::NotEd25519("ecdsa-sha2-nistp256".to_owned())
        );
    }

    #[test]
    fn signing_with_a_key_other_than_ed25519_is_refused() {
        let ecdsa = ecdsa_key();
        let certificate = grant().issue(ecdsa.public_key(), &test_issuer::current());

        assert!(matches!(
            sign(fields(), &ecdsa, &certificate),
            Err(SignError::NotEd25519)
        ));
    }

    #[test]
    fn a_signature_with_bytes_after_the_sshsig_blob_does_not_verify() {
        // Arrange: a signature that verifies, with one byte appended.
        let original = signed();
        let mut blob =
            Base64::decode_vec(&original.signature().expect("signed").sig).expect("base64");
        blob.push(0);
        let record = with_signature(&original, |signature| {
            signature.sig = Base64::encode_string(&blob);
        });

        // Assert
        assert!(
            matches!(error(&record), SignatureError::UnreadableSignature(_)),
            "{}",
            error(&record)
        );
    }

    /// The record of [`fields`] at `timestamp`, signed under a certificate
    /// valid from the start of 1970 to the end of time.
    fn signed_at(timestamp: &str) -> Record {
        let certificate = Grant {
            valid_after: 0,
            valid_before: u64::MAX,
            ..grant()
        }
        .issue(key().public_key(), &test_issuer::current());
        sign(
            RecordFields {
                timestamp: timestamp.parse().expect("a valid timestamp"),
                ..fields()
            },
            &key(),
            &certificate,
        )
        .expect("the record signs")
    }

    #[test]
    fn a_timestamp_before_1970_lies_before_a_validity_from_1970_whatever_its_fraction() {
        for timestamp in ["1969-12-31T23:59:59.5Z", "1969-12-31T23:59:59Z"] {
            assert!(
                matches!(
                    error(&signed_at(timestamp)),
                    SignatureError::OutsideValidity { .. }
                ),
                "{timestamp}"
            );
        }
        assert!(
            verify(
                &signed_at("1970-01-01T00:00:00.5Z"),
                &test_issuer::issuers()
            )
            .is_ok()
        );
        assert!(verify(&signed_at("1970-01-01T00:00:00Z"), &test_issuer::issuers()).is_ok());
    }

    #[test]
    fn a_timestamp_that_cannot_be_compared_is_said_so() {
        // A record keeps a timestamp with more digits of a second than an
        // instant has, or one past the last instant that can be compared.
        for timestamp in ["2026-12-07T08:30:00.1234567890Z", "9999-12-31T23:59:59Z"] {
            assert_eq!(
                error(&signed_at(timestamp)),
                SignatureError::UnreadableTimestamp(timestamp.to_owned()),
                "{timestamp}"
            );
        }
        assert_eq!(
            SignatureError::UnreadableTimestamp("9999-12-31T23:59:59Z".to_owned()).to_string(),
            "the record's timestamp 9999-12-31T23:59:59Z cannot be held against the \
             certificate's validity: it is not an instant inka can compare"
        );
    }

    #[test]
    fn signing_with_a_key_the_certificate_does_not_certify_is_refused() {
        let certificate = grant().issue(device_key(2).public_key(), &test_issuer::current());

        assert!(matches!(
            sign(fields(), &key(), &certificate),
            Err(SignError::AnotherKey)
        ));
    }

    #[test]
    fn the_shipped_issuer_keys_parse_and_a_list_skips_comments_and_blank_lines() {
        assert!(Issuers::parse(SHIPPED).is_ok());
        let line = test_issuer::current()
            .public_key()
            .to_openssh()
            .expect("a line");
        let issuers = Issuers::parse(&format!("# a comment\n\n{line}\n")).expect("the list parses");
        assert_eq!(
            issuers.keys(),
            [test_issuer::current().public_key().clone()]
        );
        assert_eq!(
            Issuers::parse("# a comment\nnot a key\n")
                .expect_err("not a key")
                .line,
            2
        );
    }

    #[test]
    fn same_reviewer_needs_the_name_the_provider_and_the_account_alike() {
        let signer = |grant: Grant<'_>| {
            let record = sign(
                RecordFields {
                    approver: grant.reviewer.to_owned(),
                    ..fields()
                },
                &key(),
                &grant.issue(key().public_key(), &test_issuer::current()),
            )
            .expect("signs");
            verify(&record, &test_issuer::issuers())
                .expect("verifies")
                .expect("a signer")
        };
        let one = signer(grant());

        assert!(one.same_reviewer(&signer(Grant {
            display_name: "another label",
            ..grant()
        })));
        assert!(one.same_reviewer(&signer(Grant {
            reviewer: "Iwata",
            ..grant()
        })));
        assert!(!one.same_reviewer(&signer(Grant {
            account: "1002",
            ..grant()
        })));
        assert!(!one.same_reviewer(&signer(Grant {
            provider: Provider::Google,
            ..grant()
        })));
        assert!(!one.same_reviewer(&signer(Grant {
            reviewer: "yamada",
            ..grant()
        })));
    }
    /// The device of [`key`] under `certificate`, at [`AT`].
    fn device_under(certificate: Certificate) -> Result<Device, DeviceError> {
        Device::new(key(), certificate, &test_issuer::issuers(), AT)
    }

    #[test]
    fn a_device_with_a_valid_certificate_signs_as_its_reviewer_what_then_verifies() {
        // Arrange
        let certificate = grant().issue(key().public_key(), &test_issuer::current());

        // Act
        let device = device_under(certificate).expect("the device signs");
        let record = device.sign(fields()).expect("the record signs");

        // Assert
        assert_eq!(device.signer().reviewer(), "iwata");
        assert_eq!(device.signer().account(), "1001");
        let signer = verify(&record, &test_issuer::issuers())
            .expect("the record verifies")
            .expect("the record is signed");
        assert!(signer.same_reviewer(device.signer()));
        // The private key is not printed.
        assert!(!format!("{device:?}").contains("PRIVATE"));
    }

    #[test]
    fn a_device_proves_its_key_under_another_namespace_than_a_record_and_says_when_it_logged_in() {
        let mut builder = grant().builder(key().public_key());
        builder
            .extension(LOGGED_IN_EXTENSION, "2026-12-01")
            .expect("an extension");
        let certificate = builder.sign(&test_issuer::current()).expect("signs");
        let device = device_under(certificate.clone()).expect("the device signs");
        assert_eq!(device.logged_in(), Some("2026-12-01"));
        assert_eq!(device.certificate(), &certificate);
        let without = device
            .with_certificate(
                grant().issue(key().public_key(), &test_issuer::current()),
                &test_issuer::issuers(),
                AT,
            )
            .expect("the device signs");
        assert_eq!(without.logged_in(), None);
        assert_eq!(without.signer(), device.signer());

        let namespace = "certificate-renewal@inka-project.org";
        let sig = device.prove(namespace, b"challenge").expect("a proof");
        key()
            .public_key()
            .verify(namespace, b"challenge", &sig)
            .expect("the proof verifies");
        assert!(matches!(
            device.prove(NAMESPACE, b"challenge"),
            Err(SignError::Namespace)
        ));
    }

    #[test]
    fn a_certificate_out_of_its_validity_is_read_and_makes_no_device() {
        // A day either side of AT: read at a time two days later or earlier.
        let certificate = grant().issue(key().public_key(), &test_issuer::current());
        let line = certificate.to_openssh().expect("a certificate line");
        for (now, out) in [(AT + 2 * 86_400, "expired"), (AT - 2 * 86_400, "future")] {
            // Reading asks for no clock: the certificate is read, and its
            // reviewer named, whenever it is valid.
            let read = super::certificate_of(&line, &test_issuer::issuers()).expect(out);
            assert_eq!(read, certificate, "{out}");
            let signer = super::certified_signer(&line, &test_issuer::issuers()).expect(out);
            assert_eq!(signer.reviewer(), "iwata", "{out}");

            // A device for the session asks whether it is valid now.
            let device = Device::certified(certificate.clone(), &test_issuer::issuers(), now);
            assert!(
                matches!(
                    (&device, out),
                    (Err(DeviceError::Expired(_)), "expired")
                        | (Err(DeviceError::NotYetValid(_)), "future")
                ),
                "{out}: {:?}",
                device.err()
            );
        }

        // Neither reads under issuers that did not give it.
        assert!(super::certificate_of(&line, &Issuers::none()).is_err());
        assert!(super::certified_signer(&line, &Issuers::none()).is_err());
    }

    #[test]
    fn a_device_of_the_certificate_alone_proves_nothing_and_keeps_its_key() {
        let issue =
            |seed: u8| grant().issue(device_key(seed).public_key(), &test_issuer::current());
        let device =
            Device::certified(issue(1), &test_issuer::issuers(), AT).expect("the device holds");

        // No key to prove with; the record namespace is refused before that.
        assert!(matches!(
            device.prove("certificate-renewal@inka-project.org", b"challenge"),
            Err(SignError::NoKey)
        ));
        assert!(matches!(
            device.prove(NAMESPACE, b"challenge"),
            Err(SignError::Namespace)
        ));

        // A renewal of the same key keeps the device of the certificate alone.
        let renewed = device
            .with_certificate(issue(1), &test_issuer::issuers(), AT)
            .expect("the same key");
        assert!(matches!(
            renewed.prove("certificate-renewal@inka-project.org", b"challenge"),
            Err(SignError::NoKey)
        ));
        // A certificate of another key is not the device's.
        assert_eq!(
            device
                .with_certificate(issue(2), &test_issuer::issuers(), AT)
                .err(),
            Some(DeviceError::AnotherKey)
        );
    }

    #[test]
    fn a_certificate_with_an_empty_or_inverted_validity_is_not_trusted() {
        // No issuer signs such a certificate, so one is made by changing the
        // validity of a signed one in its bytes, leaving its signature as it
        // was: it must not pass for want of a check.
        let certificate = grant().issue(key().public_key(), &test_issuer::current());
        let bytes = certificate.to_bytes().expect("the certificate encodes");
        let before = (AT + 86_400).to_be_bytes();
        let at = bytes
            .windows(8)
            .position(|window| window == before)
            .expect("valid before is in the bytes");
        for bound in [AT - 86_400, AT - 86_401] {
            let mut forged = bytes.clone();
            forged[at..at + 8].copy_from_slice(&bound.to_be_bytes());
            let forged = Certificate::from_bytes(&forged).expect("the bytes decode");
            assert!(forged.valid_after() >= forged.valid_before());
            assert_eq!(
                super::issued(&forged, &test_issuer::issuers()),
                Err(SignatureError::UntrustedCertificate),
                "valid before {bound}"
            );
            // It fails as a certificate of an unknown issuer does, and is
            // not one: its signer is a trusted key.
            let line = forged.to_openssh().expect("a certificate line");
            assert!(
                !super::names_unknown_issuer(&line, &test_issuer::issuers()),
                "valid before {bound}"
            );
        }
    }

    #[test]
    fn a_certificate_valid_from_valid_after_up_to_valid_before_signs_only_then() {
        let certificate = || grant().issue(key().public_key(), &test_issuer::current());
        let at = |now: u64| Device::new(key(), certificate(), &test_issuer::issuers(), now);
        assert!(at(AT - 86_400).is_ok());
        assert!(at(AT + 86_399).is_ok());
        assert_eq!(
            at(AT - 86_401).map(|_| ()),
            Err(DeviceError::NotYetValid("2026-12-06T08:30:00Z".to_owned()))
        );
        assert_eq!(
            at(AT + 86_400).map(|_| ()),
            Err(DeviceError::Expired("2026-12-08T08:30:00Z".to_owned()))
        );
    }

    #[test]
    fn a_certificate_that_does_not_fit_the_key_or_does_not_verify_does_not_sign() {
        // Another key's certificate.
        let another = grant().issue(device_key(2).public_key(), &test_issuer::current());
        assert_eq!(
            device_under(another).map(|_| ()),
            Err(DeviceError::AnotherKey)
        );
        // An issuer inka does not trust.
        let untrusted = grant().issue(key().public_key(), &device_key(9));
        assert_eq!(
            device_under(untrusted).map(|_| ()),
            Err(DeviceError::Certificate(
                SignatureError::UntrustedCertificate
            ))
        );
        // Two reviewers.
        let mut two = grant().builder(key().public_key());
        two.valid_principal("yamada").expect("a principal");
        let two = two.sign(&test_issuer::current()).expect("signs");
        assert_eq!(
            device_under(two).map(|_| ()),
            Err(DeviceError::Certificate(SignatureError::Principals(2)))
        );
        // A key id that is not an account.
        let mut builder = bare_builder();
        builder
            .cert_type(CertType::User)
            .and_then(|builder| builder.key_id("iwata"))
            .and_then(|builder| builder.valid_principal("iwata"))
            .and_then(|builder| builder.extension(DISPLAY_NAME_EXTENSION, "Iwata"))
            .expect("the fields");
        let certificate = builder.sign(&test_issuer::current()).expect("signs");
        assert_eq!(
            device_under(certificate).map(|_| ()),
            Err(DeviceError::Certificate(SignatureError::InvalidKeyId(
                "iwata".to_owned()
            )))
        );
    }

    #[test]
    fn a_certificate_for_a_name_no_record_can_carry_does_not_sign() {
        let bad = Grant {
            reviewer: "bad/name",
            ..grant()
        }
        .issue(key().public_key(), &test_issuer::current());
        assert_eq!(
            device_under(bad).map(|_| ()),
            Err(DeviceError::ReviewerName {
                name: "bad/name".to_owned(),
                reason: crate::record::v2::ApproverNameError::Character('/'),
            })
        );
    }

    #[test]
    fn a_key_with_a_passphrase_does_not_sign() {
        // Written out and read back, as a key file is.
        let written = test_issuer::encrypted_device_key(1, "test passphrase")
            .to_openssh(ssh_key::LineEnding::LF)
            .expect("the key writes");
        let key = PrivateKey::from_openssh(&written).expect("an encrypted key reads");
        let certificate = grant().issue(key.public_key(), &test_issuer::current());
        assert_eq!(
            Device::new(key, certificate, &test_issuer::issuers(), AT).map(|_| ()),
            Err(DeviceError::Encrypted)
        );
    }
}

//! Signing with an ed25519 key held outside the core.
//!
//! The application opened directly in a browser keeps its key in the
//! browser, where it cannot be read out: the browser signs raw bytes and
//! gives back the 64 bytes of an ed25519 signature, and nothing else. The
//! core builds what is signed and wraps what comes back, so that the format
//! of an sshsig and of a signed record lives here alone:
//!
//! - [`signed_data`] is what the key signs for an sshsig over a message under
//!   a namespace, with SHA-512, as `ssh-keygen -Y sign` signs it;
//! - [`sshsig`] wraps the raw signature into that sshsig, and checks it;
//! - [`record_signed_data`] and [`with_signature`] do the same for a record
//!   a certificate-only [`Device`](super::Device) wrote with `sig` left
//!   [`UNSIGNED_SIG`], whose identifier is already the signed record's.
//!
//! What comes out is byte for byte what a key held by the core makes
//! ([`super::sign`]): an ed25519 signature is deterministic.

use ssh_key::encoding::Encode;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::public::{Ed25519PublicKey, KeyData};
use ssh_key::{Algorithm, Certificate, HashAlg, PublicKey, Signature, SshSig};

use super::{
    Issuers, LOGGED_IN_EXTENSION, NAMESPACE, SignError, SignatureError, UNSIGNED_SIG,
    certificate_of, certified_signer,
};
use crate::record::v2::{Record, Signature as RecordSignature};

/// The bytes of an ed25519 signature.
pub const SIGNATURE_BYTES: usize = 64;

/// The bytes of an ed25519 public key.
pub const PUBLIC_KEY_BYTES: usize = 32;

/// The bytes an ed25519 key signs to make the sshsig of `message` under
/// `namespace`, with SHA-512.
///
/// # Errors
///
/// Returns [`SignError::Signing`] for an empty namespace.
pub fn signed_data(namespace: &str, message: &[u8]) -> Result<Vec<u8>, SignError> {
    if namespace.is_empty() {
        return Err(SignError::Signing("an empty namespace".to_owned()));
    }
    SshSig::signed_data(namespace, HashAlg::Sha512, message)
        .map_err(|error| SignError::Signing(error.to_string()))
}

/// The ed25519 public key of the 32 bytes `raw`.
///
/// # Errors
///
/// Returns [`SignError::NotEd25519`] for bytes that are not 32.
pub fn public_key(raw: &[u8]) -> Result<PublicKey, SignError> {
    let bytes: [u8; PUBLIC_KEY_BYTES] = raw.try_into().map_err(|_| SignError::NotEd25519)?;
    Ok(PublicKey::from(KeyData::Ed25519(Ed25519PublicKey(bytes))))
}

/// The sshsig of `message` under `namespace` that the raw ed25519
/// `signature` of the key `key` makes, checked to verify.
///
/// # Errors
///
/// Returns [`SignError::NotEd25519`] when `key` is not an ed25519 key and
/// [`SignError::Signing`] when `signature` is not 64 bytes or does not
/// verify.
pub fn sshsig(
    key: &PublicKey,
    namespace: &str,
    message: &[u8],
    signature: &[u8],
) -> Result<SshSig, SignError> {
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(SignError::NotEd25519);
    }
    if signature.len() != SIGNATURE_BYTES {
        return Err(SignError::Signing(format!(
            "an ed25519 signature is {SIGNATURE_BYTES} bytes, not {}",
            signature.len()
        )));
    }
    let signature = Signature::new(Algorithm::Ed25519, signature.to_vec())
        .map_err(|error| SignError::Signing(error.to_string()))?;
    let sshsig = SshSig::new(
        key.key_data().clone(),
        namespace,
        HashAlg::Sha512,
        signature,
    )
    .map_err(|error| SignError::Signing(error.to_string()))?;
    key.verify(namespace, message, &sshsig)
        .map_err(|_| SignError::Signing("the signature does not verify".to_owned()))?;
    Ok(sshsig)
}

/// `sshsig` as base64 of its binary form: how a request to the issuer, and
/// a record's `sig`, carry one.
///
/// # Errors
///
/// Returns [`SignError::Signing`] when it cannot be encoded.
pub fn encoded(sshsig: &SshSig) -> Result<String, SignError> {
    let blob = sshsig
        .encode_vec()
        .map_err(|error| SignError::Signing(error.to_string()))?;
    Ok(Base64::encode_string(&blob))
}

/// What a page that holds a key outside the core reads of its certificate:
/// whose it is, for which key, and until when it can be used and renewed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CertificateSummary {
    /// The reviewer the certificate names: who its records are written as.
    pub reviewer: String,
    /// The display name it carries.
    pub display_name: String,
    /// The provider of the account, `github` or `google`.
    pub provider: String,
    /// The account at the provider.
    pub account: String,
    /// The SHA-256 fingerprint of the key it certifies, as a record's
    /// `key_id` holds it.
    pub key_fingerprint: String,
    /// Unix seconds from which it is valid.
    pub valid_after: u64,
    /// Unix seconds before which it is valid.
    pub valid_before: u64,
    /// The UTC day the issuer confirmed the login, `YYYY-MM-DD`, or `None`
    /// for a certificate without one, which is not renewed.
    pub logged_in: Option<String>,
}

/// The summary of `text`, one OpenSSH certificate line, held to an issuer
/// key of `issuers` and to the form of a record's certificate, but not to a
/// clock: whether it is valid now is the caller's to compare.
///
/// # Errors
///
/// Returns the [`SignatureError`] of a certificate that does not hold.
pub fn certificate_summary(
    text: &str,
    issuers: &Issuers,
) -> Result<CertificateSummary, SignatureError> {
    let certificate = certificate_of(text, issuers)?;
    let signer = certified_signer(text, issuers)?;
    Ok(CertificateSummary {
        reviewer: signer.reviewer().to_owned(),
        display_name: signer.display_name().to_owned(),
        provider: signer.provider().name().to_owned(),
        account: signer.account().to_owned(),
        key_fingerprint: PublicKey::from(certificate.public_key().clone())
            .fingerprint(HashAlg::Sha256)
            .to_string(),
        valid_after: certificate.valid_after(),
        valid_before: certificate.valid_before(),
        logged_in: certificate.extensions().get(LOGGED_IN_EXTENSION).cloned(),
    })
}

/// The signature `record` waits for: the one a certificate-only device
/// wrote, with `sig` [`UNSIGNED_SIG`].
fn awaited(record: &Record) -> Result<(&RecordSignature, Certificate), SignError> {
    let signature = record
        .signature()
        .filter(|signature| signature.sig == UNSIGNED_SIG)
        .ok_or_else(|| {
            SignError::Signing(format!(
                "only a record whose `sig` is `{UNSIGNED_SIG}` is signed here"
            ))
        })?;
    let certificate = Certificate::from_openssh(&signature.cert)
        .map_err(|error| SignError::Certificate(error.to_string()))?;
    let key = PublicKey::from(certificate.public_key().clone());
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(SignError::NotEd25519);
    }
    if key.fingerprint(HashAlg::Sha256).to_string() != signature.key_id {
        return Err(SignError::AnotherKey);
    }
    Ok((signature, certificate))
}

/// The bytes the key of `record`'s certificate signs for the record: the
/// sshsig data over its canonical bytes under [`NAMESPACE`].
///
/// # Errors
///
/// Returns [`SignError::Signing`] when `record` does not wait for a
/// signature, [`SignError::Certificate`] when its certificate cannot be
/// read, and [`SignError::AnotherKey`] when its key id is not the
/// certificate's key.
pub fn record_signed_data(record: &Record) -> Result<Vec<u8>, SignError> {
    awaited(record)?;
    signed_data(NAMESPACE, &record.canonical_bytes())
}

/// `record` with the raw ed25519 `signature` of its certificate's key
/// filled in: the record [`super::sign`] writes with that key.
///
/// The record is not verified against issuer keys: whether its certificate
/// holds is for [`Record::verified`] to say.
///
/// # Errors
///
/// As [`record_signed_data`], and [`SignError::Signing`] when `signature`
/// does not verify over the record.
pub fn with_signature(record: &Record, signature: &[u8]) -> Result<Record, SignError> {
    let (awaited, certificate) = awaited(record)?;
    let key = PublicKey::from(certificate.public_key().clone());
    let sshsig = sshsig(&key, NAMESPACE, &record.canonical_bytes(), signature)?;
    Ok(record.with_signature(Some(RecordSignature {
        key_id: awaited.key_id.clone(),
        sig: encoded(&sshsig)?,
        cert: awaited.cert.clone(),
    }))?)
}

#[cfg(test)]
mod tests {
    use ssh_key::HashAlg;

    use super::{public_key, record_signed_data, signed_data, sshsig, with_signature};
    use crate::graph::Side;
    use crate::identity::test_issuer::{self, Grant, device_key};
    use crate::identity::{Device, NAMESPACE, Provider, SignError, UNSIGNED_SIG, sign};
    use crate::record::Target;
    use crate::record::v2::{Frontend, Label, Record, RecordFields};
    use crate::view::Mode;

    /// 2026-12-07T08:30:00Z.
    const AT: u64 = 1_796_632_200;

    /// The raw ed25519 signature `key` makes over the sshsig data of
    /// `message` under `namespace`, as a browser gives it: the signature
    /// inside the sshsig the key makes natively.
    fn raw(key: &ssh_key::PrivateKey, namespace: &str, message: &[u8]) -> Vec<u8> {
        key.sign(namespace, HashAlg::Sha512, message)
            .expect("a native sshsig")
            .signature_bytes()
            .to_vec()
    }

    #[test]
    fn an_sshsig_from_a_raw_signature_is_the_one_the_key_makes() {
        let key = device_key(7);
        let message = b"challenge-1234";
        let namespace = "certificate-request@inka-project.org";
        let made = sshsig(
            key.public_key(),
            namespace,
            message,
            &raw(&key, namespace, message),
        )
        .expect("verifies");
        let native = key
            .sign(namespace, HashAlg::Sha512, message)
            .expect("a native sshsig");
        assert_eq!(made, native);
        // What the raw signature is over is the sshsig data.
        assert!(
            signed_data(namespace, message)
                .expect("the data")
                .starts_with(b"SSHSIG")
        );
        // Over another message, by another key, or not 64 bytes: refused.
        assert!(matches!(
            sshsig(
                key.public_key(),
                namespace,
                b"other",
                &raw(&key, namespace, message)
            ),
            Err(SignError::Signing(_))
        ));
        assert!(matches!(
            sshsig(
                device_key(8).public_key(),
                namespace,
                message,
                &raw(&key, namespace, message)
            ),
            Err(SignError::Signing(_))
        ));
        assert!(matches!(
            sshsig(key.public_key(), namespace, message, &[0; 63]),
            Err(SignError::Signing(_))
        ));
        assert!(matches!(
            signed_data("", message),
            Err(SignError::Signing(_))
        ));
    }

    #[test]
    fn the_public_key_of_raw_bytes_is_the_key() {
        let key = device_key(7);
        let raw = key.public_key().key_data().ed25519().expect("ed25519").0;
        assert_eq!(&public_key(&raw).expect("a key"), key.public_key());
        assert!(matches!(public_key(&raw[..31]), Err(SignError::NotEd25519)));
    }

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
            frontend: Frontend::Browser,
            signature: None,
        }
    }

    /// The record a certificate-only device of `device_key(seed)` drafts,
    /// the record that key signs natively, and the key.
    fn drafted_and_native(seed: u8) -> (Record, Record, ssh_key::PrivateKey) {
        let key = device_key(seed);
        let certificate = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: AT - 86_400,
            valid_before: AT + 86_400,
        }
        .issue(key.public_key(), &test_issuer::current());
        let native = sign(fields(), &key, &certificate).expect("signed natively");
        let device = Device::certified(certificate, &test_issuer::issuers(), AT)
            .expect("a certificate-only device");
        let drafted = device.sign(fields()).expect("drafted");
        (drafted, native, key)
    }

    #[test]
    fn a_record_signed_outside_is_the_record_the_key_signs_natively() {
        let (drafted, native, key) = drafted_and_native(9);
        assert_eq!(drafted.signature().expect("a signature").sig, UNSIGNED_SIG);
        let data = record_signed_data(&drafted).expect("the data");
        assert_eq!(
            data,
            signed_data(NAMESPACE, &drafted.canonical_bytes()).expect("the data")
        );
        let signed = with_signature(&drafted, &raw(&key, NAMESPACE, &drafted.canonical_bytes()))
            .expect("signed");
        assert_eq!(
            serde_json::to_string(&signed).unwrap(),
            serde_json::to_string(&native).unwrap()
        );
        assert_eq!(signed.id(), drafted.id());
        signed
            .verified(&test_issuer::issuers())
            .expect("the record verifies");
    }

    #[test]
    fn a_record_v3_signed_outside_is_the_record_v3_the_key_signs_natively() {
        // Arrange: the fields of a record v3 on a node, in a project without
        // phases, drafted by a certificate-only device.
        let key = device_key(12);
        let certificate = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: AT - 86_400,
            valid_before: AT + 86_400,
        }
        .issue(key.public_key(), &test_issuer::current());
        let v2 = fields();
        let v3 = crate::record::v3::NodeFields {
            target: v2.target,
            view_hash: v2.view_hash,
            side: v2.side,
            label: v2.label,
            comment: v2.comment,
            re: v2.re,
            ancestors: v2.ancestors,
            tags: v2.tags,
            reviewer: v2.approver,
            timestamp: v2.timestamp,
            phase: None,
            until: None,
            policy_hash: None,
            frontend: v2.frontend,
            signature: None,
        };
        let native = sign(v3.clone(), &key, &certificate).expect("signed natively");
        let device = Device::certified(certificate, &test_issuer::issuers(), AT)
            .expect("a certificate-only device");
        let drafted = device.sign(v3).expect("drafted");

        // Act
        let signed = with_signature(&drafted, &raw(&key, NAMESPACE, &drafted.canonical_bytes()))
            .expect("signed");

        // Assert: the draft is a record v3 that waits for its signature, and
        // signed it is the line the key writes, in the same layout.
        assert_eq!(drafted.version(), 3);
        assert_eq!(drafted.signature().expect("a signature").sig, UNSIGNED_SIG);
        let line = serde_json::to_string(&signed).unwrap();
        assert_eq!(line, serde_json::to_string(&native).unwrap());
        assert_eq!(signed.id(), drafted.id());
        assert_eq!(
            crate::record::v3::node_from_line(&line).expect("a record"),
            Some(signed.clone())
        );
        signed
            .verified(&test_issuer::issuers())
            .expect("the record verifies");
    }

    #[test]
    fn only_a_record_waiting_for_its_signature_is_signed_outside() {
        let (drafted, native, key) = drafted_and_native(10);
        // Signed already.
        assert!(matches!(
            record_signed_data(&native),
            Err(SignError::Signing(_))
        ));
        // Unsigned altogether.
        let bare = Record::new(RecordFields {
            signature: None,
            ..drafted.fields().expect("a record v2")
        })
        .expect("a record");
        assert!(matches!(
            record_signed_data(&bare),
            Err(SignError::Signing(_))
        ));
        // A signature by another key, or over other bytes, is refused.
        let canonical = drafted.canonical_bytes();
        assert!(matches!(
            with_signature(&drafted, &raw(&device_key(11), NAMESPACE, &canonical)),
            Err(SignError::Signing(_))
        ));
        assert!(matches!(
            with_signature(&drafted, &raw(&key, NAMESPACE, b"other bytes")),
            Err(SignError::Signing(_))
        ));
    }

    /// An ECDSA (NIST P-256) key, of another algorithm than ed25519, made
    /// from a fixed scalar.
    fn ecdsa_key() -> ssh_key::PrivateKey {
        use p256::elliptic_curve::sec1::ToSec1Point;
        use ssh_key::private::{EcdsaKeypair, EcdsaPrivateKey};
        let secret = p256::SecretKey::from_slice(&[0x17; 32]).expect("a valid scalar");
        let public = secret.public_key().to_sec1_point(false);
        ssh_key::PrivateKey::from(EcdsaKeypair::NistP256 {
            public,
            private: EcdsaPrivateKey::from(secret),
        })
    }

    /// `drafted` with the parts of its awaited signature `change` makes.
    fn drafted_with(
        drafted: &Record,
        change: impl FnOnce(&mut crate::record::v2::Signature),
    ) -> Record {
        let mut signature = drafted.signature().expect("a signature").clone();
        change(&mut signature);
        Record::new(RecordFields {
            signature: Some(signature),
            ..drafted.fields().expect("a record v2")
        })
        .expect("a record")
    }

    /// What both helpers that read the awaited signature say of `record`:
    /// they read it in the same place, so they refuse it alike.
    fn both_refuse(record: &Record, key: &ssh_key::PrivateKey) -> [SignError; 2] {
        let data = record_signed_data(record).expect_err("the data is refused");
        let signed = with_signature(record, &raw(key, NAMESPACE, &record.canonical_bytes()))
            .expect_err("the signature is refused");
        [data, signed]
    }

    #[test]
    fn a_draft_whose_certificate_cannot_be_read_is_refused() {
        let (drafted, _, key) = drafted_and_native(12);
        let record = drafted_with(&drafted, |signature| {
            signature.cert = "ssh-ed25519-cert-v01@openssh.com AAAA not a certificate".to_owned();
        });
        for error in both_refuse(&record, &key) {
            assert!(matches!(error, SignError::Certificate(_)), "{error:?}");
        }
    }

    #[test]
    fn a_draft_whose_certificate_is_not_of_an_ed25519_key_is_refused() {
        let (drafted, _, key) = drafted_and_native(13);
        let ecdsa = ecdsa_key();
        let certificate = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: AT - 86_400,
            valid_before: AT + 86_400,
        }
        .issue(ecdsa.public_key(), &test_issuer::current());
        let record = drafted_with(&drafted, |signature| {
            signature.key_id = ecdsa.fingerprint(HashAlg::Sha256).to_string();
            signature.cert = certificate.to_openssh().expect("a line");
        });
        for error in both_refuse(&record, &key) {
            assert!(matches!(error, SignError::NotEd25519), "{error:?}");
        }
    }

    #[test]
    fn a_draft_whose_key_id_is_not_its_certificates_key_is_refused() {
        let (drafted, _, key) = drafted_and_native(14);
        let record = drafted_with(&drafted, |signature| {
            signature.key_id = device_key(15).fingerprint(HashAlg::Sha256).to_string();
        });
        for error in both_refuse(&record, &key) {
            assert!(matches!(error, SignError::AnotherKey), "{error:?}");
        }
    }

    #[test]
    fn an_sshsig_for_a_key_other_than_ed25519_is_refused() {
        let ecdsa = ecdsa_key();
        let message = b"challenge-1234";
        let namespace = "certificate-request@inka-project.org";
        let signature = raw(&device_key(7), namespace, message);
        assert!(matches!(
            sshsig(ecdsa.public_key(), namespace, message, &signature),
            Err(SignError::NotEd25519)
        ));
    }

    #[test]
    fn a_certificate_is_summed_up_without_a_clock() {
        let key = device_key(12);
        let certificate = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 10,
            valid_before: 20,
        }
        .issue(key.public_key(), &test_issuer::current());
        let line = certificate.to_openssh().expect("a line");
        let summary = super::certificate_summary(&line, &test_issuer::issuers()).expect("it holds");
        assert_eq!(summary.reviewer, "iwata");
        assert_eq!(summary.display_name, "Iwata Satoru");
        assert_eq!(summary.provider, "github");
        assert_eq!(summary.account, "1001");
        assert_eq!(
            summary.key_fingerprint,
            key.fingerprint(HashAlg::Sha256).to_string()
        );
        // Long expired, and still read: the clock is the caller's.
        assert_eq!((summary.valid_after, summary.valid_before), (10, 20));
        assert_eq!(summary.logged_in, None);
        // Not under a trusted issuer: refused.
        assert!(super::certificate_summary(&line, &crate::identity::Issuers::none()).is_err());
    }

    #[test]
    fn the_day_of_the_login_is_read_into_the_summary_and_its_json() {
        // The page renews by this day: lost, renewal would stop quietly.
        let key = device_key(13);
        let grant = Grant {
            reviewer: "iwata",
            provider: Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 10,
            valid_before: 20,
        };
        let mut builder = grant.builder(key.public_key());
        builder
            .extension(crate::identity::LOGGED_IN_EXTENSION, "2026-12-01")
            .expect("an extension");
        let certificate = builder.sign(&test_issuer::current()).expect("signs");
        let line = certificate.to_openssh().expect("a line");
        let summary = super::certificate_summary(&line, &test_issuer::issuers()).expect("it holds");
        assert_eq!(summary.logged_in.as_deref(), Some("2026-12-01"));
        let json = serde_json::to_value(&summary).expect("it serializes");
        assert_eq!(json["logged_in"], "2026-12-01");
    }
}

//! The issuer's key and the certificates it signs.

use sha2::{Digest, Sha256};
use ssh_key::certificate::{Builder, CertType};
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{Certificate, PrivateKey, PublicKey};

use crate::{BACKDATE_SECONDS, DISPLAY_NAME_EXTENSION, LOGGED_IN_EXTENSION, VALIDITY_SECONDS, hex};

/// The PEM label of a PKCS #8 private key. Kept apart from the armour so
/// that no line of this file looks like the start of a key.
const PKCS8_LABEL: &str = "PRIVATE KEY";

/// The DER of a PKCS #8 ed25519 private key up to its 32-byte seed, as
/// `openssl genpkey -algorithm ed25519` writes it (RFC 8410): a version 0
/// `OneAsymmetricKey` with the algorithm 1.3.101.112 and no public key.
const PKCS8_ED25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// The private key the issuer signs certificates with.
#[derive(Clone)]
pub struct IssuerKey(PrivateKey);

/// Why a secret `ISSUER_KEY_A` or `ISSUER_KEY_B` cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IssuerKeyError {
    #[error("the secret is not a PEM block labelled `{PKCS8_LABEL}`")]
    NotPem,
    #[error("the secret is not base64 inside its PEM armour")]
    NotBase64,
    #[error("the secret is not an unencrypted PKCS #8 ed25519 private key")]
    NotEd25519,
}

impl IssuerKey {
    /// The key as the Worker holds it in a secret of its slot: an
    /// ed25519 private key in PKCS #8 PEM, as
    /// `openssl genpkey -algorithm ed25519` writes it to its standard output.
    ///
    /// # Errors
    ///
    /// Returns an [`IssuerKeyError`] when the text is not such a key.
    pub fn from_secret(text: &str) -> Result<Self, IssuerKeyError> {
        let begin = format!("-----BEGIN {PKCS8_LABEL}-----");
        let end = format!("-----END {PKCS8_LABEL}-----");
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        if lines.next() != Some(begin.as_str()) {
            return Err(IssuerKeyError::NotPem);
        }
        let mut body = String::new();
        let mut ended = false;
        for line in lines {
            if ended {
                return Err(IssuerKeyError::NotPem);
            }
            if line == end {
                ended = true;
            } else {
                body.push_str(line);
            }
        }
        if !ended {
            return Err(IssuerKeyError::NotPem);
        }
        let der = Base64::decode_vec(&body).map_err(|_| IssuerKeyError::NotBase64)?;
        let seed = der
            .strip_prefix(&PKCS8_ED25519_PREFIX[..])
            .and_then(|seed| <[u8; 32]>::try_from(seed).ok())
            .ok_or(IssuerKeyError::NotEd25519)?;
        Ok(Self::from_seed(seed))
    }

    /// The ed25519 key of `seed`.
    #[must_use]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(PrivateKey::from(Ed25519Keypair::from_seed(&seed)))
    }

    /// The public key, as an OpenSSH line without a comment: what goes
    /// into `crate/inka-core/issuer-keys`.
    ///
    /// # Panics
    ///
    /// Never: an ed25519 public key always encodes.
    #[must_use]
    pub fn public_key_line(&self) -> String {
        PublicKey::new(self.0.public_key().key_data().clone(), "")
            .to_openssh()
            .expect("an ed25519 public key encodes")
    }

    /// The public key.
    #[must_use]
    pub fn public_key(&self) -> &PublicKey {
        self.0.public_key()
    }

    /// The certificate of `device` for `holder`, issued at `now` (Unix
    /// seconds): valid after `now` − [`BACKDATE_SECONDS`] and before `now` +
    /// [`VALIDITY_SECONDS`]. Its nonce is `nonce`. It is an OpenSSH user
    /// certificate with no critical option and the two extensions
    /// [`DISPLAY_NAME_EXTENSION`] and [`LOGGED_IN_EXTENSION`], signed with
    /// this key.
    ///
    /// # Errors
    ///
    /// Returns the error of ssh-key when the certificate cannot be built or
    /// signed.
    pub fn issue(
        &self,
        device: &PublicKey,
        holder: &Holder<'_>,
        now: u64,
        nonce: [u8; 32],
    ) -> Result<Certificate, ssh_key::Error> {
        let valid_after = now.saturating_sub(BACKDATE_SECONDS);
        let valid_before = now.saturating_add(VALIDITY_SECONDS);
        let mut builder =
            Builder::new(nonce, device.key_data().clone(), valid_after, valid_before)?;
        builder
            .cert_type(CertType::User)?
            .key_id(holder.key_id)?
            .valid_principal(holder.reviewer)?
            .extension(DISPLAY_NAME_EXTENSION, holder.display_name)?
            .extension(LOGGED_IN_EXTENSION, holder.logged_in)?;
        builder.sign(&self.0)
    }
}

/// What a certificate states of the one it is issued to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder<'a> {
    /// The account, `<provider>:<account number>`.
    pub key_id: &'a str,
    /// The reviewer name, the certificate's one principal.
    pub reviewer: &'a str,
    /// The display name.
    pub display_name: &'a str,
    /// The UTC day the login was confirmed, `YYYY-MM-DD`.
    pub logged_in: &'a str,
}

/// The private key is left out.
impl std::fmt::Debug for IssuerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("IssuerKey")
            .field(&self.0.fingerprint(ssh_key::HashAlg::Sha256))
            .finish()
    }
}

/// One of the two places the Worker holds an issuer key in: the secret
/// `ISSUER_KEY_A` or `ISSUER_KEY_B`. The secret `ISSUER_KEY_SLOT` names the
/// slot of the current key, the one certificates are signed with; the other
/// slot holds the next key, if there is one, made ahead so that a release
/// of inka can trust it before the issuer signs with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Slot {
    A,
    B,
}

impl Slot {
    /// The slot `text` names: `a` or `b`, in either case, with whitespace
    /// around it passed over.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "a" | "A" => Some(Slot::A),
            "b" | "B" => Some(Slot::B),
            _ => None,
        }
    }

    /// The other slot.
    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }

    /// The name of the secret that holds the key of this slot.
    #[must_use]
    pub fn secret(self) -> &'static str {
        match self {
            Slot::A => "ISSUER_KEY_A",
            Slot::B => "ISSUER_KEY_B",
        }
    }
}

/// The issuer keys the Worker holds: the current one, which signs, and the
/// next one, which does not sign until it is promoted.
#[derive(Debug, Clone)]
pub struct IssuerKeys {
    slot: Slot,
    current: IssuerKey,
    next: Option<IssuerKey>,
}

impl IssuerKeys {
    /// The keys with `current` in `slot` and `next`, if any, in the other.
    #[must_use]
    pub fn new(slot: Slot, current: IssuerKey, next: Option<IssuerKey>) -> Self {
        Self {
            slot,
            current,
            next,
        }
    }

    /// The slot of the current key.
    #[must_use]
    pub fn slot(&self) -> Slot {
        self.slot
    }

    /// The key certificates are signed with.
    #[must_use]
    pub fn current(&self) -> &IssuerKey {
        &self.current
    }

    /// The key made ahead, which signs nothing yet.
    #[must_use]
    pub fn next(&self) -> Option<&IssuerKey> {
        self.next.as_ref()
    }
}

/// `certificate` as one OpenSSH line without a comment
/// (`ssh-ed25519-cert-v01@openssh.com AAAA…`): the form a record's `cert`
/// stores.
///
/// # Errors
///
/// Returns the error of ssh-key when the certificate does not encode.
pub fn line(certificate: &Certificate) -> Result<String, ssh_key::Error> {
    let mut certificate = certificate.clone();
    certificate.set_comment("");
    certificate.to_openssh()
}

/// The hash of a certificate as the log holds it: SHA-256 of the binary
/// certificate — the bytes the base64 of its OpenSSH line decodes to, the
/// comment apart — in lowercase hexadecimal.
///
/// It is `None` when `line` is not `<algorithm> <base64>`, with an optional
/// comment after.
#[must_use]
pub fn hash(line: &str) -> Option<String> {
    let mut fields = line.split_ascii_whitespace();
    let _algorithm = fields.next()?;
    let blob = Base64::decode_vec(fields.next()?).ok()?;
    Some(hex::encode(&Sha256::digest(&blob)))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};
    use ssh_key::certificate::CertType;
    use ssh_key::encoding::Encode;
    use ssh_key::encoding::base64::{Base64, Encoding};

    use super::{Holder, IssuerKey, IssuerKeyError, PKCS8_ED25519_PREFIX, PKCS8_LABEL, hash, line};
    use crate::{
        BACKDATE_SECONDS, DISPLAY_NAME_EXTENSION, LOGGED_IN_EXTENSION, VALIDITY_SECONDS, hex,
    };

    fn holder(display_name: &str) -> Holder<'_> {
        Holder {
            key_id: "github:42",
            reviewer: "iwata",
            display_name,
            logged_in: "1970-01-01",
        }
    }

    /// The PEM `openssl genpkey -algorithm ed25519` would write for `seed`,
    /// made here so that no key is kept in the repository.
    fn pem(seed: [u8; 32]) -> String {
        let mut der = PKCS8_ED25519_PREFIX.to_vec();
        der.extend_from_slice(&seed);
        format!(
            "-----BEGIN {PKCS8_LABEL}-----\n{}\n-----END {PKCS8_LABEL}-----\n",
            Base64::encode_string(&der)
        )
    }

    #[test]
    fn reads_the_key_openssl_writes() {
        let key = IssuerKey::from_secret(&pem([3; 32])).expect("a key");
        assert_eq!(key.public_key(), IssuerKey::from_seed([3; 32]).public_key());
        assert!(key.public_key_line().starts_with("ssh-ed25519 AAAA"));
        assert_eq!(key.public_key_line().split(' ').count(), 2, "no comment");
    }

    #[test]
    fn refuses_what_is_not_an_ed25519_pkcs8_key() {
        assert_eq!(
            IssuerKey::from_secret("").map(|_| ()),
            Err(IssuerKeyError::NotPem)
        );
        let unended = pem([3; 32]).replace("-----END", "");
        assert_eq!(
            IssuerKey::from_secret(&unended).map(|_| ()),
            Err(IssuerKeyError::NotPem)
        );
        let short = format!("-----BEGIN {PKCS8_LABEL}-----\nAAAA\n-----END {PKCS8_LABEL}-----\n");
        assert_eq!(
            IssuerKey::from_secret(&short).map(|_| ()),
            Err(IssuerKeyError::NotEd25519)
        );
        let garbled = format!("-----BEGIN {PKCS8_LABEL}-----\n!!!!\n-----END {PKCS8_LABEL}-----\n");
        assert_eq!(
            IssuerKey::from_secret(&garbled).map(|_| ()),
            Err(IssuerKeyError::NotBase64)
        );
    }

    #[test]
    fn issues_the_certificate_inka_reads() {
        let issuer = IssuerKey::from_seed([3; 32]);
        let device = IssuerKey::from_seed([4; 32]);
        let certificate = issuer
            .issue(device.public_key(), &holder("Iwata Taro"), 1_000, [9; 32])
            .expect("a certificate");
        assert_eq!(certificate.cert_type(), CertType::User);
        assert_eq!(certificate.key_id(), "github:42");
        assert_eq!(certificate.valid_principals(), ["iwata"]);
        assert_eq!(certificate.valid_after(), 1_000 - BACKDATE_SECONDS);
        assert_eq!(certificate.valid_before(), 1_000 + VALIDITY_SECONDS);
        assert!(certificate.critical_options().is_empty());
        assert_eq!(certificate.extensions().len(), 2);
        assert_eq!(
            certificate
                .extensions()
                .get(DISPLAY_NAME_EXTENSION)
                .map(String::as_str),
            Some("Iwata Taro")
        );
        assert_eq!(
            certificate
                .extensions()
                .get(LOGGED_IN_EXTENSION)
                .map(String::as_str),
            Some("1970-01-01")
        );
        assert_eq!(certificate.public_key(), device.public_key().key_data());
        let fingerprint = issuer.public_key().fingerprint(ssh_key::HashAlg::Sha256);
        certificate
            .validate_at(1_000, [&fingerprint])
            .expect("the certificate verifies under the issuer key");
    }

    #[test]
    fn the_hash_is_of_the_binary_certificate() {
        let issuer = IssuerKey::from_seed([3; 32]);
        let device = IssuerKey::from_seed([4; 32]);
        let certificate = issuer
            .issue(device.public_key(), &holder("Iwata"), 0, [9; 32])
            .expect("a certificate");
        let line = line(&certificate).expect("a line");
        assert_eq!(line.split(' ').count(), 2, "no comment");
        let blob = certificate.encode_vec().expect("the certificate encodes");
        assert_eq!(hash(&line), Some(hex::encode(&Sha256::digest(&blob))));
        assert_eq!(hash(&format!("{line} a comment")), hash(&line));
        assert_eq!(hash("ssh-ed25519-cert-v01@openssh.com"), None);
        assert_eq!(hash("ssh-ed25519-cert-v01@openssh.com !!!"), None);
    }
}

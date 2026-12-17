//! The body of `POST /certificate`, and what is checked in it before a
//! certificate is issued.

use serde::Deserialize;
use ssh_key::encoding::base64::{Base64, Encoding};
use ssh_key::encoding::{Decode, Decoder};
use ssh_key::{Algorithm, PublicKey, SshSig};

use crate::challenge::Challenge;
use crate::provider::{Account, Login, Provider};
use crate::{Error, MAX_BODY_BYTES, REQUEST_NAMESPACE};

/// The longest display name, in characters.
pub const MAX_DISPLAY_NAME_CHARS: usize = 100;

/// The body of `POST /certificate`.
///
/// ```json
/// {
///   "public_key": "ssh-ed25519 AAAA…",
///   "challenge": "<the value of POST /challenge>",
///   "signature": "<sshsig blob in base64>",
///   "login": {"provider": "github", "access_token": "…"},
///   "display_name": "Iwata Taro"
/// }
/// ```
///
/// `display_name` may be left out.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertificateRequest {
    /// The device's public key, an OpenSSH public-key line; a comment is
    /// passed over.
    pub public_key: String,
    /// A challenge from `POST /challenge`.
    pub challenge: String,
    /// The sshsig the device key made over the challenge's characters, under
    /// the namespace [`REQUEST_NAMESPACE`]: the binary blob in base64, as a
    /// record's `sig` holds one.
    pub signature: String,
    /// The login the certificate is asked for with.
    pub login: Login,
    /// The display name the user chose; the profile name, or else the
    /// reviewer name, when it is left out.
    #[serde(default)]
    pub display_name: Option<String>,
}

impl CertificateRequest {
    /// The request in `body`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooLarge`] for a body over [`MAX_BODY_BYTES`] and
    /// [`Error::BadRequest`] when it is not such JSON. The message says
    /// where the JSON is wrong, but quotes nothing of it.
    pub fn parse(body: &[u8]) -> Result<Self, Error> {
        parse_json(body, "a certificate request")
    }
}

/// The JSON of `body`, a request of the kind `what` names.
///
/// # Errors
///
/// Returns [`Error::TooLarge`] for a body over [`MAX_BODY_BYTES`] and
/// [`Error::BadRequest`] when it is not such JSON. The message says where
/// the JSON is wrong, but quotes nothing of it.
pub fn parse_json<T: serde::de::DeserializeOwned>(body: &[u8], what: &str) -> Result<T, Error> {
    if body.len() > MAX_BODY_BYTES {
        return Err(Error::TooLarge);
    }
    serde_json::from_slice(body).map_err(|error| {
        Error::BadRequest(format!(
            "the body is not {what}: a JSON {} error at line {}, column {}",
            match error.classify() {
                serde_json::error::Category::Io => "read",
                serde_json::error::Category::Syntax => "syntax",
                serde_json::error::Category::Data => "field",
                serde_json::error::Category::Eof => "truncation",
            },
            error.line(),
            error.column()
        ))
    })
}

/// The device key `line` names: an ed25519 key, as inka signs records with.
///
/// # Errors
///
/// Returns [`Error::BadRequest`] when `line` is not an OpenSSH ed25519
/// public key.
pub fn device_key(line: &str) -> Result<PublicKey, Error> {
    let key = PublicKey::from_openssh(line.trim()).map_err(|_| {
        Error::BadRequest("`public_key` is not an OpenSSH public-key line".to_owned())
    })?;
    if key.algorithm() != Algorithm::Ed25519 {
        return Err(Error::BadRequest(
            "`public_key` is not an ed25519 key; inka signs with ed25519 keys".to_owned(),
        ));
    }
    Ok(PublicKey::new(key.key_data().clone(), ""))
}

/// Checks that `signature` is an sshsig by `device` over `challenge`, under
/// [`REQUEST_NAMESPACE`].
///
/// # Errors
///
/// Returns [`Error::Signature`] naming what does not hold.
pub fn check_proof(
    device: &PublicKey,
    challenge: &Challenge,
    signature: &str,
) -> Result<(), Error> {
    check_signature(device, challenge, signature, REQUEST_NAMESPACE)
}

/// Checks that `signature` is an sshsig by `device` over `challenge`, under
/// `namespace`.
///
/// # Errors
///
/// Returns [`Error::Signature`] naming what does not hold.
pub fn check_signature(
    device: &PublicKey,
    challenge: &Challenge,
    signature: &str,
    namespace: &str,
) -> Result<(), Error> {
    let unreadable = || Error::Signature("`signature` is not an sshsig blob in base64".to_owned());
    let bytes = Base64::decode_vec(signature.trim()).map_err(|_| unreadable())?;
    let mut decoder = Decoder::from_bytes(&bytes).map_err(|_| unreadable())?;
    let sig = SshSig::decode(&mut decoder).map_err(|_| unreadable())?;
    decoder.finish(()).map_err(|_| unreadable())?;
    if sig.namespace() != namespace {
        return Err(Error::Signature(format!(
            "`signature` is not made under the namespace `{namespace}`"
        )));
    }
    if sig.public_key() != device.key_data() {
        return Err(Error::Signature(
            "`signature` is made by another key than the device key".to_owned(),
        ));
    }
    device
        .verify(namespace, challenge.as_str().as_bytes(), &sig)
        .map_err(|_| Error::Signature("`signature` does not match the challenge".to_owned()))
}

/// Checks that the account name can be the reviewer name of a signed record
/// in inka.
///
/// - A GitHub login: ASCII letters, digits and `-`, up to 39, that is not a
///   device name of Windows (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`,
///   `LPT0`–`LPT9`, in any case), which inka refuses as a reviewer name.
/// - A Google email address: one `@`, up to [`MAX_EMAIL_BYTES`] characters, of what inka
///   takes in a reviewer name — ASCII letters, digits, `.`, `_`, `-`, `+` and
///   `@` — not starting or ending with `.`, and whose part before the first
///   `.` is not a device name of Windows. An address with any other
///   character, as some may have, is refused rather than changed.
///
/// # Errors
///
/// Returns [`Error::ReviewerName`] saying why it cannot.
pub fn reviewer_name(account: &Account) -> Result<(), Error> {
    match account.provider {
        Provider::GitHub => github_login(&account.name),
        Provider::Google => email_address(&account.name),
    }
}

/// Whether `name`, up to its first `.`, is a device name of Windows.
fn is_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// The longest Google email address the issuer certifies, in bytes. The
/// reviewer's records are kept in `records/<name>.jsonl`, and a file name is
/// at most 255 bytes on the file systems inka runs on; the staging files
/// inka writes beside it have short names of their own. An address may be
/// up to 254 bytes, so the few longer than this are refused.
pub const MAX_EMAIL_BYTES: usize = 255 - ".jsonl".len();

fn email_address(name: &str) -> Result<(), Error> {
    let refuse = |why: &str| Err(Error::ReviewerName(why.to_owned()));
    if name.is_empty() || name.len() > MAX_EMAIL_BYTES {
        return refuse(&format!(
            "the email address is not 1 to {MAX_EMAIL_BYTES} characters long, so that the file \
             of its records, `<address>.jsonl`, has a name a file system takes"
        ));
    }
    if !name.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+' | b'@')
    }) {
        return refuse(
            "the email address has a character other than ASCII letters, digits, `.`, `_`, `-`, \
             `+` and `@`",
        );
    }
    let mut parts = name.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return refuse("it is not an email address with one `@`");
    };
    if local.is_empty() || domain.is_empty() {
        return refuse("it is not an email address with one `@`");
    }
    if name.starts_with('.') || name.ends_with('.') {
        return refuse("the email address starts or ends with `.`");
    }
    if is_windows_device(name) {
        return refuse("the email address starts with a device name of Windows");
    }
    Ok(())
}

fn github_login(name: &str) -> Result<(), Error> {
    if name.is_empty() || name.len() > 39 {
        return Err(Error::ReviewerName(
            "it is not 1 to 39 characters long".to_owned(),
        ));
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::ReviewerName(
            "it has a character other than ASCII letters, digits and `-`".to_owned(),
        ));
    }
    // A login has no `.`, so the whole of it is held to the device names.
    if is_windows_device(name) {
        return Err(Error::ReviewerName(
            "it is a device name of Windows".to_owned(),
        ));
    }
    Ok(())
}

/// The display name of the certificate: `given`, or else the account's
/// profile name, or else its name. Whitespace around a name is dropped.
///
/// A display name is 1 to [`MAX_DISPLAY_NAME_CHARS`] characters with no
/// control character. A profile name that is not one is passed over for the
/// account's name.
///
/// # Errors
///
/// Returns [`Error::BadRequest`] when `given` is not a display name.
pub fn display_name(given: Option<&str>, account: &Account) -> Result<String, Error> {
    if let Some(given) = given {
        return usable(given).map(str::to_owned).ok_or_else(|| {
            Error::BadRequest(format!(
                "`display_name` is not 1 to {MAX_DISPLAY_NAME_CHARS} characters without a \
                 control character"
            ))
        });
    }
    Ok(account
        .profile_name
        .as_deref()
        .and_then(usable)
        .unwrap_or(&account.name)
        .to_owned())
}

fn usable(name: &str) -> Option<&str> {
    let name = name.trim();
    let count = name.chars().count();
    ((1..=MAX_DISPLAY_NAME_CHARS).contains(&count) && !name.chars().any(char::is_control))
        .then_some(name)
}

#[cfg(test)]
mod tests {
    use ssh_key::HashAlg;
    use ssh_key::encoding::Encode;
    use ssh_key::encoding::base64::{Base64, Encoding};

    use super::{CertificateRequest, check_proof, device_key, display_name, reviewer_name};
    use crate::challenge::Challenge;
    use crate::provider::{Account, Provider};
    use crate::{Error, IssuerKey, REQUEST_NAMESPACE};

    fn account(name: &str, profile_name: Option<&str>) -> Account {
        Account {
            provider: Provider::GitHub,
            id: "42".to_owned(),
            name: name.to_owned(),
            profile_name: profile_name.map(str::to_owned),
        }
    }

    fn sign(seed: u8, namespace: &str, message: &str) -> String {
        let key =
            ssh_key::PrivateKey::from(ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]));
        let sig = key
            .sign(namespace, HashAlg::Sha512, message.as_bytes())
            .expect("a signature");
        Base64::encode_string(&sig.encode_vec().expect("a blob"))
    }

    #[test]
    fn a_request_reads_and_says_nothing_of_its_token() {
        let body = br#"{"public_key":"k","challenge":"c","signature":"s",
            "login":{"provider":"github","access_token":"gho_secret"}}"#;
        let request = CertificateRequest::parse(body).expect("a request");
        assert_eq!(request.display_name, None);
        assert!(!format!("{request:?}").contains("gho_secret"));
    }

    #[test]
    fn a_bad_body_is_refused_without_quoting_it() {
        for body in [
            &br#"{"public_key":"k","challenge":"c","signature":"s","login":"gho_secret"}"#[..],
            br#"{"public_key":"k","challenge":"c","signature":"s",
                "login":{"provider":"gho_secret","access_token":"t"}}"#,
            br#"{"public_key":"k","challenge":"c","signature":"s",
                "login":{"provider":"github","access_token":"t"},"gho_secret":1}"#,
            b"gho_secret",
        ] {
            let error = CertificateRequest::parse(body).expect_err("refused");
            assert_eq!(error.status(), 400);
            assert!(!error.body().contains("gho_secret"), "{}", error.body());
        }
        assert_eq!(
            CertificateRequest::parse(&vec![b' '; crate::MAX_BODY_BYTES + 1]).map(|_| ()),
            Err(Error::TooLarge)
        );
    }

    #[test]
    fn a_device_key_is_ed25519() {
        let key = IssuerKey::from_seed([1; 32]);
        let line = key.public_key_line();
        assert_eq!(
            device_key(&format!("{line} me@host")).expect("a key"),
            *key.public_key()
        );
        assert!(device_key("ssh-ed25519").is_err());
        let p256 = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBBM9M0vaMKB\
                    Z5N7e3I+90YrVo+ILoEEx1luRxI1agOeYZ1Xo0b3s3U9QsM7tscBG+dEnJDxvsuPry9iym5z+HtU=";
        assert!(device_key(p256).is_err());
    }

    #[test]
    fn the_proof_is_a_signature_by_the_device_over_the_challenge() {
        let device = device_key(&IssuerKey::from_seed([1; 32]).public_key_line()).expect("a key");
        let challenge = Challenge::new([5; 32]);
        let good = sign(1, REQUEST_NAMESPACE, challenge.as_str());
        assert_eq!(check_proof(&device, &challenge, &good), Ok(()));

        let other = Challenge::new([6; 32]);
        for (signature, said) in [
            (sign(1, REQUEST_NAMESPACE, other.as_str()), "does not match"),
            (
                sign(1, "record@inka-project.org", challenge.as_str()),
                "namespace",
            ),
            (
                sign(2, REQUEST_NAMESPACE, challenge.as_str()),
                "another key",
            ),
            ("!!!".to_owned(), "not an sshsig"),
            (Base64::encode_string(b"short"), "not an sshsig"),
        ] {
            match check_proof(&device, &challenge, &signature) {
                Err(Error::Signature(message)) => assert!(message.contains(said), "{message}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_reviewer_name_is_a_login_inka_takes() {
        assert_eq!(reviewer_name(&account("iwata-taro", None)), Ok(()));
        assert_eq!(reviewer_name(&account("Com10", None)), Ok(()));
        for name in ["", "a.b", "con", "Nul", "COM1", "lpt9", &"a".repeat(40)] {
            assert!(reviewer_name(&account(name, None)).is_err(), "{name}");
        }
    }

    #[test]
    fn a_google_reviewer_name_is_an_email_address_inka_takes() {
        let google = |name: &str| Account {
            provider: Provider::Google,
            id: "1234567890".to_owned(),
            name: name.to_owned(),
            profile_name: None,
        };
        for name in ["iwata.taro@example.com", "a+b_c-d@ex.co.jp", "Con1@x.org"] {
            assert_eq!(reviewer_name(&google(name)), Ok(()), "{name}");
        }
        for name in [
            "",
            "iwata",
            "a@b@c",
            "@example.com",
            "iwata@",
            "i wata@example.com",
            "iwata'@example.com",
            "岩田@example.com",
            ".iwata@example.com",
            "iwata@example.com.",
            "nul.x@example.com",
            &format!("{}@example.com", "a".repeat(250)),
        ] {
            assert!(reviewer_name(&google(name)).is_err(), "{name}");
        }
    }

    #[test]
    fn the_display_name_is_the_given_one_or_the_profile_name_or_the_login() {
        assert_eq!(
            display_name(Some(" Taro "), &account("iwata", Some("Iwata Taro"))),
            Ok("Taro".to_owned())
        );
        assert_eq!(
            display_name(None, &account("iwata", Some("Iwata Taro"))),
            Ok("Iwata Taro".to_owned())
        );
        assert_eq!(
            display_name(None, &account("iwata", None)),
            Ok("iwata".to_owned())
        );
        assert_eq!(
            display_name(None, &account("iwata", Some(" "))),
            Ok("iwata".to_owned())
        );
        assert_eq!(
            display_name(None, &account("iwata", Some("a\u{1b}[31m"))),
            Ok("iwata".to_owned())
        );
        assert!(display_name(Some(""), &account("iwata", None)).is_err());
        assert!(display_name(Some("a\nb"), &account("iwata", None)).is_err());
        assert!(display_name(Some(&"x".repeat(101)), &account("iwata", None)).is_err());
        assert_eq!(
            display_name(Some(&"字".repeat(100)), &account("iwata", None)),
            Ok("字".repeat(100))
        );
    }
}

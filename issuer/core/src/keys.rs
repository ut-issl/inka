//! The keys of an account, and stopping one: the bodies and the answers of
//! `POST /keys` and `POST /stop`.
//!
//! The owner of a lost or stolen device logs in to the provider, as for a
//! certificate, and the issuer lists the keys certified for that account, or
//! stops one of them. Nothing but the login is asked: the device that holds
//! the key may be the one that was lost.

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::log::LogRow;
use crate::provider::Login;
use crate::request::parse_json;
use crate::route::is_fingerprint;

/// The most keys `POST /keys` lists: those of the first certificates. An
/// entry of the answer is under 200 bytes, so the answer stays under the
/// 256 KiB inka reads of it (`MAX_KEYS_ANSWER_BYTES` in
/// `crate/inka-cli/src/auth.rs`); the two change together.
pub const MAX_KEYS_LISTED: u32 = 1000;

/// The body of `POST /keys`.
///
/// ```json
/// {"login": {"provider": "github", "access_token": "…"}}
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeysRequest {
    /// The login of the account whose keys are listed.
    pub login: Login,
}

impl KeysRequest {
    /// The request in `body`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooLarge`] for a body over [`crate::MAX_BODY_BYTES`]
    /// and [`Error::BadRequest`] when it is not such JSON.
    pub fn parse(body: &[u8]) -> Result<Self, Error> {
        parse_json(body, "a request for the keys of an account")
    }
}

/// The body of `POST /stop`.
///
/// ```json
/// {
///   "login": {"provider": "github", "access_token": "…"},
///   "key_fingerprint": "SHA256:…"
/// }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopRequest {
    /// The login of the account the key was certified for.
    pub login: Login,
    /// The SHA-256 fingerprint of the key to stop, `SHA256:<base64>`.
    pub key_fingerprint: String,
}

impl StopRequest {
    /// The request in `body`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooLarge`] for a body over [`crate::MAX_BODY_BYTES`]
    /// and [`Error::BadRequest`] when it is not such JSON or the fingerprint
    /// is not one.
    pub fn parse(body: &[u8]) -> Result<Self, Error> {
        let request: Self = parse_json(body, "a request to stop a key")?;
        if !is_fingerprint(&request.key_fingerprint) {
            return Err(Error::BadRequest(
                "`key_fingerprint` is `SHA256:` and 43 characters of base64".to_owned(),
            ));
        }
        Ok(request)
    }
}

/// A key certified for the account, as `POST /keys` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertifiedKey {
    /// The SHA-256 fingerprint of the key, `SHA256:<base64>`.
    pub key_fingerprint: String,
    /// The UTC day of the first certificate issued to the key, `YYYY-MM-DD`.
    pub first_certified: String,
    /// The UTC day of the last certificate issued to the key.
    pub last_certified: String,
    /// The UTC day the key was stopped, or `null` when it was not.
    pub stopped: Option<String>,
}

/// The answer to `POST /keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeysResponse {
    /// The keys certified for the account, in the order of their first
    /// certificate.
    pub keys: Vec<CertifiedKey>,
}

/// The answer to `POST /stop`: the row of the log that stopped the key,
/// written now or before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopResponse {
    /// The row of the stop.
    pub row: LogRow,
}

#[cfg(test)]
mod tests {
    use super::StopRequest;
    use crate::Error;

    const FINGERPRINT: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

    #[test]
    fn a_stop_names_a_fingerprint() {
        let body = |fingerprint: &str| {
            serde_json::json!({
                "login": {"provider": "github", "access_token": "gho_x"},
                "key_fingerprint": fingerprint,
            })
            .to_string()
        };
        assert!(StopRequest::parse(body(FINGERPRINT).as_bytes()).is_ok());
        for refused in ["", "SHA256:short", "MD5:00"] {
            assert!(
                matches!(
                    StopRequest::parse(body(refused).as_bytes()),
                    Err(Error::BadRequest(_))
                ),
                "{refused}"
            );
        }
    }
}

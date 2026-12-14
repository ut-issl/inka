//! The keys of an account, and stopping one: the bodies and the answers of
//! `POST /keys` and `POST /stop`.
//!
//! The owner of a lost or stolen device logs in to the provider, as for a
//! certificate, and the issuer lists the keys certified for that account, or
//! stops one of them. Nothing but the login is asked: the device that holds
//! the key may be the one that was lost.

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::log::{Kind, LogRow};
use crate::provider::Login;
use crate::request::parse_json;
use crate::route::is_fingerprint;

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

impl CertifiedKey {
    /// The key of the fingerprint `fingerprint`, from its `rows` in the log,
    /// in order. `None` when they hold no certificate.
    #[must_use]
    pub fn from_rows(fingerprint: &str, rows: &[LogRow]) -> Option<Self> {
        let mut certified = rows.iter().filter(|row| row.kind == Kind::Certificate);
        let first = certified.next()?;
        let last = certified.next_back().unwrap_or(first);
        Some(Self {
            key_fingerprint: fingerprint.to_owned(),
            first_certified: first.date.clone(),
            last_certified: last.date.clone(),
            stopped: rows
                .iter()
                .find(|row| row.kind == Kind::Stop)
                .map(|row| row.date.clone()),
        })
    }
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
    use super::{CertifiedKey, StopRequest};
    use crate::Error;
    use crate::log::LogRow;

    const FINGERPRINT: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

    #[test]
    fn a_key_is_read_from_its_rows() {
        let day = 86_400;
        let first = LogRow::next(None, "a".repeat(64), FINGERPRINT.to_owned(), 0);
        let second = LogRow::next(Some(&first), "b".repeat(64), FINGERPRINT.to_owned(), day);
        let stop = LogRow::stop(Some(&second), FINGERPRINT.to_owned(), 3 * day);
        assert_eq!(
            CertifiedKey::from_rows(FINGERPRINT, &[first.clone(), second.clone(), stop]),
            Some(CertifiedKey {
                key_fingerprint: FINGERPRINT.to_owned(),
                first_certified: "1970-01-01".to_owned(),
                last_certified: "1970-01-02".to_owned(),
                stopped: Some("1970-01-04".to_owned()),
            })
        );
        assert_eq!(
            CertifiedKey::from_rows(FINGERPRINT, &[first]).map(|key| key.last_certified),
            Some("1970-01-01".to_owned())
        );
        assert_eq!(CertifiedKey::from_rows(FINGERPRINT, &[]), None);
    }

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

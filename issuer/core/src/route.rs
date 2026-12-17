//! The routes of the issuer, read from a method, a path and a query.

use crate::{Error, hex};

/// The rows `GET /log` gives when `limit` is left out.
pub const DEFAULT_LOG_LIMIT: u32 = 100;

/// The most rows `GET /log` gives at once.
pub const MAX_LOG_LIMIT: u32 = 500;

/// What a request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// `POST /challenge`.
    Challenge,
    /// `POST /certificate`.
    Certificate,
    /// `POST /renew`.
    Renewal,
    /// `POST /keys`: the keys certified for the account that logs in.
    Keys,
    /// `POST /stop`: stop a key certified for the account that logs in.
    Stop,
    /// `POST /google/device`: start a device flow of inka's Google client.
    GoogleDevice,
    /// `POST /google/token`: the access token of a Google device flow, once
    /// the user has entered the code.
    GoogleToken,
    /// `POST /github/web/token`: the tokens of a user of the review app, for
    /// the code GitHub redirected the application opened directly with.
    GitHubWebToken,
    /// `POST /github/web/refresh`: new tokens of a user of the review app,
    /// for a refresh token.
    GitHubWebRefresh,
    /// `GET /log?after=<seq>&limit=<n>`: up to `limit` rows after `after`.
    Log { after: u64, limit: u32 },
    /// `GET /log/certificate/<hash>`.
    LogCertificate(String),
    /// `GET /log/key/<fingerprint>`, the fingerprint percent-encoded or
    /// not.
    LogKey(String),
    /// `GET /issuer-key`: the issuer's public key now in use.
    IssuerKey,
}

impl Route {
    /// The route of `method` on `path` with `query` (without the `?`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotFound`] for a path that is no route,
    /// [`Error::MethodNotAllowed`] for a method the path does not take, and
    /// [`Error::BadRequest`] for a hash, fingerprint or query that is not
    /// one.
    pub fn parse(method: &str, path: &str, query: &str) -> Result<Self, Error> {
        let (expected, route) = if path == "/challenge" {
            ("POST", Route::Challenge)
        } else if path == "/certificate" {
            ("POST", Route::Certificate)
        } else if path == "/renew" {
            ("POST", Route::Renewal)
        } else if path == "/keys" {
            ("POST", Route::Keys)
        } else if path == "/stop" {
            ("POST", Route::Stop)
        } else if path == "/google/device" {
            ("POST", Route::GoogleDevice)
        } else if path == "/google/token" {
            ("POST", Route::GoogleToken)
        } else if path == "/github/web/token" {
            ("POST", Route::GitHubWebToken)
        } else if path == "/github/web/refresh" {
            ("POST", Route::GitHubWebRefresh)
        } else if path == "/issuer-key" {
            ("GET", Route::IssuerKey)
        } else if path == "/log" {
            let (after, limit) = log_query(query)?;
            ("GET", Route::Log { after, limit })
        } else if let Some(hash) = path.strip_prefix("/log/certificate/") {
            if !hex::is_lower_hex(hash, 32) {
                return Err(Error::BadRequest(
                    "a certificate hash is SHA-256 in 64 lowercase hexadecimal digits".to_owned(),
                ));
            }
            ("GET", Route::LogCertificate(hash.to_owned()))
        } else if let Some(fingerprint) = path.strip_prefix("/log/key/") {
            // A fingerprint's base64 holds `/` and `+`, which a client may
            // or may not percent-encode: the rest of the path is the
            // fingerprint either way.
            let fingerprint = percent_decode(fingerprint)
                .filter(|fingerprint| is_fingerprint(fingerprint))
                .ok_or_else(|| {
                    Error::BadRequest(
                        "a key fingerprint is `SHA256:` and 43 characters of base64".to_owned(),
                    )
                })?;
            ("GET", Route::LogKey(fingerprint))
        } else {
            return Err(Error::NotFound);
        };
        if method == expected {
            Ok(route)
        } else {
            Err(Error::MethodNotAllowed)
        }
    }
}

/// `after` and `limit` of the query of `GET /log`.
fn log_query(query: &str) -> Result<(u64, u32), Error> {
    let mut after = 0;
    let mut limit = DEFAULT_LOG_LIMIT;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        match name {
            "after" => {
                after = value
                    .parse()
                    .map_err(|_| Error::BadRequest("`after` is a sequence number".to_owned()))?;
            }
            "limit" => {
                limit = value
                    .parse()
                    .ok()
                    .filter(|limit| (1..=MAX_LOG_LIMIT).contains(limit))
                    .ok_or_else(|| {
                        Error::BadRequest(format!("`limit` is a number from 1 to {MAX_LOG_LIMIT}"))
                    })?;
            }
            _ => {
                return Err(Error::BadRequest(
                    "the query of `/log` takes `after` and `limit`".to_owned(),
                ));
            }
        }
    }
    Ok((after, limit))
}

/// Whether `text` is an OpenSSH SHA-256 fingerprint: `SHA256:` and the
/// digest in base64 without padding.
#[must_use]
pub fn is_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:").is_some_and(|digest| {
        digest.len() == 43
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
    })
}

/// `text` with its `%XX` escapes decoded, when they are escapes and the
/// result is UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            let digits = tail.get(..2)?;
            let digits = std::str::from_utf8(digits).ok()?;
            bytes.push(u8::from_str_radix(digits, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_LOG_LIMIT, Route};
    use crate::Error;

    const FINGERPRINT: &str = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";

    #[test]
    fn reads_the_routes() {
        assert_eq!(Route::parse("POST", "/challenge", ""), Ok(Route::Challenge));
        assert_eq!(
            Route::parse("POST", "/certificate", ""),
            Ok(Route::Certificate)
        );
        assert_eq!(Route::parse("POST", "/renew", ""), Ok(Route::Renewal));
        assert_eq!(Route::parse("POST", "/keys", ""), Ok(Route::Keys));
        assert_eq!(Route::parse("POST", "/stop", ""), Ok(Route::Stop));
        assert_eq!(
            Route::parse("POST", "/google/device", ""),
            Ok(Route::GoogleDevice)
        );
        assert_eq!(
            Route::parse("POST", "/google/token", ""),
            Ok(Route::GoogleToken)
        );
        assert_eq!(
            Route::parse("GET", "/google/token", ""),
            Err(Error::MethodNotAllowed)
        );
        assert_eq!(
            Route::parse("POST", "/github/web/token", ""),
            Ok(Route::GitHubWebToken)
        );
        assert_eq!(
            Route::parse("POST", "/github/web/refresh", ""),
            Ok(Route::GitHubWebRefresh)
        );
        assert_eq!(
            Route::parse("GET", "/github/web/refresh", ""),
            Err(Error::MethodNotAllowed)
        );
        assert_eq!(
            Route::parse("GET", "/stop", ""),
            Err(Error::MethodNotAllowed)
        );
        assert_eq!(
            Route::parse("GET", "/renew", ""),
            Err(Error::MethodNotAllowed)
        );
        assert_eq!(Route::parse("GET", "/issuer-key", ""), Ok(Route::IssuerKey));
        assert_eq!(
            Route::parse("GET", "/log", ""),
            Ok(Route::Log {
                after: 0,
                limit: DEFAULT_LOG_LIMIT
            })
        );
        assert_eq!(
            Route::parse("GET", "/log", "after=7&limit=20"),
            Ok(Route::Log {
                after: 7,
                limit: 20
            })
        );
        let hash = "ab".repeat(32);
        assert_eq!(
            Route::parse("GET", &format!("/log/certificate/{hash}"), ""),
            Ok(Route::LogCertificate(hash))
        );
    }

    #[test]
    fn a_fingerprint_reads_encoded_or_not() {
        let fingerprint = "SHA256:ab/c+d0123456789012345678901234567890123456";
        assert_eq!(fingerprint.len(), 50);
        let encoded = fingerprint
            .replace(':', "%3A")
            .replace('/', "%2F")
            .replace('+', "%2B");
        for path in [fingerprint, &encoded] {
            assert_eq!(
                Route::parse("GET", &format!("/log/key/{path}"), ""),
                Ok(Route::LogKey(fingerprint.to_owned()))
            );
        }
        assert_eq!(
            Route::parse("GET", &format!("/log/key/{FINGERPRINT}"), ""),
            Ok(Route::LogKey(FINGERPRINT.to_owned()))
        );
    }

    #[test]
    fn refuses_what_is_no_route() {
        assert_eq!(Route::parse("GET", "/", ""), Err(Error::NotFound));
        assert_eq!(
            Route::parse("GET", "/challenge", ""),
            Err(Error::MethodNotAllowed)
        );
        assert_eq!(
            Route::parse("POST", "/log", ""),
            Err(Error::MethodNotAllowed)
        );
        for (path, query) in [
            ("/log", "limit=0"),
            ("/log", "limit=501"),
            ("/log", "after=-1"),
            ("/log", "page=2"),
            ("/log/certificate/AB", ""),
            ("/log/key/SHA256:short", ""),
            ("/log/key/MD5:00", ""),
            ("/log/key/%zz", ""),
        ] {
            assert!(
                matches!(Route::parse("GET", path, query), Err(Error::BadRequest(_))),
                "{path}?{query}"
            );
        }
    }
}

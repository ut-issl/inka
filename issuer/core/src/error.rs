//! Why the issuer refuses a request, and how it says so.
//!
//! A message names what was wrong with the request, never a value from it:
//! no token, key, login or name is echoed back.

use serde::Serialize;

/// Why a request gets no answer but an error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The body is not the JSON the route reads, or a field of it is not
    /// what it must be.
    #[error("{0}")]
    BadRequest(String),
    /// The challenge was never handed out, has been used, or has expired.
    #[error("the challenge is unknown, used or expired; ask for a new one")]
    Challenge,
    /// The signature over the challenge does not verify under the device
    /// key.
    #[error("{0}")]
    Signature(String),
    /// The certificate given to be renewed is not one the issuer renews: it
    /// does not read, is not of the form the issuer issues, does not verify
    /// under the current issuer key, has expired, or is not in the public
    /// log.
    #[error("{0}")]
    Certificate(String),
    /// The login the certificate was issued after is [`crate::LOGIN_DAYS`]
    /// days old or more, or the certificate does not say when it was.
    #[error(
        "the last login is {} days old or more, or the certificate does not say when it was; \
         log in again",
        crate::LOGIN_DAYS
    )]
    LoginExpired,
    /// The certified key was stopped by its owner.
    #[error("the key was stopped, and is certified no more")]
    KeyStopped,
    /// No key of the fingerprint asked for was certified for the account
    /// that logged in. Whether it was for another account is not said.
    #[error("no key of that fingerprint was certified for the account that logged in")]
    UnknownKey,
    /// The provider did not confirm a login with the token.
    #[error("the provider did not confirm a login with the access token")]
    LoginRefused,
    /// Google has not verified the email address of the account, which
    /// would be the reviewer name.
    #[error("Google has not verified the email address of the account")]
    EmailNotVerified,
    /// The user has not yet entered the code of a device flow.
    #[error("the login is not done yet; ask again after the interval")]
    LoginPending,
    /// A device flow was polled more often than the provider allows.
    #[error("the login is polled too often; ask less often")]
    SlowDown,
    /// The user refused the login of a device flow.
    #[error("the login was refused at the provider")]
    LoginDenied,
    /// The code of a device flow expired, or is not one the provider gave.
    #[error("the code of the login expired; start the login again")]
    LoginCodeExpired,
    /// What the issuer is not set up for: it names it.
    #[error("{0} is not set up on this issuer")]
    Unavailable(&'static str),
    /// The provider's account name cannot be a reviewer name in inka.
    #[error("the account name cannot be a reviewer name in inka: {0}")]
    ReviewerName(String),
    /// The provider could not be asked, or answered what the issuer cannot
    /// read.
    #[error("the provider could not confirm the login: {0}")]
    Provider(String),
    /// The issuer's own storage or settings failed. It names the step that
    /// failed, never what the step was given.
    #[error("the issuer failed to {0}; try again later")]
    Internal(&'static str),
    /// No such route.
    #[error("not found")]
    NotFound,
    /// The route exists, but not for this method.
    #[error("method not allowed")]
    MethodNotAllowed,
    /// Too many requests came from one address within the period of the
    /// rate limit.
    #[error("too many requests from this address; try again in a minute")]
    RateLimited,
    /// The body is larger than [`crate::MAX_BODY_BYTES`].
    #[error("the request body is larger than {} bytes", crate::MAX_BODY_BYTES)]
    TooLarge,
}

impl Error {
    /// The HTTP status of the error.
    #[must_use]
    pub fn status(&self) -> u16 {
        match self {
            Error::BadRequest(_)
            | Error::Challenge
            | Error::Signature(_)
            | Error::Certificate(_)
            | Error::LoginPending
            | Error::SlowDown
            | Error::LoginCodeExpired => 400,
            Error::LoginRefused => 401,
            Error::LoginExpired
            | Error::KeyStopped
            | Error::EmailNotVerified
            | Error::LoginDenied => 403,
            Error::NotFound | Error::UnknownKey => 404,
            Error::MethodNotAllowed => 405,
            Error::TooLarge => 413,
            Error::ReviewerName(_) => 422,
            Error::RateLimited => 429,
            Error::Internal(_) => 500,
            Error::Provider(_) => 502,
            Error::Unavailable(_) => 503,
        }
    }

    /// A short code a client can match on.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Error::BadRequest(_) => "bad_request",
            Error::Challenge => "challenge",
            Error::Signature(_) => "signature",
            Error::Certificate(_) => "certificate",
            Error::LoginExpired => "login_expired",
            Error::KeyStopped => "key_stopped",
            Error::UnknownKey => "unknown_key",
            Error::LoginRefused => "login_refused",
            Error::EmailNotVerified => "email_not_verified",
            // The codes of OAuth's device flow, as the provider says them.
            Error::LoginPending => "authorization_pending",
            Error::SlowDown => "slow_down",
            Error::LoginDenied => "access_denied",
            Error::LoginCodeExpired => "expired_token",
            Error::Unavailable(_) => "unavailable",
            Error::ReviewerName(_) => "reviewer_name",
            Error::Provider(_) => "provider",
            Error::Internal(_) => "internal",
            Error::NotFound => "not_found",
            Error::MethodNotAllowed => "method_not_allowed",
            Error::TooLarge => "too_large",
            Error::RateLimited => "rate_limited",
        }
    }

    /// The JSON body of the error: `{"error": <code>, "message": <text>}`.
    ///
    /// # Panics
    ///
    /// Never: two strings always serialize.
    #[must_use]
    pub fn body(&self) -> String {
        #[derive(Serialize)]
        struct Body<'a> {
            error: &'a str,
            message: String,
        }
        serde_json::to_string(&Body {
            error: self.code(),
            message: self.to_string(),
        })
        .expect("an error body serializes")
    }
}

//! The logic of the inka issuer, apart from Cloudflare.
//!
//! The issuer gives an OpenSSH user certificate to a device key once the
//! provider has confirmed the login (`docs/en/design/issuer.md`). This crate
//! holds all of it that does not need Cloudflare — checking a request,
//! building a certificate, the rows of the public log, the transformed
//! account numbers, the routes and their answers — so that it builds and is
//! tested natively. The Worker (`issuer/worker`) only joins it to D1, to
//! `fetch` and to the secrets: it implements [`Store`] and [`Http`].
//!
//! Nothing here writes a log line, and the only data handed to a [`Store`]
//! are the challenges, the log rows and the transformed account numbers.

pub mod account;
pub mod body;
pub mod certificate;
pub mod challenge;
pub mod cors;
pub mod error;
pub mod hex;
pub mod keys;
pub mod log;
pub mod provider;
pub mod renewal;
pub mod request;
pub mod route;
pub mod service;
pub mod store;

pub use account::AccountKey;
pub use body::{Chunks, Whole};
pub use certificate::{Holder, IssuerKey, IssuerKeys, Slot};
pub use error::Error;
pub use keys::{CertifiedKey, MAX_KEYS_LISTED};
pub use log::{Kind, LogRow};
pub use provider::{GitHubApp, GoogleApp, Http, HttpRequest, HttpResponse, WebApp};
pub use renewal::RenewalKeys;
pub use route::Route;
pub use service::{Clock, Context, Issuer, Limited, RateLimiter, Secrets};
pub use store::Store;

/// The sshsig namespace of the signature a device key makes over a
/// challenge, so that no signature the key made for another purpose — a
/// record, a git commit — can stand in for it.
pub const REQUEST_NAMESPACE: &str = "certificate-request@inka-project.org";

/// The sshsig namespace of the signature a device key makes over a
/// challenge to have its certificate renewed (`POST /renew`): apart from
/// [`REQUEST_NAMESPACE`], so that each proof is good for its own route only.
pub const RENEWAL_NAMESPACE: &str = "certificate-renewal@inka-project.org";

/// The certificate extension that holds the display name, as inka-core
/// reads it.
pub const DISPLAY_NAME_EXTENSION: &str = "display-name@inka-project.org";

/// The certificate extension that holds the UTC day the issuer confirmed
/// the login with the provider, as an RFC 3339 `full-date` (`YYYY-MM-DD`).
/// A renewal carries it over unchanged.
pub const LOGGED_IN_EXTENSION: &str = "logged-in@inka-project.org";

/// For how many days after the UTC day of the login a certificate can be
/// renewed: 90. A certificate whose `logged-in` day is `D` is renewed up to
/// the end of the UTC day `D + 89`, and refused from the start of `D + 90`.
pub const LOGIN_DAYS: u64 = 90;

/// How long after the moment it is issued a certificate stops being valid:
/// 30 days. Its `valid before` is the issue time plus this.
pub const VALIDITY_SECONDS: u64 = 30 * 24 * 60 * 60;

/// How long before the moment it is issued a certificate is valid from: 5
/// minutes, so that a device whose clock is a little behind can use it at
/// once. Its `valid after` is the issue time minus this.
pub const BACKDATE_SECONDS: u64 = 5 * 60;

/// The largest request body the issuer reads, in bytes.
pub const MAX_BODY_BYTES: usize = 16 * 1024;

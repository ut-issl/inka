//! Answering a request: what each route does with the store, the provider
//! and the issuer's keys.

use serde::Serialize;
use ssh_key::HashAlg;

use crate::body::{self, Chunks};
use crate::certificate::{IssuerKeys, Slot};
use crate::challenge::{self, Challenge, ChallengeResponse};
use crate::log::LogRow;
use crate::provider::{self, GitHubApp, Http};
use crate::request::{self, CertificateRequest};
use crate::route::Route;
use crate::store::Store;
use crate::{AccountKey, Error, IssuerKey, certificate};

/// The time, in Unix seconds: the Worker's clock, a stand-in in the tests.
///
/// It is read when the time is needed, not once per request: a request
/// can wait on its body and on GitHub, and what it does after must be
/// held to the time it is done.
pub trait Clock {
    /// Now, in Unix seconds.
    fn now(&self) -> u64;
}

impl<F: Fn() -> u64> Clock for F {
    fn now(&self) -> u64 {
        self()
    }
}

/// What a request needs of the Worker beside the route and the body: the
/// store, HTTP, the rate limiter of the client's address, the clock and
/// [`challenge::BYTES`] bytes from a cryptographic source.
#[derive(Clone, Copy)]
pub struct Context<'a, S, H, L> {
    pub store: &'a S,
    pub http: &'a H,
    pub limiter: &'a L,
    pub clock: &'a dyn Clock,
    /// The challenge of `POST /challenge`, or the nonce of the certificate
    /// of `POST /certificate`.
    pub random: [u8; challenge::BYTES],
}

/// The routes whose requests are limited per client address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limited {
    /// `POST /challenge`.
    Challenge,
    /// `POST /certificate`.
    Certificate,
}

/// The rate limit of the address a request comes from: the Workers Rate
/// Limiting binding in the Worker, a stand-in in the tests.
///
/// The address is used as the key of the count, in memory, and nowhere
/// else: it is not stored and not logged.
// The Worker runs on one thread, so the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait RateLimiter {
    /// Whether one more request to `route` is allowed now.
    async fn allow(&self, route: Limited) -> bool;
}

/// The Worker's secrets and settings, as text, before they are read.
#[derive(Clone, Copy)]
pub struct Secrets<'a> {
    /// `ISSUER_KEY_SLOT`: `a` or `b`, the slot of the current key.
    pub issuer_key_slot: &'a str,
    /// `ISSUER_KEY_A`, when it is set.
    pub issuer_key_a: Option<&'a str>,
    /// `ISSUER_KEY_B`, when it is set.
    pub issuer_key_b: Option<&'a str>,
    /// `ACCOUNT_HMAC_KEY`.
    pub account_hmac_key: &'a str,
    /// The variable `GITHUB_CLIENT_ID`.
    pub github_client_id: &'a str,
    /// `GITHUB_CLIENT_SECRET`.
    pub github_client_secret: &'a str,
}

/// The values are left out.
impl std::fmt::Debug for Secrets<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(..)")
    }
}

/// How many times a row is tried at the end of the log when other rows keep
/// coming in first.
const APPEND_ATTEMPTS: usize = 8;

/// The issuer's keys and settings: the keys it signs with, the key it
/// transforms account numbers with, and inka's GitHub OAuth App.
#[derive(Debug, Clone)]
pub struct Issuer {
    keys: IssuerKeys,
    accounts: AccountKey,
    app: GitHubApp,
}

/// The answer to `POST /certificate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CertificateResponse {
    /// The certificate, one OpenSSH line without a comment.
    pub certificate: String,
}

/// The answer to `GET /log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogPage {
    /// The rows, in order.
    pub rows: Vec<LogRow>,
    /// The `after` of the next page, or `null` when this page is the last
    /// for now.
    pub next_after: Option<u64>,
}

/// The answer to `GET /log/key/<fingerprint>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyRows {
    /// The rows of the key, in order.
    pub rows: Vec<LogRow>,
}

/// The answer to `GET /issuer-key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IssuerKeyResponse {
    /// The key the issuer signs with now.
    pub current: SlotKey,
    /// The key made ahead, which signs nothing until it is promoted, or
    /// `null`.
    pub next: Option<SlotKey>,
}

/// An issuer key as `GET /issuer-key` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlotKey {
    /// The slot that holds it, `a` or `b`.
    pub slot: Slot,
    /// The public key, an OpenSSH line without a comment.
    pub public_key: String,
}

impl Issuer {
    /// The issuer of the keys `keys`, the account key `accounts` and the
    /// app `app`.
    #[must_use]
    pub fn new(keys: IssuerKeys, accounts: AccountKey, app: GitHubApp) -> Self {
        Self {
            keys,
            accounts,
            app,
        }
    }

    /// The issuer of the Worker's secrets and settings: the current key is
    /// that of the slot `ISSUER_KEY_SLOT` names, and the next is the other
    /// slot's, when it is set.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] when a secret or setting cannot be read,
    /// or the current slot holds no key. What was wrong is not said, to the
    /// client or to a log.
    pub fn from_secrets(secrets: &Secrets<'_>) -> Result<Self, Error> {
        let slot = Slot::parse(secrets.issuer_key_slot)
            .ok_or(Error::Internal("read the slot of its key"))?;
        let key_of = |slot: Slot| match slot {
            Slot::A => secrets.issuer_key_a,
            Slot::B => secrets.issuer_key_b,
        };
        let read =
            |text: &str| IssuerKey::from_secret(text).map_err(|_| Error::Internal("read its key"));
        let current = read(key_of(slot).ok_or(Error::Internal("read its key"))?)?;
        let next = key_of(slot.other()).map(read).transpose()?;
        let accounts = AccountKey::from_secret(secrets.account_hmac_key)
            .map_err(|_| Error::Internal("read its account key"))?;
        let app = GitHubApp::new(secrets.github_client_id, secrets.github_client_secret)
            .map_err(|_| Error::Internal("read the settings of the GitHub app"))?;
        Ok(Self::new(
            IssuerKeys::new(slot, current, next),
            accounts,
            app,
        ))
    }

    /// The issuer keys.
    #[must_use]
    pub fn keys(&self) -> &IssuerKeys {
        &self.keys
    }

    /// The keys as `GET /issuer-key` shows them.
    #[must_use]
    pub fn key_response(&self) -> IssuerKeyResponse {
        IssuerKeyResponse {
            current: SlotKey {
                slot: self.keys.slot(),
                public_key: self.keys.current().public_key_line(),
            },
            next: self.keys.next().map(|key| SlotKey {
                slot: self.keys.slot().other(),
                public_key: key.public_key_line(),
            }),
        }
    }

    /// Answers `POST /certificate` with `body`, already read, with `nonce`
    /// as the certificate's nonce.
    ///
    /// In order: the body is read; the signature over the challenge is
    /// checked against the device key; the challenge is taken, so that it is
    /// used once, if it has not expired by `clock` now; the provider confirms
    /// the login; the account name and the display name are checked; the
    /// certificate is issued at `clock`'s time then, logged under that
    /// time's UTC day with the transformed account number, and returned. A
    /// step that fails ends the request with no certificate.
    ///
    /// # Errors
    ///
    /// The [`Error`] of the step that failed.
    pub async fn certificate(
        &self,
        store: &impl Store,
        http: &impl Http,
        body: &[u8],
        clock: &dyn Clock,
        nonce: [u8; 32],
    ) -> Result<CertificateResponse, Error> {
        let request = CertificateRequest::parse(body)?;
        let device = request::device_key(&request.public_key)?;
        let challenge = Challenge::parse(&request.challenge).ok_or(Error::Challenge)?;
        request::check_proof(&device, &challenge, &request.signature)?;
        let taken = store
            .take_challenge(challenge.as_str(), clock.now())
            .await
            .map_err(|_| Error::Internal("take the challenge"))?;
        if !taken {
            return Err(Error::Challenge);
        }

        let account = provider::confirm(http, &request.login, &self.app).await?;
        request::reviewer_name(&account)?;
        let display_name = request::display_name(request.display_name.as_deref(), &account)?;
        let key_id = account.key_id();

        // The moment of issue: after GitHub answered, so that the validity
        // and the day in the log are those of the issue itself.
        let issued_at = clock.now();
        let certificate = self
            .keys
            .current()
            .issue(
                &device,
                &key_id,
                &account.name,
                &display_name,
                issued_at,
                nonce,
            )
            .map_err(|_| Error::Internal("build the certificate"))?;
        let line = certificate::line(&certificate)
            .map_err(|_| Error::Internal("write the certificate"))?;
        let hash = certificate::hash(&line).ok_or(Error::Internal("hash the certificate"))?;
        let fingerprint = device.fingerprint(HashAlg::Sha256).to_string();
        let transformed = self.accounts.transform(&key_id);
        append(store, &hash, &fingerprint, &transformed, issued_at).await?;
        Ok(CertificateResponse { certificate: line })
    }
}

/// Appends the row of a certificate to the log, with the transformed
/// account for its key, trying again when another row came in first.
async fn append(
    store: &impl Store,
    hash: &str,
    fingerprint: &str,
    account: &str,
    now: u64,
) -> Result<(), Error> {
    for _ in 0..APPEND_ATTEMPTS {
        let last = store
            .last_row()
            .await
            .map_err(|_| Error::Internal("read the log"))?;
        let row = LogRow::next(last.as_ref(), hash.to_owned(), fingerprint.to_owned(), now);
        if store
            .append(&row, account)
            .await
            .map_err(|_| Error::Internal("append to the log"))?
        {
            return Ok(());
        }
    }
    Err(Error::Internal("append to the log"))
}

/// Answers `request` on `route`: the JSON body of the answer, whose status
/// is 200, or the error.
///
/// `issuer` gives the issuer's secrets, read only by the routes that need
/// them. `POST /challenge` and `POST /certificate` are first held to the
/// rate limit of the client's address, before anything of the body is
/// read. Only `POST /certificate` reads the body, and stops reading it once
/// it is past [`crate::MAX_BODY_BYTES`].
///
/// # Errors
///
/// The [`Error`] the route ends in.
pub async fn handle<S: Store, H: Http, L: RateLimiter>(
    route: Route,
    body: &mut impl Chunks,
    issuer: impl FnOnce() -> Result<Issuer, Error>,
    context: &Context<'_, S, H, L>,
) -> Result<String, Error> {
    let Context {
        store,
        http,
        limiter,
        clock,
        random,
    } = *context;
    let limited = match route {
        Route::Challenge => Some(Limited::Challenge),
        Route::Certificate => Some(Limited::Certificate),
        _ => None,
    };
    if let Some(limited) = limited
        && !limiter.allow(limited).await
    {
        return Err(Error::RateLimited);
    }
    match route {
        Route::Challenge => {
            let challenge = Challenge::new(random);
            let now = clock.now();
            let expires_at = now + challenge::LIFETIME_SECONDS;
            // Every challenge expired by now is deleted here.
            store
                .put_challenge(challenge.as_str(), expires_at, now)
                .await
                .map_err(|_| Error::Internal("store the challenge"))?;
            json(&ChallengeResponse {
                challenge: challenge.as_str().to_owned(),
                expires_at,
            })
        }
        Route::Certificate => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(
                &issuer
                    .certificate(store, http, &body, clock, random)
                    .await?,
            )
        }
        Route::IssuerKey => json(&issuer()?.key_response()),
        Route::Log { after, limit } => {
            let rows = store
                .rows_after(after, limit)
                .await
                .map_err(|_| Error::Internal("read the log"))?;
            let full = rows.len() == usize::try_from(limit).unwrap_or(usize::MAX);
            let next_after = rows.last().filter(|_| full).map(|row| row.seq);
            json(&LogPage { rows, next_after })
        }
        Route::LogCertificate(hash) => {
            let row = store
                .row_of_certificate(&hash)
                .await
                .map_err(|_| Error::Internal("read the log"))?
                .ok_or(Error::NotFound)?;
            json(&row)
        }
        Route::LogKey(fingerprint) => {
            let rows = store
                .rows_of_key(&fingerprint)
                .await
                .map_err(|_| Error::Internal("read the log"))?;
            json(&KeyRows { rows })
        }
    }
}

fn json(value: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|_| Error::Internal("write the answer"))
}

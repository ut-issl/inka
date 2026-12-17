//! Answering a request: what each route does with the store, the provider
//! and the issuer's keys.

use serde::Serialize;
use ssh_key::HashAlg;

use crate::body::{self, Chunks};
use crate::certificate::{IssuerKeys, Slot};
use crate::challenge::{self, Challenge, ChallengeResponse};
use crate::keys::{KeysRequest, KeysResponse, StopRequest, StopResponse};
use crate::log::{LogRow, utc_day};
use crate::provider::{self, Apps, GitHubApp, GoogleApp, Http, WebApp};
use crate::renewal::{self, RenewalKeys, RenewalRequest};
use crate::request::{self, CertificateRequest};
use crate::route::Route;
use crate::store::Store;
use crate::{AccountKey, Error, Holder, IssuerKey, RENEWAL_NAMESPACE, certificate};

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
    /// of `POST /certificate` or `POST /renew`.
    pub random: [u8; challenge::BYTES],
}

/// The routes whose requests are limited per client address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limited {
    /// `POST /challenge`.
    Challenge,
    /// `POST /certificate`.
    Certificate,
    /// `POST /renew`.
    Renewal,
    /// `POST /keys`.
    Keys,
    /// `POST /stop`.
    Stop,
    /// `POST /google/device`.
    GoogleDevice,
    /// `POST /google/token`.
    GoogleToken,
    /// `POST /github/web/token` and `POST /github/web/refresh`.
    GitHubWeb,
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
    /// The variable `GOOGLE_CLIENT_ID`, when it is set and not empty.
    pub google_client_id: Option<&'a str>,
    /// `GOOGLE_CLIENT_SECRET`, when it is set.
    pub google_client_secret: Option<&'a str>,
    /// The variable `GITHUB_WEB_CLIENT_ID`, the review app of the
    /// application opened directly, when it is set and not empty.
    pub github_web_client_id: Option<&'a str>,
    /// `GITHUB_WEB_CLIENT_SECRET`, when it is set.
    pub github_web_client_secret: Option<&'a str>,
    /// The variable `APP_ORIGIN`, the origin the application opened directly
    /// is served from, when it is set and not empty.
    pub app_origin: Option<&'a str>,
    /// `RENEWABLE_ISSUER_KEYS`, when it is set: the earlier issuer keys
    /// whose certificates are renewed.
    pub renewable_issuer_keys: Option<&'a str>,
    /// `UNRENEWABLE_ISSUER_KEYS`, when it is set: the issuer keys whose
    /// certificates are never renewed.
    pub unrenewable_issuer_keys: Option<&'a str>,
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
/// transforms account numbers with, and inka's login apps.
#[derive(Debug, Clone)]
pub struct Issuer {
    keys: IssuerKeys,
    accounts: AccountKey,
    apps: Apps,
    renewal_keys: RenewalKeys,
}

/// The answer to `POST /certificate` and to `POST /renew`.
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
    /// The earlier keys whose certificates `POST /renew` still renews, as
    /// OpenSSH lines without a comment.
    pub renewable: Vec<String>,
    /// The keys whose certificates `POST /renew` never renews.
    pub not_renewable: Vec<String>,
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
    /// GitHub app `app`, with no Google client.
    #[must_use]
    pub fn new(keys: IssuerKeys, accounts: AccountKey, app: GitHubApp) -> Self {
        Self {
            keys,
            accounts,
            apps: Apps {
                github: app,
                google: None,
                github_web: None,
            },
            renewal_keys: RenewalKeys::default(),
        }
    }

    /// The issuer, with the Google client `google`.
    #[must_use]
    pub fn with_google(mut self, google: GoogleApp) -> Self {
        self.apps.google = Some(google);
        self
    }

    /// The issuer, with the review app of the application opened directly,
    /// `web`.
    #[must_use]
    pub fn with_github_web(mut self, web: WebApp) -> Self {
        self.apps.github_web = Some(web);
        self
    }

    /// The origin of the application opened directly, when the issuer has
    /// its review app: the one origin pages may call the issuer from.
    #[must_use]
    pub fn app_origin(&self) -> Option<&str> {
        self.apps.github_web.as_ref().map(WebApp::origin)
    }

    /// The issuer, renewing the certificates of the earlier keys
    /// `renewal_keys` allows besides those of its current key.
    #[must_use]
    pub fn with_renewal_keys(mut self, renewal_keys: RenewalKeys) -> Self {
        self.renewal_keys = renewal_keys;
        self
    }

    /// The issuer of the Worker's secrets and settings: the current key is
    /// that of the slot `ISSUER_KEY_SLOT` names, and the next is the other
    /// slot's, when it is set. The Google client is there when its id and
    /// secret are both set and can be read; otherwise a Google login is
    /// refused as not set up, and the rest works as it does.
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
        let renewal_keys = RenewalKeys::from_secrets(
            secrets.renewable_issuer_keys,
            secrets.unrenewable_issuer_keys,
        )
        .map_err(|_| Error::Internal("read the keys it renews for"))?;
        let google = match (secrets.google_client_id, secrets.google_client_secret) {
            (Some(id), Some(secret)) => GoogleApp::new(id, secret).ok(),
            _ => None,
        };
        // The review app is there when its id, its secret and the origin of
        // the application are all set and can be read; otherwise a login
        // from the browser is refused as not set up.
        let github_web = match (
            secrets.github_web_client_id,
            secrets.github_web_client_secret,
            secrets.app_origin,
        ) {
            (Some(id), Some(secret), Some(origin)) => GitHubApp::new(id, secret)
                .ok()
                .and_then(|app| WebApp::new(app, origin).ok()),
            _ => None,
        };
        let mut issuer = Self::new(IssuerKeys::new(slot, current, next), accounts, app)
            .with_renewal_keys(renewal_keys);
        if let Some(google) = google {
            issuer = issuer.with_google(google);
        }
        if let Some(web) = github_web {
            issuer = issuer.with_github_web(web);
        }
        Ok(issuer)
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
            renewable: lines(self.renewal_keys.renewable()),
            not_renewable: lines(self.renewal_keys.not_renewable()),
        }
    }

    /// Answers `POST /certificate` with `body`, already read, with `nonce`
    /// as the certificate's nonce.
    ///
    /// In order: the body is read; the signature over the challenge is
    /// checked against the device key; the key must not be stopped; the
    /// challenge is taken, so that it is used once, if it has not expired by
    /// `clock` now; the provider confirms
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
        not_stopped(store, &device).await?;
        let taken = store
            .take_challenge(challenge.as_str(), clock.now())
            .await
            .map_err(|_| Error::Internal("take the challenge"))?;
        if !taken {
            return Err(Error::Challenge);
        }

        let account = provider::confirm(http, &request.login, &self.apps).await?;
        request::reviewer_name(&account)?;
        let display_name = request::display_name(request.display_name.as_deref(), &account)?;
        let key_id = account.key_id();

        // The moment of issue: after GitHub answered, so that the validity,
        // the day of the login and the day in the log are those of the
        // issue itself.
        let issued_at = clock.now();
        let holder = Holder {
            key_id: &key_id,
            reviewer: &account.name,
            display_name: &display_name,
            logged_in: &utc_day(issued_at),
        };
        self.issue_and_log(store, &device, &holder, issued_at, nonce)
            .await
    }

    /// Answers `POST /renew` with `body`, already read, with `nonce` as the
    /// new certificate's nonce.
    ///
    /// In order, all at `clock`'s time when the body has come in: the body
    /// is read; the certificate is held to [`renewal::renewable`]; the
    /// signature over the challenge is checked against the certified key;
    /// the certificate must be in the public log; its key must not be
    /// stopped; the challenge is taken, so that it is used once. Then a new
    /// certificate is issued to the same key with the same principal, key
    /// id, display name and day of login, logged and returned. A step that
    /// fails ends the request with no certificate, and every step before the
    /// challenge is taken leaves it unused. The provider is not asked.
    ///
    /// # Errors
    ///
    /// The [`Error`] of the step that failed.
    pub async fn renew(
        &self,
        store: &impl Store,
        body: &[u8],
        clock: &dyn Clock,
        nonce: [u8; 32],
    ) -> Result<CertificateResponse, Error> {
        let request = RenewalRequest::parse(body)?;
        let now = clock.now();
        let old = ssh_key::Certificate::from_openssh(request.certificate.trim()).map_err(|_| {
            Error::Certificate("`certificate` is not an OpenSSH certificate line".to_owned())
        })?;
        let accepted = self.renewal_keys.accepted(self.keys.current().public_key());
        let renewable = renewal::renewable(&old, &accepted, now)?;
        let challenge = Challenge::parse(&request.challenge).ok_or(Error::Challenge)?;
        request::check_signature(
            &renewable.device,
            &challenge,
            &request.signature,
            RENEWAL_NAMESPACE,
        )?;
        // Only what the issuer issued and logged is renewed: a certificate
        // made with a stolen key, which the issuer never logged, is not
        // laundered into a new one.
        let old_line =
            certificate::line(&old).map_err(|_| Error::Internal("write the certificate"))?;
        let old_hash =
            certificate::hash(&old_line).ok_or(Error::Internal("hash the certificate"))?;
        let logged = store
            .row_of_certificate(&old_hash)
            .await
            .map_err(|_| Error::Internal("read the log"))?;
        if logged.is_none() {
            return Err(Error::Certificate(
                "the certificate is not in the issuer's public log".to_owned(),
            ));
        }
        not_stopped(store, &renewable.device).await?;
        let taken = store
            .take_challenge(challenge.as_str(), now)
            .await
            .map_err(|_| Error::Internal("take the challenge"))?;
        if !taken {
            return Err(Error::Challenge);
        }

        let holder = Holder {
            key_id: &renewable.key_id,
            reviewer: &renewable.reviewer,
            display_name: &renewable.display_name,
            logged_in: &renewable.logged_in,
        };
        self.issue_and_log(store, &renewable.device, &holder, now, nonce)
            .await
    }

    /// Answers `POST /keys` with `body`, already read: the keys certified
    /// for the account the provider confirms the login of, each with the
    /// days of its first and last certificate and of its stop.
    ///
    /// # Errors
    ///
    /// The [`Error`] of the step that failed.
    pub async fn account_keys(
        &self,
        store: &impl Store,
        http: &impl Http,
        body: &[u8],
    ) -> Result<KeysResponse, Error> {
        let request = KeysRequest::parse(body)?;
        let account = provider::confirm(http, &request.login, &self.apps).await?;
        let transformed = self.accounts.transform(&account.key_id());
        let keys = store
            .keys_of_account(&transformed)
            .await
            .map_err(|_| Error::Internal("read the keys of the account"))?;
        Ok(KeysResponse { keys })
    }

    /// Answers `POST /stop` with `body`, already read, at `clock`'s time
    /// once the provider has confirmed the login: the key must have been
    /// certified for that account, and its stop is appended to the log,
    /// unless the log has one already. The row of the stop.
    ///
    /// A key certified for another account, or for none, is answered alike:
    /// the answer says nothing of the keys of others.
    ///
    /// # Errors
    ///
    /// The [`Error`] of the step that failed: [`Error::UnknownKey`] for a key
    /// not certified for the account.
    pub async fn stop(
        &self,
        store: &impl Store,
        http: &impl Http,
        body: &[u8],
        clock: &dyn Clock,
    ) -> Result<StopResponse, Error> {
        let request = StopRequest::parse(body)?;
        let account = provider::confirm(http, &request.login, &self.apps).await?;
        let transformed = self.accounts.transform(&account.key_id());
        if !store
            .key_of_account(&transformed, &request.key_fingerprint)
            .await
            .map_err(|_| Error::Internal("read the keys of the account"))?
        {
            return Err(Error::UnknownKey);
        }
        for _ in 0..APPEND_ATTEMPTS {
            // Stopped once is stopped: a second stop appends nothing, also
            // when another request appended it since this one last looked.
            if let Some(row) = store
                .stop_of_key(&request.key_fingerprint)
                .await
                .map_err(|_| Error::Internal("read the log"))?
            {
                return Ok(StopResponse { row });
            }
            let last = store
                .last_row()
                .await
                .map_err(|_| Error::Internal("read the log"))?;
            let row = LogRow::stop(last.as_ref(), request.key_fingerprint.clone(), clock.now());
            if store
                .append_stop(&row)
                .await
                .map_err(|_| Error::Internal("append to the log"))?
            {
                return Ok(StopResponse { row });
            }
        }
        Err(Error::Internal("append to the log"))
    }

    /// Answers `POST /google/device`: starts a device flow of inka's Google
    /// client, whose code the user enters at Google.
    ///
    /// # Errors
    ///
    /// [`Error::Unavailable`] when the issuer has no Google client, and the
    /// [`Error`] of asking Google.
    pub async fn google_device(&self, http: &impl Http) -> Result<provider::GoogleDevice, Error> {
        provider::google_device(http, self.apps.google()?).await
    }

    /// Answers `POST /google/token` with `body`, already read: asks Google,
    /// with the client secret, whether the device flow of its device code is
    /// done, and passes on the access token when it is.
    ///
    /// # Errors
    ///
    /// [`Error::Unavailable`] when the issuer has no Google client, and the
    /// [`Error`] Google's answer is: [`Error::LoginPending`] until the code
    /// is entered.
    pub async fn google_token(
        &self,
        http: &impl Http,
        body: &[u8],
    ) -> Result<provider::GoogleToken, Error> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct GoogleTokenRequest {
            device_code: String,
        }
        let google = self.apps.google()?;
        let request: GoogleTokenRequest = request::parse_json(body, "a request for a token")?;
        provider::google_token(http, google, &request.device_code).await
    }

    /// Answers `POST /github/web/token` with `body`, already read: exchanges
    /// the code GitHub redirected the application opened directly with, and
    /// the code verifier of its login, for the user's tokens of the review
    /// app, and passes them on. Nothing of them is kept.
    ///
    /// # Errors
    ///
    /// [`Error::Unavailable`] when the issuer has no review app, and the
    /// [`Error`] of asking GitHub: [`Error::LoginRefused`] for a code it
    /// does not take.
    pub async fn github_web_token(
        &self,
        http: &impl Http,
        body: &[u8],
    ) -> Result<provider::WebTokens, Error> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CodeRequest {
            code: String,
            code_verifier: String,
        }
        let web = self.apps.github_web()?;
        let request: CodeRequest = request::parse_json(body, "a request for tokens")?;
        provider::github_web_token(http, web, &request.code, &request.code_verifier).await
    }

    /// Answers `POST /github/web/refresh` with `body`, already read:
    /// exchanges a refresh token of the review app for new tokens, and passes
    /// them on. Nothing of them is kept.
    ///
    /// # Errors
    ///
    /// [`Error::Unavailable`] when the issuer has no review app, and the
    /// [`Error`] of asking GitHub: [`Error::LoginRefused`] for a refresh
    /// token it does not take.
    pub async fn github_web_refresh(
        &self,
        http: &impl Http,
        body: &[u8],
    ) -> Result<provider::WebTokens, Error> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RefreshRequest {
            refresh_token: String,
        }
        let web = self.apps.github_web()?;
        let request: RefreshRequest = request::parse_json(body, "a request for tokens")?;
        provider::github_web_refresh(http, web, &request.refresh_token).await
    }

    /// Issues the certificate of `device` for `holder` at `issued_at`, with
    /// `nonce`; appends its row to the log under that moment's UTC day, with
    /// the transformed account for the key; and returns it.
    async fn issue_and_log(
        &self,
        store: &impl Store,
        device: &ssh_key::PublicKey,
        holder: &Holder<'_>,
        issued_at: u64,
        nonce: [u8; 32],
    ) -> Result<CertificateResponse, Error> {
        let certificate = self
            .keys
            .current()
            .issue(device, holder, issued_at, nonce)
            .map_err(|_| Error::Internal("build the certificate"))?;
        let line = certificate::line(&certificate)
            .map_err(|_| Error::Internal("write the certificate"))?;
        let hash = certificate::hash(&line).ok_or(Error::Internal("hash the certificate"))?;
        let fingerprint = device.fingerprint(HashAlg::Sha256).to_string();
        let transformed = self.accounts.transform(holder.key_id);
        append(store, &hash, &fingerprint, &transformed, issued_at).await?;
        Ok(CertificateResponse { certificate: line })
    }
}

/// Refuses `device` when its owner stopped it.
async fn not_stopped(store: &impl Store, device: &ssh_key::PublicKey) -> Result<(), Error> {
    let fingerprint = device.fingerprint(HashAlg::Sha256).to_string();
    if store
        .key_stopped(&fingerprint)
        .await
        .map_err(|_| Error::Internal("read the stopped keys"))?
    {
        return Err(Error::KeyStopped);
    }
    Ok(())
}

/// Appends the row of a certificate to the log, with the transformed
/// account for its key, trying again when another row came in first. A stop
/// of the key that came in first, after the early check, refuses the key:
/// the append itself never follows a stop.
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
        if store
            .key_stopped(fingerprint)
            .await
            .map_err(|_| Error::Internal("read the stopped keys"))?
        {
            return Err(Error::KeyStopped);
        }
    }
    Err(Error::Internal("append to the log"))
}

/// Answers `request` on `route`: the JSON body of the answer, whose status
/// is 200, or the error.
///
/// `issuer` gives the issuer's secrets, read only by the routes that need
/// them. Every `POST` route is first held to the rate limit of the client's
/// address, before anything of the body is read. Every one but
/// `POST /challenge` reads the body, and stops reading it once it is past
/// [`crate::MAX_BODY_BYTES`].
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
    let limited = limited_of(&route);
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
        Route::Renewal => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.renew(store, &body, clock, random).await?)
        }
        Route::Keys => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.account_keys(store, http, &body).await?)
        }
        Route::Stop => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.stop(store, http, &body, clock).await?)
        }
        Route::GoogleDevice => json(&issuer()?.google_device(http).await?),
        Route::GoogleToken => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.google_token(http, &body).await?)
        }
        Route::GitHubWebToken => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.github_web_token(http, &body).await?)
        }
        Route::GitHubWebRefresh => {
            let body = body::read_limited(body).await?;
            let issuer = issuer()?;
            json(&issuer.github_web_refresh(http, &body).await?)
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

/// The rate limit `route` is held to, if any.
fn limited_of(route: &Route) -> Option<Limited> {
    match route {
        Route::Challenge => Some(Limited::Challenge),
        Route::Certificate => Some(Limited::Certificate),
        Route::Renewal => Some(Limited::Renewal),
        Route::Keys => Some(Limited::Keys),
        Route::Stop => Some(Limited::Stop),
        Route::GoogleDevice => Some(Limited::GoogleDevice),
        Route::GoogleToken => Some(Limited::GoogleToken),
        Route::GitHubWebToken | Route::GitHubWebRefresh => Some(Limited::GitHubWeb),
        _ => None,
    }
}

/// `keys` as OpenSSH lines without a comment.
fn lines(keys: &[ssh_key::PublicKey]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| {
            ssh_key::PublicKey::new(key.key_data().clone(), "")
                .to_openssh()
                .ok()
        })
        .collect()
}

fn json(value: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|_| Error::Internal("write the answer"))
}

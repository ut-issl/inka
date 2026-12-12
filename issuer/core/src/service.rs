//! Answering a request: what each route does with the store, the provider
//! and the issuer's keys.

use serde::Serialize;
use ssh_key::HashAlg;

use crate::challenge::{self, Challenge, ChallengeResponse};
use crate::log::LogRow;
use crate::provider::{self, Http};
use crate::request::{self, CertificateRequest};
use crate::route::Route;
use crate::store::Store;
use crate::{AccountKey, Error, IssuerKey, certificate};

/// How many times a row is tried at the end of the log when other rows keep
/// coming in first.
const APPEND_ATTEMPTS: usize = 8;

/// The issuer's two secrets: the key it signs with and the key it
/// transforms account numbers with.
#[derive(Debug, Clone)]
pub struct Issuer {
    key: IssuerKey,
    accounts: AccountKey,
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
    /// The public key the issuer signs with now, an OpenSSH line without a
    /// comment.
    pub public_key: String,
}

impl Issuer {
    /// The issuer of the signing key `key` and the account key `accounts`.
    #[must_use]
    pub fn new(key: IssuerKey, accounts: AccountKey) -> Self {
        Self { key, accounts }
    }

    /// The issuer of the Worker's secrets: `ISSUER_KEY` and
    /// `ACCOUNT_HMAC_KEY`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Internal`] when either secret cannot be read. What
    /// was wrong with it is not said, to the client or to a log.
    pub fn from_secrets(issuer_key: &str, account_key: &str) -> Result<Self, Error> {
        let key =
            IssuerKey::from_secret(issuer_key).map_err(|_| Error::Internal("read its key"))?;
        let accounts = AccountKey::from_secret(account_key)
            .map_err(|_| Error::Internal("read its account key"))?;
        Ok(Self::new(key, accounts))
    }

    /// The signing key.
    #[must_use]
    pub fn key(&self) -> &IssuerKey {
        &self.key
    }

    /// Answers `POST /certificate` with `body`, at `now` (Unix seconds),
    /// with `nonce` as the certificate's nonce.
    ///
    /// In order: the body is read; the signature over the challenge is
    /// checked against the device key; the challenge is taken, so that it is
    /// used once; the provider confirms the login; the account name and the
    /// display name are checked; the certificate is issued, logged with the
    /// transformed account number, and returned. A step that fails ends the
    /// request with no certificate.
    ///
    /// # Errors
    ///
    /// The [`Error`] of the step that failed.
    pub async fn certificate(
        &self,
        store: &impl Store,
        http: &impl Http,
        body: &[u8],
        now: u64,
        nonce: [u8; 32],
    ) -> Result<CertificateResponse, Error> {
        let request = CertificateRequest::parse(body)?;
        let device = request::device_key(&request.public_key)?;
        let challenge = Challenge::parse(&request.challenge).ok_or(Error::Challenge)?;
        request::check_proof(&device, &challenge, &request.signature)?;
        let taken = store
            .take_challenge(challenge.as_str(), now)
            .await
            .map_err(|_| Error::Internal("take the challenge"))?;
        if !taken {
            return Err(Error::Challenge);
        }

        let account = provider::confirm(http, &request.login).await?;
        request::reviewer_name(&account)?;
        let display_name = request::display_name(request.display_name.as_deref(), &account)?;
        let key_id = account.key_id();

        let certificate = self
            .key
            .issue(&device, &key_id, &account.name, &display_name, now, nonce)
            .map_err(|_| Error::Internal("build the certificate"))?;
        let line = certificate::line(&certificate)
            .map_err(|_| Error::Internal("write the certificate"))?;
        let hash = certificate::hash(&line).ok_or(Error::Internal("hash the certificate"))?;
        let fingerprint = device.fingerprint(HashAlg::Sha256).to_string();
        let transformed = self.accounts.transform(&key_id);
        append(store, &hash, &fingerprint, &transformed, now).await?;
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
/// them. `random` is [`challenge::BYTES`] bytes from a cryptographic source:
/// the challenge of `POST /challenge`, or the nonce of the certificate of
/// `POST /certificate`.
///
/// # Errors
///
/// The [`Error`] the route ends in.
pub async fn handle(
    route: Route,
    body: &[u8],
    issuer: impl FnOnce() -> Result<Issuer, Error>,
    store: &impl Store,
    http: &impl Http,
    now: u64,
    random: [u8; challenge::BYTES],
) -> Result<String, Error> {
    match route {
        Route::Challenge => {
            let challenge = Challenge::new(random);
            let expires_at = now + challenge::LIFETIME_SECONDS;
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
            let issuer = issuer()?;
            json(&issuer.certificate(store, http, body, now, random).await?)
        }
        Route::IssuerKey => json(&IssuerKeyResponse {
            public_key: issuer()?.key().public_key_line(),
        }),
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

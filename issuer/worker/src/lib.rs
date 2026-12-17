//! The Cloudflare Worker of the inka issuer: the glue between
//! [`inka_issuer`], which holds the logic, and Cloudflare — the D1 database,
//! `fetch`, the secrets and the clock.
//!
//! It writes no log line: nothing here calls `console_log!`, and nothing of
//! a request is kept but what [`inka_issuer::Store`] is given. The client's
//! address is read only as the key of the rate limits, in memory.

use futures_util::StreamExt;
use inka_issuer::body::BodyError;
use inka_issuer::cors;
use inka_issuer::provider::HttpError;
use inka_issuer::service::handle;
use inka_issuer::store::{StoreError, sql};
use inka_issuer::{
    CertifiedKey, Chunks, Error, Http, HttpRequest, HttpResponse, Issuer, Kind, Limited, LogRow,
    MAX_BODY_BYTES, MAX_KEYS_LISTED, RateLimiter, Route, Secrets, Slot, Store,
};
use worker::wasm_bindgen::JsValue;
use worker::{
    ByteStream, Context, D1Database, D1PreparedStatement, Date, Env, Fetch, Headers, Method,
    Request, RequestInit, Response, event,
};

/// The binding of the D1 database.
const DATABASE: &str = "DB";
/// The secret naming the slot of the current issuer key, `a` or `b`.
const ISSUER_KEY_SLOT: &str = "ISSUER_KEY_SLOT";
/// The secret the account numbers are transformed with.
const ACCOUNT_HMAC_KEY: &str = "ACCOUNT_HMAC_KEY";
/// The variable holding the client id of inka's GitHub login app.
const GITHUB_CLIENT_ID: &str = "GITHUB_CLIENT_ID";
/// The secret holding its client secret.
const GITHUB_CLIENT_SECRET: &str = "GITHUB_CLIENT_SECRET";
/// The variable holding the client id of inka's Google login client; empty
/// until the client is made.
const GOOGLE_CLIENT_ID: &str = "GOOGLE_CLIENT_ID";
/// The secret holding its client secret.
const GOOGLE_CLIENT_SECRET: &str = "GOOGLE_CLIENT_SECRET";
/// The variable holding the client id of inka's GitHub review app, the app
/// the application opened directly logs in with; empty until it is made.
const GITHUB_WEB_CLIENT_ID: &str = "GITHUB_WEB_CLIENT_ID";
/// The secret holding its client secret.
const GITHUB_WEB_CLIENT_SECRET: &str = "GITHUB_WEB_CLIENT_SECRET";
/// The variable holding the origin the application opened directly is served
/// from: the one origin pages may call the issuer from.
const APP_ORIGIN: &str = "APP_ORIGIN";
/// The secret listing the earlier issuer keys whose certificates are
/// renewed, set by `promote`.
const RENEWABLE_ISSUER_KEYS: &str = "RENEWABLE_ISSUER_KEYS";
/// The secret listing the issuer keys whose certificates are never renewed,
/// set by `emergency`.
const UNRENEWABLE_ISSUER_KEYS: &str = "UNRENEWABLE_ISSUER_KEYS";
/// The rate limit of `POST /challenge` per client address.
const CHALLENGE_LIMIT: &str = "CHALLENGE_LIMIT";
/// The rate limit of `POST /certificate` per client address.
const CERTIFICATE_LIMIT: &str = "CERTIFICATE_LIMIT";
/// The rate limit of `POST /renew` per client address.
const RENEWAL_LIMIT: &str = "RENEWAL_LIMIT";
/// The rate limit of `POST /keys` per client address.
const KEYS_LIMIT: &str = "KEYS_LIMIT";
/// The rate limit of `POST /stop` per client address.
const STOP_LIMIT: &str = "STOP_LIMIT";
/// The rate limit of `POST /google/device` per client address.
const GOOGLE_DEVICE_LIMIT: &str = "GOOGLE_DEVICE_LIMIT";
/// The rate limit of `POST /google/token` per client address.
const GOOGLE_TOKEN_LIMIT: &str = "GOOGLE_TOKEN_LIMIT";
/// The rate limit of `POST /github/web/token` and `POST /github/web/refresh`
/// per client address.
const GITHUB_WEB_LIMIT: &str = "GITHUB_WEB_LIMIT";

#[event(fetch)]
async fn fetch(mut request: Request, env: Env, _context: Context) -> worker::Result<Response> {
    // A page of the application opened directly may read the answers; a page
    // of any other origin may not.
    let origin = request.headers().get("Origin").ok().flatten();
    let app_origin = variable(&env, APP_ORIGIN);
    let allowed = cors::allowed(origin.as_deref(), app_origin.as_deref()).map(str::to_owned);
    if request.method() == Method::Options {
        return preflight(allowed.as_deref());
    }
    let answer = answer(&mut request, &env).await;
    let response = respond(answer)?;
    if let Some(origin) = allowed {
        response
            .headers()
            .set("Access-Control-Allow-Origin", &origin)?;
    }
    // The answer depends on the Origin header, so a cache must not give one
    // origin's answer to another.
    response.headers().set("Vary", "Origin")?;
    Ok(response)
}

/// The answer to a CORS preflight: the methods and headers a page of the
/// application may use, or, for any other origin, nothing that allows it.
fn preflight(allowed: Option<&str>) -> worker::Result<Response> {
    let headers = Headers::new();
    headers.set("Vary", "Origin")?;
    headers.set("Cache-Control", "no-store")?;
    if let Some(origin) = allowed {
        headers.set("Access-Control-Allow-Origin", origin)?;
        headers.set("Access-Control-Allow-Methods", cors::ALLOW_METHODS)?;
        headers.set("Access-Control-Allow-Headers", cors::ALLOW_HEADERS)?;
        headers.set("Access-Control-Max-Age", cors::MAX_AGE)?;
    }
    Ok(Response::empty()?.with_status(204).with_headers(headers))
}

/// The variable `name`, when it is set and not empty.
fn variable(env: &Env, name: &str) -> Option<String> {
    env.var(name)
        .ok()
        .map(|var| var.to_string())
        .filter(|value| !value.trim().is_empty())
}

async fn answer(request: &mut Request, env: &Env) -> Result<String, Error> {
    let url = request
        .url()
        .map_err(|_| Error::BadRequest("the URL cannot be read".to_owned()))?;
    let route = Route::parse(
        request.method().as_ref(),
        url.path(),
        url.query().unwrap_or(""),
    )?;
    // A body declared too large is refused from its header, before
    // anything is read. Any other is read by `handle`, as a stream, after
    // the rate limit, and only up to the limit.
    if matches!(
        route,
        Route::Certificate
            | Route::Renewal
            | Route::Keys
            | Route::Stop
            | Route::GoogleToken
            | Route::GitHubWebToken
            | Route::GitHubWebRefresh
    ) && declared_length(request).is_some_and(|n| n > MAX_BODY_BYTES)
    {
        return Err(Error::TooLarge);
    }
    let store = D1Store(
        env.d1(DATABASE)
            .map_err(|_| Error::Internal("open its database"))?,
    );
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| Error::Internal("draw a random value"))?;
    let issuer = || {
        let optional = |name| env.secret(name).ok().map(|secret| secret.to_string());
        let secret = |name| optional(name).ok_or(Error::Internal("read its secrets"));
        let slot = secret(ISSUER_KEY_SLOT)?;
        let key_a = optional(Slot::A.secret());
        let key_b = optional(Slot::B.secret());
        let account_hmac_key = secret(ACCOUNT_HMAC_KEY)?;
        let github_client_id = env
            .var(GITHUB_CLIENT_ID)
            .map(|var| var.to_string())
            .map_err(|_| Error::Internal("read the settings of the GitHub app"))?;
        let github_client_secret = secret(GITHUB_CLIENT_SECRET)?;
        // Google's client is optional: without it, only a Google login is
        // refused.
        let google_client_id = variable(env, GOOGLE_CLIENT_ID);
        let google_client_secret = optional(GOOGLE_CLIENT_SECRET);
        // So is the review app of the application opened directly: without
        // it, only a login from the browser is refused.
        let github_web_client_id = variable(env, GITHUB_WEB_CLIENT_ID);
        let github_web_client_secret = optional(GITHUB_WEB_CLIENT_SECRET);
        let app_origin = variable(env, APP_ORIGIN);
        let renewable = optional(RENEWABLE_ISSUER_KEYS);
        let unrenewable = optional(UNRENEWABLE_ISSUER_KEYS);
        Issuer::from_secrets(&Secrets {
            issuer_key_slot: &slot,
            issuer_key_a: key_a.as_deref(),
            issuer_key_b: key_b.as_deref(),
            account_hmac_key: &account_hmac_key,
            github_client_id: &github_client_id,
            github_client_secret: &github_client_secret,
            google_client_id: google_client_id.as_deref(),
            google_client_secret: google_client_secret.as_deref(),
            github_web_client_id: github_web_client_id.as_deref(),
            github_web_client_secret: github_web_client_secret.as_deref(),
            app_origin: app_origin.as_deref(),
            renewable_issuer_keys: renewable.as_deref(),
            unrenewable_issuer_keys: unrenewable.as_deref(),
        })
    };
    let limiter = AddressLimiter {
        env,
        // Cloudflare sets it on every request that reaches a Worker; a
        // request without it shares one count with all others without it.
        address: request
            .headers()
            .get("CF-Connecting-IP")
            .ok()
            .flatten()
            .unwrap_or_default(),
    };
    let mut body = RequestChunks {
        request,
        stream: None,
    };
    let context = inka_issuer::Context {
        store: &store,
        http: &FetchHttp,
        limiter: &limiter,
        // Read each time the time is needed: after the body has come in,
        // and after the provider has answered.
        clock: &|| Date::now().as_millis() / 1000,
        random,
    };
    handle(route, &mut body, issuer, &context).await
}

/// The rate limits of the Workers Rate Limiting bindings, counted per
/// client address. The address is the key of the count and nothing else:
/// it is not stored and not logged.
struct AddressLimiter<'a> {
    env: &'a Env,
    address: String,
}

impl RateLimiter for AddressLimiter<'_> {
    async fn allow(&self, route: Limited) -> bool {
        let binding = match route {
            Limited::Challenge => CHALLENGE_LIMIT,
            Limited::Certificate => CERTIFICATE_LIMIT,
            Limited::Renewal => RENEWAL_LIMIT,
            Limited::Keys => KEYS_LIMIT,
            Limited::Stop => STOP_LIMIT,
            Limited::GoogleDevice => GOOGLE_DEVICE_LIMIT,
            Limited::GoogleToken => GOOGLE_TOKEN_LIMIT,
            Limited::GitHubWeb => GITHUB_WEB_LIMIT,
        };
        // A limiter that cannot be asked lets the request through: the
        // limits keep out floods, and an outage of theirs should not keep
        // out everyone.
        match self.env.rate_limiter(binding) {
            Ok(limiter) => limiter
                .limit(self.address.clone())
                .await
                .map_or(true, |outcome| outcome.success),
            Err(_) => true,
        }
    }
}

/// The `Content-Length` of `request`, when it has one that is a number.
fn declared_length(request: &Request) -> Option<usize> {
    request
        .headers()
        .get("Content-Length")
        .ok()
        .flatten()
        .and_then(|length| length.parse().ok())
}

/// The body of a request, read from its stream a chunk at a time, and
/// opened only when the first chunk is asked for.
struct RequestChunks<'a> {
    request: &'a mut Request,
    stream: Option<ByteStream>,
}

impl Chunks for RequestChunks<'_> {
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, BodyError> {
        if self.stream.is_none() {
            self.stream = Some(self.request.stream().map_err(|_| BodyError)?);
        }
        let Some(stream) = self.stream.as_mut() else {
            return Err(BodyError);
        };
        stream.next().await.transpose().map_err(|_| BodyError)
    }
}

/// The response of `answer`: its JSON with the status 200, or the error's
/// JSON with its status. No answer is cached.
fn respond(answer: Result<String, Error>) -> worker::Result<Response> {
    let (status, body) = match answer {
        Ok(body) => (200, body),
        Err(error) => (error.status(), error.body()),
    };
    let headers = Headers::new();
    headers.set("Content-Type", "application/json; charset=utf-8")?;
    headers.set("Cache-Control", "no-store")?;
    headers.set("X-Content-Type-Options", "nosniff")?;
    if status == 429 {
        // The limits count over a minute.
        headers.set("Retry-After", "60")?;
    }
    Ok(Response::ok(body)?
        .with_status(status)
        .with_headers(headers))
}

/// A number as D1 binds it: a JavaScript number, exact up to 2^53, which a
/// sequence number or a Unix time does not reach.
#[allow(clippy::cast_precision_loss)]
fn number(n: u64) -> JsValue {
    JsValue::from_f64(n as f64)
}

/// The issuer's store on D1, running the statements of [`sql`].
struct D1Store(D1Database);

impl D1Store {
    fn statement(
        &self,
        query: &str,
        values: &[JsValue],
    ) -> Result<D1PreparedStatement, StoreError> {
        self.0.prepare(query).bind(values).map_err(|_| StoreError)
    }

    async fn rows(&self, query: &str, values: &[JsValue]) -> Result<Vec<LogRow>, StoreError> {
        self.statement(query, values)?
            .all()
            .await
            .and_then(|result| result.results())
            .map_err(|_| StoreError)
    }

    async fn row(&self, query: &str, values: &[JsValue]) -> Result<Option<LogRow>, StoreError> {
        self.statement(query, values)?
            .first(None)
            .await
            .map_err(|_| StoreError)
    }

    /// The statement of [`sql::APPEND_ROW`] for `row`.
    fn append_statement(&self, row: &LogRow) -> Result<D1PreparedStatement, StoreError> {
        let kind = match row.kind {
            Kind::Certificate => "certificate",
            Kind::Stop => "stop",
        };
        self.statement(
            sql::APPEND_ROW,
            &[
                number(row.seq),
                kind.into(),
                row.certificate_hash
                    .as_deref()
                    .map_or(JsValue::NULL, JsValue::from),
                row.key_fingerprint.as_str().into(),
                row.date.as_str().into(),
                row.previous_hash.as_str().into(),
            ],
        )
    }
}

/// The number of rows a statement changed.
fn changes(result: &worker::D1Result) -> Result<usize, StoreError> {
    result
        .meta()
        .ok()
        .flatten()
        .and_then(|meta| meta.changes)
        .ok_or(StoreError)
}

impl Store for D1Store {
    async fn put_challenge(
        &self,
        challenge: &str,
        expires_at: u64,
        now: u64,
    ) -> Result<(), StoreError> {
        let purge = self.statement(sql::PURGE_CHALLENGES, &[number(now)])?;
        let put = self.statement(sql::PUT_CHALLENGE, &[challenge.into(), number(expires_at)])?;
        self.0
            .batch(vec![purge, put])
            .await
            .map_err(|_| StoreError)?;
        Ok(())
    }

    async fn take_challenge(&self, challenge: &str, now: u64) -> Result<bool, StoreError> {
        let result = self
            .statement(sql::TAKE_CHALLENGE, &[challenge.into(), number(now)])?
            .run()
            .await
            .map_err(|_| StoreError)?;
        Ok(changes(&result)? == 1)
    }

    async fn last_row(&self) -> Result<Option<LogRow>, StoreError> {
        self.row(sql::LAST_ROW, &[]).await
    }

    async fn append(&self, row: &LogRow, account: &str) -> Result<bool, StoreError> {
        let hash = row.certificate_hash.as_deref().ok_or(StoreError)?;
        let append = self.append_statement(row)?;
        let account = self.statement(
            sql::PUT_ACCOUNT,
            &[
                row.key_fingerprint.as_str().into(),
                account.into(),
                number(row.seq),
                hash.into(),
            ],
        )?;
        // A batch is one transaction.
        let results = self
            .0
            .batch(vec![append, account])
            .await
            .map_err(|_| StoreError)?;
        let appended = results.first().ok_or(StoreError)?;
        Ok(changes(appended)? == 1)
    }

    async fn append_stop(&self, row: &LogRow) -> Result<bool, StoreError> {
        let result = self
            .append_statement(row)?
            .run()
            .await
            .map_err(|_| StoreError)?;
        Ok(changes(&result)? == 1)
    }

    async fn rows_after(&self, after: u64, limit: u32) -> Result<Vec<LogRow>, StoreError> {
        self.rows(sql::ROWS_AFTER, &[number(after), number(u64::from(limit))])
            .await
    }

    async fn row_of_certificate(&self, hash: &str) -> Result<Option<LogRow>, StoreError> {
        self.row(sql::ROW_OF_CERTIFICATE, &[hash.into()]).await
    }

    async fn rows_of_key(&self, fingerprint: &str) -> Result<Vec<LogRow>, StoreError> {
        self.rows(sql::ROWS_OF_KEY, &[fingerprint.into()]).await
    }

    async fn stop_of_key(&self, fingerprint: &str) -> Result<Option<LogRow>, StoreError> {
        self.row(sql::STOP_OF_KEY, &[fingerprint.into()]).await
    }

    async fn key_of_account(&self, account: &str, fingerprint: &str) -> Result<bool, StoreError> {
        #[derive(serde::Deserialize)]
        struct Owned {
            #[allow(dead_code)]
            owned: u8,
        }
        let row: Option<Owned> = self
            .statement(sql::KEY_OF_ACCOUNT, &[account.into(), fingerprint.into()])?
            .first(None)
            .await
            .map_err(|_| StoreError)?;
        Ok(row.is_some())
    }

    async fn keys_of_account(&self, account: &str) -> Result<Vec<CertifiedKey>, StoreError> {
        self.statement(
            sql::KEYS_OF_ACCOUNT,
            &[account.into(), number(u64::from(MAX_KEYS_LISTED))],
        )?
        .all()
        .await
        .and_then(|result| result.results())
        .map_err(|_| StoreError)
    }

    async fn key_stopped(&self, fingerprint: &str) -> Result<bool, StoreError> {
        #[derive(serde::Deserialize)]
        struct Stopped {
            #[allow(dead_code)]
            stopped: u8,
        }
        let row: Option<Stopped> = self
            .statement(sql::KEY_STOPPED, &[fingerprint.into()])?
            .first(None)
            .await
            .map_err(|_| StoreError)?;
        Ok(row.is_some())
    }
}

/// HTTP requests through the Workers `fetch`.
struct FetchHttp;

impl Http for FetchHttp {
    async fn send(&self, request: HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        let headers = Headers::new();
        for (name, value) in request.headers {
            headers.set(name, value).map_err(|_| HttpError)?;
        }
        let mut init = RequestInit::new();
        init.with_method(Method::from(request.method.to_owned()))
            .with_headers(headers);
        if let Some(body) = request.body {
            init.with_body(Some(JsValue::from_str(body)));
        }
        let outgoing = Request::new_with_init(request.url, &init).map_err(|_| HttpError)?;
        let mut response = Fetch::Request(outgoing)
            .send()
            .await
            .map_err(|_| HttpError)?;
        let status = response.status_code();
        let body = response.text().await.map_err(|_| HttpError)?;
        Ok(HttpResponse { status, body })
    }
}

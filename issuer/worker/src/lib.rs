//! The Cloudflare Worker of the inka issuer: the glue between
//! [`inka_issuer`], which holds the logic, and Cloudflare — the D1 database,
//! `fetch`, the secrets and the clock.
//!
//! It writes no log line: nothing here calls `console_log!`, and nothing of
//! a request is kept but what [`inka_issuer::Store`] is given. The client's
//! address is read only as the key of the rate limits, in memory.

use inka_issuer::provider::HttpError;
use inka_issuer::service::handle;
use inka_issuer::store::{StoreError, sql};
use inka_issuer::{
    Error, Http, HttpRequest, HttpResponse, Issuer, Limited, LogRow, MAX_BODY_BYTES, RateLimiter,
    Route, Secrets, Slot, Store,
};
use worker::wasm_bindgen::JsValue;
use worker::{
    Context, D1Database, D1PreparedStatement, Date, Env, Fetch, Headers, Method, Request,
    RequestInit, Response, event,
};

/// The binding of the D1 database.
const DATABASE: &str = "DB";
/// The secret naming the slot of the current issuer key, `a` or `b`.
const ISSUER_KEY_SLOT: &str = "ISSUER_KEY_SLOT";
/// The secret the account numbers are transformed with.
const ACCOUNT_HMAC_KEY: &str = "ACCOUNT_HMAC_KEY";
/// The variable holding the client id of inka's GitHub OAuth App.
const GITHUB_CLIENT_ID: &str = "GITHUB_CLIENT_ID";
/// The secret holding its client secret.
const GITHUB_CLIENT_SECRET: &str = "GITHUB_CLIENT_SECRET";
/// The rate limit of `POST /challenge` per client address.
const CHALLENGE_LIMIT: &str = "CHALLENGE_LIMIT";
/// The rate limit of `POST /certificate` per client address.
const CERTIFICATE_LIMIT: &str = "CERTIFICATE_LIMIT";

#[event(fetch)]
async fn fetch(mut request: Request, env: Env, _context: Context) -> worker::Result<Response> {
    let answer = answer(&mut request, &env).await;
    respond(answer)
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
    let body = if route == Route::Certificate {
        read_body(request).await?
    } else {
        Vec::new()
    };
    let store = D1Store(
        env.d1(DATABASE)
            .map_err(|_| Error::Internal("open its database"))?,
    );
    let now = Date::now().as_millis() / 1000;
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
        Issuer::from_secrets(&Secrets {
            issuer_key_slot: &slot,
            issuer_key_a: key_a.as_deref(),
            issuer_key_b: key_b.as_deref(),
            account_hmac_key: &account_hmac_key,
            github_client_id: &github_client_id,
            github_client_secret: &github_client_secret,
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
    let context = inka_issuer::Context {
        store: &store,
        http: &FetchHttp,
        limiter: &limiter,
        now,
        random,
    };
    handle(route, &body, issuer, &context).await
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

/// The body of `request`, refused when it is larger than [`MAX_BODY_BYTES`].
async fn read_body(request: &mut Request) -> Result<Vec<u8>, Error> {
    let declared = request
        .headers()
        .get("Content-Length")
        .ok()
        .flatten()
        .and_then(|length| length.parse::<usize>().ok());
    if declared.is_some_and(|length| length > MAX_BODY_BYTES) {
        return Err(Error::TooLarge);
    }
    let body = request
        .bytes()
        .await
        .map_err(|_| Error::BadRequest("the body cannot be read".to_owned()))?;
    if body.len() > MAX_BODY_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(body)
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
        let append = self.statement(
            sql::APPEND_ROW,
            &[
                number(row.seq),
                row.certificate_hash.as_str().into(),
                row.key_fingerprint.as_str().into(),
                row.date.as_str().into(),
                row.previous_hash.as_str().into(),
            ],
        )?;
        let account = self.statement(
            sql::PUT_ACCOUNT,
            &[
                row.key_fingerprint.as_str().into(),
                account.into(),
                number(row.seq),
                row.certificate_hash.as_str().into(),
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

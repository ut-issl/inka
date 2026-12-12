//! The Cloudflare Worker of the inka issuer: the glue between
//! [`inka_issuer`], which holds the logic, and Cloudflare — the D1 database,
//! `fetch`, the secrets and the clock.
//!
//! It writes no log line: nothing here calls `console_log!`, and nothing of
//! a request is kept but what [`inka_issuer::Store`] is given.

use inka_issuer::provider::HttpError;
use inka_issuer::service::handle;
use inka_issuer::store::{StoreError, sql};
use inka_issuer::{Error, Http, HttpResponse, Issuer, LogRow, MAX_BODY_BYTES, Route, Store};
use worker::wasm_bindgen::JsValue;
use worker::{
    Context, D1Database, D1PreparedStatement, Date, Env, Fetch, Headers, Method, Request,
    RequestInit, Response, event,
};

/// The binding of the D1 database.
const DATABASE: &str = "DB";
/// The secret holding the issuer's private key.
const ISSUER_KEY: &str = "ISSUER_KEY";
/// The secret the account numbers are transformed with.
const ACCOUNT_HMAC_KEY: &str = "ACCOUNT_HMAC_KEY";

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
        let secret = |name| {
            env.secret(name)
                .map(|secret| secret.to_string())
                .map_err(|_| Error::Internal("read its secrets"))
        };
        Issuer::from_secrets(&secret(ISSUER_KEY)?, &secret(ACCOUNT_HMAC_KEY)?)
    };
    handle(route, &body, issuer, &store, &FetchHttp, now, random).await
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
    async fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, HttpError> {
        let request_headers = Headers::new();
        for (name, value) in headers {
            request_headers.set(name, value).map_err(|_| HttpError)?;
        }
        let mut init = RequestInit::new();
        init.with_method(Method::Get).with_headers(request_headers);
        let request = Request::new_with_init(url, &init).map_err(|_| HttpError)?;
        let mut response = Fetch::Request(request)
            .send()
            .await
            .map_err(|_| HttpError)?;
        let status = response.status_code();
        let body = response.text().await.map_err(|_| HttpError)?;
        Ok(HttpResponse { status, body })
    }
}

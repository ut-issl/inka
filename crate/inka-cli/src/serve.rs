//! The `inka serve` command: the Web UI of one argument, on this machine.
//!
//! Confirming an argument is the reason this exists. A reviewer walks the DAG,
//! focuses a node or a namespace, reads the descriptions, and follows the
//! objective down to its evidence — none of which is reading a static picture,
//! and all of which happens in the browser. The server hands the browser the
//! bundle and the project's files; the page computes everything it shows with
//! the core built as Wasm, the code `inka review` runs (#446).
//!
//! The server keeps no state of its own and computes no page. Every snapshot
//! (`GET /api/files`) reads the files the core reads as they are then, so the
//! browser and the command line never disagree about what the repository
//! says, and an edit shows on the next load without a restart. A project that
//! does not check is handed over too: the page shows its findings.
//!
//! Started plainly, the server is read-only: the router answers `GET` and
//! offers no route that writes anything — neither to the argument, nor to
//! the records, nor to any other state.
//!
//! Started with an approver (`--as`), or on a loopback address on a device
//! with a valid certificate, whose reviewer is then the approver, it also
//! writes what a decision made in the page wrote (`POST /api/write`), and, with
//! the certificate, signs its records first (`POST /api/sign`). Four things
//! can change through it and nothing else: records of the session appended to
//! the reviewer's file, stored views, argument files, for the defeater a
//! decision adds, and the version of the policy a record on a part stores
//! beside the records. A fifth changes through a route of its own
//! (`POST /api/accounts`): the policy file, with the names in its roles
//! converted to accounts. That one the server computes itself, with the
//! function `inka policy accounts` runs, since the conversion reads the
//! network when it is asked to and the two must write the same file; the
//! page sends which roles and whether GitHub is asked, and no text. It does
//! so under conditions the router enforces rather than trusts the page to
//! respect:
//!
//! - the approver and the key are fixed here, at startup; a record of another
//!   reviewer, or one not signed by this key on a server that signs, is
//!   refused;
//! - a recording server listens on a loopback address only;
//! - a request must be addressed to this server by a name it answers to (its
//!   `Host`), so a foreign name pointed at the loopback address is refused;
//! - a write must come from a page this server served for this run: it
//!   carries the session token only such a page can read, and, where the
//!   browser says where the request comes from (`Origin`), that is this
//!   server;
//! - a write carries the state of the snapshot the decision was computed
//!   from, and is made only if that state still holds, the check and the
//!   write being one step among inka's own writes, which take the project's
//!   lock: a decision on content edited since, or beside a record another
//!   reviewer added since, writes nothing. An editor's save takes no lock, so
//!   one that lands between the check and the write, to a file the write
//!   does not replace, is not seen;
//! - a request that writes or signs states the version of inka the core of
//!   the page is built from, and is let through only when that is this
//!   server's own version: the page decides and the server does not decide
//!   again, so a page computing with the core of another version — one
//!   `--assets` serves, for one — would have this server write what another
//!   inka decided. A request that states another version, or none, as a
//!   bundle from before this check does, is refused with nothing written
//!   or signed. Reading is not held to it.
//!
//! A read-only server on a loopback address also answers only under its own
//! names, since what it serves is the argument; one that listens beyond this
//! machine is exposed on purpose and answers to any name.
//!
//! What the server does read and write runs on the runtime's blocking pool
//! rather than on the threads that accept connections.
//!
//! The bundle itself is compiled into the binary (see `build.rs`), so an
//! installed `inka` serves the viewer with nothing else on disk. `--assets`
//! points at a directory instead, for working on the viewer.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use inka_core::identity::Device;
use inka_core::project::version_mismatch;
use inka_core::storage::DiskText;
use inka_core::wire::{ReviewerSession, Session};
use tokio::net::TcpListener;
use tower_http::services::{ServeDir, ServeFile};

use crate::check::Outcome;
use crate::load::load_project_view;
use crate::render::printed;

mod files;

/// Path the viewer asks who the server records as.
const SESSION_PATH: &str = "/api/session";

/// Path a page reads the project's files from, in one snapshot, to compute
/// the page itself.
const FILES_PATH: &str = "/api/files";

/// Path a page reads one file of the project from: the image of a figure.
const FILE_PATH: &str = "/api/files/{*path}";

/// Path a page has the records it wrote signed at; routed only on a server
/// that signs.
const SIGN_PATH: &str = "/api/sign";

/// Path a page writes what a decision wrote to; routed only on a recording
/// server.
const WRITE_PATH: &str = "/api/write";

/// Path a page has the names in the roles of the policy converted to
/// accounts at; routed only on a recording server.
const ACCOUNTS_PATH: &str = "/api/accounts";

/// The largest body the write route takes. An argument file that takes a
/// defeater is sent whole, base64-encoded (4/3 of its size), with the JSON
/// around it; axum's default of 2 MiB would refuse a file of about 1.5 MiB.
/// 64 MiB takes an argument file of up to 48 MiB with room for the rest of
/// the write; the core sets no size of its own on an argument file.
const MAX_WRITE_BODY: usize = 64 * 1024 * 1024;

/// The port a browser leaves out of `Host` and `Origin`.
const DEFAULT_HTTP_PORT: u16 = 80;

/// Header a decision carries the session token in.
const TOKEN_HEADER: &str = "x-inka-session";

/// Header a request that writes or signs states the version of inka in:
/// the one the core the page computed with is built from.
const CORE_HEADER: &str = "x-inka-core";

/// The content security policy every response carries.
///
/// The page may hold a token that can write to the repository and a key that
/// signs, and it shows text its reviewer did not write. The viewer never
/// interprets that text as markup; this policy is the browser holding the
/// same line, should the viewer ever fail to. Nothing is allowed that the
/// bundle does not need, and what it needs comes from this server alone:
///
/// - `default-src 'none'`: whatever is not named below is refused — media,
///   frames, objects, workers and manifests among them. The bundle has
///   none of its own, so text that names one loads nothing.
/// - `script-src 'self' 'wasm-unsafe-eval'`: the bundle's own script file,
///   and the compiling of the core the bundle carries as WebAssembly, which
///   comes from this server too. No inline script, no event-handler
///   attribute, no `javascript:` destination and no `eval` of text:
///   `'wasm-unsafe-eval'` lets a module be compiled, and nothing else.
/// - `style-src 'self'`: the bundle's own style sheet. No `<style>` element
///   and no `style` attribute in markup; the positions the graph and the
///   previews set go through the style object of an element, which a policy
///   does not govern.
/// - `font-src 'self'`: the typeface vendored into the bundle.
/// - `img-src 'self'`: the image of a figure, a file of the project this
///   server answers with while its bytes have the digest the page asks by
///   (`GET /api/files/<path>`). The page shows it as an image element, and
///   an image from anywhere else is still refused.
/// - `connect-src 'self'`: the project's files, the session, the core's
///   module, and what the page has signed and written, on this server.
/// - `base-uri 'none'`, `form-action 'none'`, `frame-ancestors 'none'`: what
///   `default-src` does not cover. No `<base>` moves the bundle's relative
///   addresses, no form posts anywhere, and no other page frames this one.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
     style-src 'self'; \
     font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

/// The viewer bundle `build.rs` found at compile time, as `(path, bytes)`.
mod embedded {
    include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));
}

/// A viewer bundle held in memory: `(path, bytes)` pairs with `/`-separated
/// paths relative to the bundle root, `index.html` among them.
type Bundle = &'static [(&'static str, &'static [u8])];

/// Where the viewer bundle comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Assets {
    /// A directory on disk, named by `--assets`.
    Directory(PathBuf),
    /// The bundle compiled into this binary.
    Embedded(Bundle),
    /// No bundle at all: the page endpoint is still served.
    None,
}

/// Where to listen, and what to serve alongside the argument.
#[derive(Debug, Clone)]
pub struct Options {
    pub host: IpAddr,
    pub port: u16,
    /// Directory holding the built viewer bundle.
    pub assets: Option<PathBuf>,
    /// Who decisions are recorded as; `None` serves read-only.
    pub reviewer: Option<ReviewerOptions>,
}

/// What a server says of the defeaters of the source when it starts. A
/// read-only one writes nothing and warns of those that are not registered
/// and of the places a hold does not reach. One that records says nothing:
/// the page starts the session itself, with the core in the browser, and
/// has the server sign and write what the start wrote.
fn defeaters_at_start(project_dir: &Path, reviewer: Option<&ReviewerOptions>) -> Vec<String> {
    if reviewer.is_some() {
        return Vec::new();
    }
    {
        let missing = match crate::review::unregistered(project_dir) {
            Ok(missing) => missing,
            Err(message) => {
                return vec![format!(
                    "warning: which defeaters are registered is not known: {message}"
                )];
            }
        };
        let mut warnings = Vec::new();
        if !missing.is_empty() {
            let count = match missing.len() {
                1 => "1 defeater is".to_owned(),
                count => format!("{count} defeaters are"),
            };
            warnings.push(format!(
                "warning: {count} not registered: {}; a read-only server writes nothing: start \
                 `inka review`, or `inka serve` with --as and open its page, to register them",
                missing.join(", ")
            ));
        }
        // What a session covers, said as `inka check` says it. A store that
        // does not read was said above.
        if let Ok(places) = crate::review::uncovered(project_dir) {
            for place in places {
                let gap = &place.gap;
                let what = format!(
                    "warning: hold {} does not cover {}:{} under {}",
                    gap.hold,
                    gap.kind.name(),
                    gap.node,
                    gap.listers.join(", ")
                );
                // A place no session can cover is said with what a person
                // can do instead.
                warnings.push(if place.text_not_stored {
                    format!("{what}: {}", place.remedy())
                } else {
                    format!(
                        "{what}; a read-only server writes nothing: start `inka review`, or \
                         `inka serve` with --as and open its page, to cover it"
                    )
                });
            }
        }
        warnings
    }
}

/// The identity a recording server records under: the reviewer `--as`
/// gives, or the certificate on the device, which also signs.
#[derive(Debug, Clone)]
pub struct ReviewerOptions {
    /// Who is reviewing; records append to `records/<approver>.jsonl`.
    pub approver: String,
    /// The key and the certificate every record is signed with, whose
    /// reviewer is `approver`; `None` writes unsigned records.
    pub device: Option<Device>,
}

/// What a recording server holds for the length of its run.
#[derive(Debug)]
struct Recording {
    approver: String,
    /// What every record is signed with, if anything.
    device: Option<Device>,
    /// Proof a request comes from a page served for this run.
    token: String,
    /// The names this server answers to, as a `Host` header spells them.
    hosts: Vec<String>,
}

impl Recording {
    /// A recording session on the address the server bound, under a token no
    /// earlier run had.
    fn new(reviewer: &ReviewerOptions, bound: SocketAddr) -> io::Result<Self> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
        let token = bytes.iter().fold(String::new(), |mut token, byte| {
            // Writing to a `String` cannot fail.
            let _ = write!(token, "{byte:02x}");
            token
        });
        Ok(Self {
            approver: reviewer.approver.clone(),
            device: reviewer.device.clone(),
            token,
            hosts: loopback_hosts(bound),
        })
    }

    fn session(&self) -> ReviewerSession {
        ReviewerSession {
            approver: self.approver.clone(),
            display_name: self
                .device
                .as_ref()
                .map(|device| device.signer().display_name().to_owned()),
            token: self.token.clone(),
            certificate: self
                .device
                .as_ref()
                .and_then(|device| device.certificate_line().ok()),
        }
    }
}

/// Every spelling of a loopback server bound to `bound` that a browser may
/// put in `Host`: the address it was bound to — any of `127.0.0.0/8` is
/// loopback, not only `127.0.0.1` — and the usual names for the local machine.
/// On the default HTTP port a browser leaves the port out, so those spellings
/// are answered to as well.
fn loopback_hosts(bound: SocketAddr) -> Vec<String> {
    let bound_name = match bound.ip() {
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => format!("[{address}]"),
    };
    let mut names = vec![
        bound_name,
        "127.0.0.1".to_owned(),
        "localhost".to_owned(),
        "[::1]".to_owned(),
    ];
    names.dedup();
    let port = bound.port();
    let mut hosts: Vec<String> = names.iter().map(|name| format!("{name}:{port}")).collect();
    if port == DEFAULT_HTTP_PORT {
        hosts.extend(names);
    }
    hosts
}

/// What every handler reads: the project, and the recording session if any.
#[derive(Debug, Clone)]
struct App {
    project_dir: PathBuf,
    recording: Option<Arc<Recording>>,
    /// The names a read-only server bound to a loopback address answers to,
    /// as a `Host` header spells them; `None` for one that listens beyond
    /// this machine, which answers to any name it is reached by. A recording
    /// server keeps its names in [`Recording`].
    hosts: Option<Vec<String>>,
}

/// Runs `inka serve` against `project_dir` until the process is interrupted.
///
/// The project is loaded once before the socket is bound, only to tell the
/// operator what the page will say: findings go to `err` as `inka check`
/// prints them. The server comes up either way, because fixing the project
/// and reloading the page is how the findings go away.
///
/// # Errors
///
/// Propagates any I/O error from writing diagnostics, from binding the socket,
/// or from the server itself.
pub fn run(
    project_dir: &Path,
    options: &Options,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    // A project of another version is not one to serve findings for: no edit
    // of the argument makes this inka the right one, so stop before listening.
    if let Some(mismatch) = version_mismatch(project_dir, &DiskText) {
        writeln!(err, "error: {}", printed(&mismatch.to_string()))?;
        return Ok(Outcome::Failed);
    }

    // The directory records go to, and the file in it that is the
    // reviewer's, which may spell their name in another case.
    let store = load_project_view(project_dir, err, color)?.map(|_| {
        let file = options.reviewer.as_ref().map(|reviewer| {
            inka_core::records::file_stem(
                &inka_core::records::store_dir(project_dir),
                &reviewer.approver,
            )
        });
        (inka_core::records::RECORDS_DIR, file)
    });
    if store.is_none() {
        writeln!(
            err,
            "warning: the project does not check; the page shows these findings until it does"
        )?;
    }

    let assets = match resolve_assets(options.assets.as_deref(), embedded::WEB_ASSETS) {
        Ok(assets) => assets,
        Err(message) => {
            writeln!(err, "error: {}", printed(&message))?;
            return Ok(Outcome::Failed);
        }
    };
    if assets == Assets::None {
        writeln!(
            err,
            "warning: this inka was built without the viewer bundle; serving {FILES_PATH} only \
             (run `npm run core` and `npm run build` in `web/` and rebuild inka, or pass --assets)"
        )?;
    }

    if options.reviewer.is_some() && !options.host.is_loopback() {
        writeln!(
            err,
            "error: a server that records decisions listens on a loopback address only; \
             drop --as to serve `{}` read-only",
            options.host
        )?;
        return Ok(Outcome::Failed);
    }

    let address = SocketAddr::new(options.host, options.port);
    let project_dir = project_dir.to_path_buf();
    let reviewer = options.reviewer.clone();

    // Multi-threaded, so a slow asset read does not stall the page endpoint.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let listener = TcpListener::bind(address).await?;
        let bound = listener.local_addr()?;
        // The session needs the port that was actually bound, which `--port 0`
        // only settles here.
        let recording = match &reviewer {
            Some(reviewer) => Some(Arc::new(Recording::new(reviewer, bound)?)),
            None => None,
        };
        // A session registers, when it starts, every defeater the source
        // has and the records do not. A read-only server writes nothing,
        // and says which are missing. This comes after the address is
        // bound and the session is made: a server that cannot start has
        // opened no session, and writes nothing.
        if store.is_some() {
            for line in defeaters_at_start(&project_dir, reviewer.as_ref()) {
                writeln!(err, "{}", printed(&line))?;
            }
        }
        if let Some(recording) = &recording {
            // Whether the records are signed is said, since a server
            // started without `--as` records only because they are.
            let signed = if recording.device.is_some() {
                ", signed with the certificate on this device"
            } else {
                ""
            };
            match &store {
                Some((store, Some(file))) => writeln!(
                    err,
                    "inka serve: recording decisions as `{}` in {store}/{file}.jsonl{signed}",
                    recording.approver
                )?,
                _ => writeln!(
                    err,
                    "inka serve: recording decisions as `{}`{signed}",
                    recording.approver
                )?,
            }
        }
        let hosts = bound.ip().is_loopback().then(|| loopback_hosts(bound));
        let app = router(
            App {
                project_dir,
                recording,
                hosts,
            },
            assets,
        );
        writeln!(err, "inka serve: http://{bound}")?;
        err.flush()?;
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
    })?;

    Ok(Outcome::Ok)
}

/// Builds the router: the API, then the viewer bundle behind it.
///
/// Without a recording session every route is a `get`, so any other method
/// is refused with 405 by the router itself rather than by a check someone
/// has to remember to write. With one, the single `post` is added and the
/// whole API sits behind [`guard`].
///
/// Every response leaves under [`CONTENT_SECURITY_POLICY`], wherever the
/// bundle comes from and whatever was asked for: the policy is set on the
/// router, not by each handler.
fn router(app: App, assets: Assets) -> Router {
    routes(app, assets).layer(middleware::map_response(with_content_security_policy))
}

/// Sets the policy on a response, replacing any it already names but the
/// one a file of the project is answered under
/// ([`files::PROJECT_FILE_POLICY`], [`files::PROJECT_SVG_POLICY`]), which
/// lets the file do less than a page of the bundle.
async fn with_content_security_policy(mut response: Response) -> Response {
    let stricter = response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .is_some_and(|policy| {
            policy == files::PROJECT_FILE_POLICY || policy == files::PROJECT_SVG_POLICY
        });
    if !stricter {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CONTENT_SECURITY_POLICY),
        );
    }
    response
}

fn routes(app: App, assets: Assets) -> Router {
    let api = Router::new()
        .route(SESSION_PATH, get(session))
        .route(FILES_PATH, get(files::files))
        .route(FILE_PATH, get(files::file));
    let api = match &app.recording {
        Some(recording) => {
            let api = api.route(
                WRITE_PATH,
                post(files::write).layer(DefaultBodyLimit::max(MAX_WRITE_BODY)),
            );
            // The conversion carries the state of the snapshot, as a write
            // does, and nothing larger.
            let api = api.route(
                ACCOUNTS_PATH,
                post(files::accounts).layer(DefaultBodyLimit::max(MAX_WRITE_BODY)),
            );
            // Only a server that holds a key signs.
            let api = if recording.device.as_ref().is_some_and(Device::signs) {
                api.route(SIGN_PATH, post(files::sign))
            } else {
                api
            };
            api.layer(middleware::from_fn_with_state(recording.clone(), guard))
        }
        // A read-only server on a loopback address serves the argument to
        // whatever names it: a foreign name resolved to the loopback address
        // would be same-origin with itself and read the project. It answers
        // only to its own names, as a recording server does.
        None => match &app.hosts {
            Some(hosts) => api.layer(middleware::from_fn_with_state(
                Arc::new(hosts.clone()),
                addressed_guard,
            )),
            None => api,
        },
    };
    let argument = api.with_state(app);

    match assets {
        // Unknown paths fall back to the bundle's entry point, so the viewer
        // keeps working if it ever routes in the browser.
        Assets::Directory(directory) => argument.fallback_service(
            ServeDir::new(&directory).fallback(ServeFile::new(directory.join("index.html"))),
        ),
        Assets::Embedded(bundle) => {
            argument.fallback(move |uri: Uri| async move { embedded_file(bundle, &uri) })
        }
        Assets::None => argument.fallback(missing_bundle),
    }
}

/// Says who the server records as, or that it does not record.
async fn session(State(app): State<App>) -> Response {
    let session = Session {
        reviewer: app.recording.as_deref().map(Recording::session),
        inka_version: Some(inka_core::version().to_owned()),
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(session)).into_response()
}

/// Lets a request through to a recording server's API only if it is
/// addressed to this server, and lets a request that is not a read through
/// only if it comes from one of this server's own pages and that page
/// computes with the core of this server's version.
///
/// The `Host` check is what defeats a foreign name resolved to the loopback
/// address: such a page is same-origin with itself and could otherwise read
/// the session, token included. The token and the `Origin` check are what
/// stop another site open in the same browser from posting a decision. The
/// version is looked at last, so that only one of this server's own pages
/// is told which inka this is.
async fn guard(State(recording): State<Arc<Recording>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if !addressed_here(headers, &recording.hosts) {
        return refuse("this request is not addressed to this server");
    }
    if request.method() != Method::GET {
        if !(from_own_page(headers, &recording.hosts) && carries(headers, &recording.token)) {
            return refuse(
                "this request does not come from a page this server served for this run",
            );
        }
        if let Some(refusal) = other_core(headers, inka_core::version()) {
            return refusal;
        }
    }
    next.run(request).await
}

/// Why a request that writes or signs is refused for the core of its page.
#[derive(Debug, serde::Serialize)]
struct OtherCore {
    /// What kind of refusal this is, for the page to tell it from every
    /// other answer: always `core_version`.
    refused: &'static str,
    /// The sentence the page shows.
    message: String,
    /// The version the request stated; `null` when it stated none.
    core: Option<String>,
    /// The version of this server.
    server: &'static str,
}

/// The refusal of a request whose page does not compute with the core of
/// `server`, the version of this inka; `None` for one that does.
///
/// The server writes what the page decided and does not decide again
/// (`web-ui.md`, Foundation), so the decision must have been made by this
/// inka's core: the two versions are compared as texts, whole, a
/// pre-release tag included, as `[project] inka-version` is compared with
/// the inka that runs. A request that states no version is from a bundle
/// that does not say which core it carries, and is refused as well.
fn other_core(headers: &HeaderMap, server: &'static str) -> Option<Response> {
    let stated = headers
        .get(CORE_HEADER)
        .and_then(|version| version.to_str().ok())
        .filter(|version| !version.is_empty());
    if stated == Some(server) {
        return None;
    }
    let rule = "a recording server writes only what a page computing with the core of its own \
                version decided; nothing was written";
    let message = match stated {
        Some(core) => format!(
            "this page computes with the core of inka {core}, and this server is inka {server}: \
             {rule}. Load the page again from this server, or record with inka {core}"
        ),
        None => format!(
            "this page does not say which version of inka its core is of, and this server is \
             inka {server}: {rule}. Load the page again from this server"
        ),
    };
    Some(
        (
            StatusCode::FORBIDDEN,
            Json(OtherCore {
                refused: "core_version",
                message,
                core: stated.map(str::to_owned),
                server,
            }),
        )
            .into_response(),
    )
}

/// Lets a request through to a read-only server's API only if it is
/// addressed to this server, by one of `hosts`.
async fn addressed_guard(
    State(hosts): State<Arc<Vec<String>>>,
    request: Request,
    next: Next,
) -> Response {
    if !addressed_here(request.headers(), &hosts) {
        return refuse("this request is not addressed to this server");
    }
    next.run(request).await
}

fn refuse(reason: &'static str) -> Response {
    (StatusCode::FORBIDDEN, reason).into_response()
}

/// Whether the `Host` header is one of the names this server answers to.
fn addressed_here(headers: &HeaderMap, hosts: &[String]) -> bool {
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .is_some_and(|host| hosts.iter().any(|known| known.eq_ignore_ascii_case(host)))
}

/// Whether the browser, where it says which page sent the request, names one
/// of this server's. A request without `Origin` is left to the token.
fn from_own_page(headers: &HeaderMap, hosts: &[String]) -> bool {
    match headers.get(header::ORIGIN) {
        None => true,
        Some(origin) => origin.to_str().is_ok_and(|origin| {
            hosts
                .iter()
                .any(|host| origin.eq_ignore_ascii_case(&format!("http://{host}")))
        }),
    }
}

/// Whether the request carries the session token, compared without stopping
/// at the first difference.
fn carries(headers: &HeaderMap, token: &str) -> bool {
    let Some(sent) = headers.get(TOKEN_HEADER) else {
        return false;
    };
    let (sent, token) = (sent.as_bytes(), token.as_bytes());
    sent.len() == token.len()
        && sent
            .iter()
            .zip(token)
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// Answers a path from the embedded bundle, with the entry point standing in
/// for `/` and for anything the bundle does not have, as the directory
/// variant does.
fn embedded_file(bundle: Bundle, uri: &Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let found = lookup(bundle, path).or_else(|| lookup(bundle, "index.html"));
    match found {
        Some((path, bytes)) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, content_type(path))],
            bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The bundle entry at `path`, if any.
fn lookup(bundle: Bundle, path: &str) -> Option<(&'static str, &'static [u8])> {
    bundle.iter().copied().find(|(name, _)| *name == path)
}

/// The media type a file of the bundle is served as, from its extension.
fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Answer for every non-argument path when no bundle was found.
///
/// Explaining the gap beats serving a blank page: the argument is being served
/// correctly, only the viewer that renders it is absent.
async fn missing_bundle() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(format!(
            "<h1>inka serve</h1><p>This inka was built without the viewer bundle. \
             Build it with <code>npm run core</code> and <code>npm run build</code> in <code>web/</code> and rebuild inka, \
             or start the server with <code>--assets &lt;DIR&gt;</code>.</p>\
             <p>The project's files are being served at <code>{FILES_PATH}</code>.</p>"
        )),
    )
}

/// Resolves where the bundle comes from.
///
/// An explicit `--assets` that is not a directory is an error: the operator
/// asked for something specific, and silently serving nothing would hide the
/// typo. Otherwise the embedded bundle is used, and its absence (a build
/// without `web-dist/`) is allowed, because the page endpoint is useful on
/// its own.
fn resolve_assets(explicit: Option<&Path>, embedded: Bundle) -> Result<Assets, String> {
    match explicit {
        Some(directory) if directory.is_dir() => Ok(Assets::Directory(directory.to_path_buf())),
        Some(directory) => Err(format!("no viewer bundle at `{}`", directory.display())),
        None if embedded.is_empty() => Ok(Assets::None),
        None => Ok(Assets::Embedded(embedded)),
    }
}

/// Resolves when the process is asked to stop, so the socket closes cleanly.
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::{Body, to_bytes};
    use axum::http::{Method, Request};
    use tower::ServiceExt;

    use inka_core::wire::{DecisionRequest, DecisionResponse};
    use ssh_key::encoding::base64::{Base64, Encoding as _};

    /// The names a page asks for its page, a decision and a preview by. The
    /// server routes none of them: the page computes each with the core in
    /// the browser, from the files the server hands over, and has the server
    /// sign and write. [`through_the_page`] plays that part with the native
    /// core, which the Wasm build answers the same bytes as.
    const PAGE_PATH: &str = "/api/page";
    const DECISIONS_PATH: &str = "/api/decisions";
    const PREVIEW_PATH: &str = "/api/preview";

    /// A response of `status` with `body` as JSON, never cached.
    fn json_response(status: StatusCode, body: &impl serde::Serialize) -> axum::response::Response {
        (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
    }

    /// What a page does when asked for its page, a decision or a preview:
    /// it reads the snapshot and the session with `headers`, computes with
    /// the core, and, for a decision that was recorded, has the server sign
    /// and write what it wrote. `None` for any other path, which the server
    /// answers itself.
    #[expect(
        clippy::too_many_lines,
        reason = "a page's requests, in the order it makes them, read best as one"
    )]
    async fn through_the_page(
        app: &Router,
        method: &Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Option<axum::response::Response> {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let asked = match route {
            PAGE_PATH => *method == Method::GET,
            DECISIONS_PATH | PREVIEW_PATH => *method == Method::POST,
            _ => false,
        };
        if !asked {
            return None;
        }
        // Who the server records as, and its certificate when it signs.
        let session = to_bytes(
            raw(app.clone(), Method::GET, SESSION_PATH, headers, None)
                .await
                .into_body(),
            usize::MAX,
        )
        .await
        .expect("the session reads");
        let session: serde_json::Value = serde_json::from_slice(&session).unwrap_or_default();
        let reviewer = &session["reviewer"];
        let approver = reviewer["approver"].as_str().map(str::to_owned);
        let certificate = reviewer["certificate"].as_str().map(str::to_owned);
        if route != PAGE_PATH && (approver.is_none() || *method != Method::POST) {
            // A page offers no decision and no preview where nothing records:
            // what it would send is what the server is asked.
            return Some(raw(app.clone(), method.clone(), WRITE_PATH, headers, body).await);
        }
        let snapshot = raw(app.clone(), Method::GET, FILES_PATH, headers, None).await;
        if snapshot.status() != StatusCode::OK {
            return Some(snapshot);
        }
        let snapshot: serde_json::Value = serde_json::from_slice(
            &to_bytes(snapshot.into_body(), usize::MAX)
                .await
                .expect("the snapshot reads"),
        )
        .expect("the snapshot is JSON");
        let files: inka_core::files::Files = snapshot["files"]
            .as_object()
            .expect("the files of a snapshot")
            .iter()
            .map(|(path, content)| {
                (
                    path.clone(),
                    Base64::decode_vec(content.as_str().expect("base64")).expect("base64"),
                )
            })
            .collect();
        let issuers = inka_core::identity::Issuers::shipped();
        let certified_as = certificate.as_deref().map(|certificate| {
            inka_core::identity::certified_signer(certificate, issuers)
                .expect("the server's certificate holds")
        });
        match route {
            PAGE_PATH => {
                let choice = match choice_of(query) {
                    Ok(choice) => choice,
                    Err(message) => {
                        return Some((StatusCode::BAD_REQUEST, message).into_response());
                    }
                };
                let reviewing = match (&certified_as, approver.as_deref()) {
                    (Some(signer), _) => Some(inka_core::counting::Reviewing::signed(signer)),
                    (None, Some(approver)) => {
                        Some(inka_core::counting::Reviewing::unsigned(approver))
                    }
                    (None, None) => None,
                };
                let mut page = serde_json::to_value(
                    inka_core::files::page(&files, reviewing, issuers, &choice).expect("inside"),
                )
                .expect("a page is JSON");
                if page["kind"] == "argument" {
                    page["project"] = snapshot["project"].clone();
                }
                Some(json_response(StatusCode::OK, &page))
            }
            PREVIEW_PATH => {
                let Ok(request) = serde_json::from_str::<inka_core::wire::PreviewRequest>(
                    body.unwrap_or_default(),
                ) else {
                    return Some(StatusCode::UNPROCESSABLE_ENTITY.into_response());
                };
                Some(json_response(
                    StatusCode::OK,
                    &inka_core::files::preview(&files, &request).expect("inside"),
                ))
            }
            _ => {
                let Ok(request) = serde_json::from_str::<DecisionRequest>(body.unwrap_or_default())
                else {
                    return Some(StatusCode::UNPROCESSABLE_ENTITY.into_response());
                };
                let approver = approver.expect("a recording session");
                let device = certificate.as_deref().map(|certificate| {
                    Device::certified(
                        inka_core::identity::certificate_of(certificate, issuers)
                            .expect("the certificate holds"),
                        issuers,
                        u64::try_from(jiff::Timestamp::now().as_second()).expect("after 1970"),
                    )
                    .expect("the certificate is valid now")
                });
                let decided = inka_core::files::decide(
                    &files,
                    &approver,
                    request,
                    crate::review::now(),
                    issuers,
                    device.as_ref(),
                )
                .expect("inside");
                let status = match &decided.response {
                    DecisionResponse::Recorded { .. } => StatusCode::OK,
                    DecisionResponse::Changed => StatusCode::CONFLICT,
                    DecisionResponse::Refused { .. } => StatusCode::UNPROCESSABLE_ENTITY,
                    DecisionResponse::Failed { .. } => StatusCode::INTERNAL_SERVER_ERROR,
                };
                if status != StatusCode::OK || decided.writes.is_empty() {
                    return Some(json_response(status, &decided.response));
                }
                let mut writes = decided.writes.clone();
                if device.is_some() {
                    for (path, content) in &decided.writes {
                        let Some(before) = path
                            .strip_suffix(".jsonl")
                            .map(|_| files.get(path).cloned().unwrap_or_default())
                        else {
                            continue;
                        };
                        let appended = std::str::from_utf8(&content[before.len()..])
                            .expect("UTF-8")
                            .lines()
                            .collect::<Vec<_>>();
                        let signed = raw(
                            app.clone(),
                            Method::POST,
                            SIGN_PATH,
                            headers,
                            Some(&serde_json::json!({ "records": appended }).to_string()),
                        )
                        .await;
                        if signed.status() != StatusCode::OK {
                            return Some(signed);
                        }
                        let signed: serde_json::Value = serde_json::from_slice(
                            &to_bytes(signed.into_body(), usize::MAX)
                                .await
                                .expect("read"),
                        )
                        .expect("JSON");
                        let mut content = before.clone();
                        for line in signed["records"].as_array().expect("records") {
                            content.extend_from_slice(line.as_str().expect("a line").as_bytes());
                            content.push(b'\n');
                        }
                        writes.insert(path.clone(), content);
                    }
                }
                let written = raw(
                    app.clone(),
                    Method::POST,
                    WRITE_PATH,
                    headers,
                    Some(&write_body(&snapshot, &writes)),
                )
                .await;
                Some(match written.status() {
                    StatusCode::OK => json_response(StatusCode::OK, &decided.response),
                    StatusCode::CONFLICT => {
                        json_response(StatusCode::CONFLICT, &DecisionResponse::Changed)
                    }
                    _ => written,
                })
            }
        }
    }

    /// What a page does when it opens on a recording server: it reads the
    /// session and the snapshot, starts the session with the core on the
    /// snapshot, has the server sign what the start wrote when the server
    /// signs, and writes it on the snapshot's state. The start, with what
    /// the server answered to the write; `None` when nothing was written.
    async fn start_through_the_page(
        app: &Router,
    ) -> (inka_core::files::Started, Option<StatusCode>) {
        let headers = OWN_PAGE;
        let json = |response: axum::response::Response| async move {
            serde_json::from_slice::<serde_json::Value>(
                &to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("the body reads"),
            )
            .expect("JSON")
        };
        let session = json(raw(app.clone(), Method::GET, SESSION_PATH, &headers, None).await).await;
        let approver = session["reviewer"]["approver"]
            .as_str()
            .expect("a recording server")
            .to_owned();
        let certificate = session["reviewer"]["certificate"]
            .as_str()
            .map(str::to_owned);
        let snapshot = json(raw(app.clone(), Method::GET, FILES_PATH, &headers, None).await).await;
        let files: inka_core::files::Files = snapshot["files"]
            .as_object()
            .expect("the files of a snapshot")
            .iter()
            .map(|(path, content)| {
                (
                    path.clone(),
                    Base64::decode_vec(content.as_str().expect("base64")).expect("base64"),
                )
            })
            .collect();
        let issuers = inka_core::identity::Issuers::shipped();
        let device = certificate.as_deref().map(|certificate| {
            Device::certified(
                inka_core::identity::certificate_of(certificate, issuers)
                    .expect("the certificate holds"),
                issuers,
                u64::try_from(jiff::Timestamp::now().as_second()).expect("after 1970"),
            )
            .expect("the certificate is valid now")
        });
        let started = inka_core::files::start(
            &files,
            &approver,
            &crate::review::now(),
            issuers,
            device.as_ref(),
        )
        .expect("inside");
        if started.writes.is_empty() {
            return (started, None);
        }
        let mut writes = started.writes.clone();
        if device.is_some() {
            for (path, content) in &started.writes {
                if !path.starts_with("records/") || path.starts_with("records/views/") {
                    continue;
                }
                let before = files.get(path).cloned().unwrap_or_default();
                let appended: Vec<&str> = std::str::from_utf8(&content[before.len()..])
                    .expect("UTF-8")
                    .lines()
                    .collect();
                let signed = raw(
                    app.clone(),
                    Method::POST,
                    SIGN_PATH,
                    &headers,
                    Some(&serde_json::json!({ "records": appended }).to_string()),
                )
                .await;
                assert_eq!(signed.status(), StatusCode::OK, "the server signs");
                let signed = json(signed).await;
                let mut content = before;
                for line in signed["records"].as_array().expect("records") {
                    content.extend_from_slice(line.as_str().expect("a line").as_bytes());
                    content.push(b'\n');
                }
                writes.insert(path.clone(), content);
            }
        }
        let written = raw(
            app.clone(),
            Method::POST,
            WRITE_PATH,
            &headers,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;
        (started, Some(written.status()))
    }

    /// The queue choice of a page's query, as `inka review` names its parts:
    /// each value a list separated by commas, as
    /// `state=on-hold,blocked&namespace=power&order=id`.
    fn choice_of(query: &str) -> Result<inka_core::queue::QueueChoice, String> {
        let mut states = Vec::new();
        let mut tags = Vec::new();
        let mut namespaces = Vec::new();
        let mut order = inka_core::queue::QueueOrder::default();
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let value = value
                .replace("%3A", ":")
                .replace("%23", "#")
                .replace("%2C", ",");
            let list = value
                .split(',')
                .filter(|part| !part.is_empty())
                .map(str::to_owned);
            match key {
                "state" => {
                    for state in list {
                        states.push(state.parse()?);
                    }
                }
                "tag" => tags.extend(list),
                "namespace" => namespaces.extend(list),
                "order" => order = value.parse()?,
                _ => {}
            }
        }
        Ok(inka_core::queue::QueueChoice::new(
            states,
            &tags,
            &namespaces,
            order,
        ))
    }

    /// Sends one request to the server itself.
    async fn raw(
        app: Router,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> axum::response::Response {
        let mut request = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(Body::from(body.unwrap_or_default().to_owned()))
            .expect("the test request should build");
        app.oneshot(request)
            .await
            .expect("the router should answer")
    }

    /// A project of one accepted-by-nobody objective over one fiat.
    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest is written");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory is created");
        write_argument(dir.path(), "the claim");
        dir
    }

    fn write_argument(dir: &Path, claim: &str) {
        std::fs::write(
            dir.join("argument/a.inka"),
            format!(
                "objective root {{\n    ```\n    {claim}\n    ```\n    supporters:\n        leaf\n}}\n\n\
                 fiat leaf {{\n    ```\n    given\n    ```\n}}\n"
            ),
        )
        .expect("the argument is written");
    }

    /// A router over a directory that holds no project; enough for the routes
    /// that never read one.
    fn bundle_router(assets: Assets) -> Router {
        read_only(Path::new("no/such/project"), assets)
    }

    /// A read-only server over `project_dir`.
    fn read_only(project_dir: &Path, assets: Assets) -> Router {
        router(
            App {
                project_dir: project_dir.to_path_buf(),
                recording: None,
                hosts: None,
            },
            assets,
        )
    }

    async fn page_of_at(app: Router, path: &str) -> serde_json::Value {
        let response = call(app, Method::GET, path).await;
        serde_json::from_str(&body_of(response).await).expect("the page is JSON")
    }

    async fn page_of(app: Router) -> serde_json::Value {
        let response = call(app, Method::GET, PAGE_PATH).await;
        serde_json::from_str(&body_of(response).await).expect("the page is JSON")
    }

    /// A bundle standing in for a built viewer.
    const BUNDLE: Bundle = &[
        ("index.html", b"<title>inka</title>"),
        ("assets/app.js", b"console.log('inka')"),
    ];

    /// Sends one request through the router and returns the response.
    async fn call(app: Router, method: Method, path: &str) -> axum::response::Response {
        if let Some(answer) = through_the_page(&app, &method, path, &[], None).await {
            return answer;
        }
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .expect("the test request should build");
        app.oneshot(request)
            .await
            .expect("the router should answer")
    }

    async fn body_of(response: axum::response::Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body should read");
        String::from_utf8(bytes.to_vec()).expect("the body should be UTF-8")
    }

    #[tokio::test]
    async fn serves_the_page_as_json_that_is_never_cached() {
        // Arrange
        let dir = project();
        let app = read_only(dir.path(), Assets::None);

        // Act
        let response = call(app, Method::GET, PAGE_PATH).await;

        // Assert
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .expect("the endpoint should declare its type"),
            "application/json"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .expect("the endpoint should say how long the answer holds"),
            "no-store"
        );
        let page: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the page is JSON");
        assert_eq!(page["kind"], "argument");
        assert_eq!(page["roots"][0], "root");
    }

    #[tokio::test]
    async fn the_page_names_its_project_the_same_on_every_run_and_apart_from_others() {
        // Arrange: two projects, the first served by two servers in turn.
        let first = project();
        let second = project();

        // Act
        let once = page_of(read_only(first.path(), Assets::None)).await;
        let again = page_of(read_only(first.path(), Assets::None)).await;
        let other = page_of(read_only(second.path(), Assets::None)).await;

        // Assert
        let id = once["project"]
            .as_str()
            .expect("the page names its project");
        assert_eq!(id.len(), 16, "{id}");
        assert_eq!(again["project"], once["project"]);
        assert_ne!(other["project"], once["project"]);
    }

    #[tokio::test]
    async fn a_request_chooses_how_the_queue_is_narrowed_and_ordered() {
        // Arrange
        let dir = project();
        let app = read_only(dir.path(), Assets::None);

        // Act
        let plain = page_of(app.clone()).await;
        let by_id = page_of_at(app.clone(), &format!("{PAGE_PATH}?order=id")).await;
        let blocked = page_of_at(app.clone(), &format!("{PAGE_PATH}?state=blocked")).await;
        let refused = call(app, Method::GET, &format!("{PAGE_PATH}?state=stale")).await;

        // Assert: the default page says nothing of a choice; a chosen one
        // says what was chosen and how large the whole queue is.
        assert!(plain.get("listing").is_none(), "{plain}");
        assert_eq!(by_id["listing"]["order"], "id");
        assert_eq!(by_id["listing"]["filters"], false);
        assert_eq!(blocked["listing"]["filters"], true);
        assert_eq!(blocked["listing"]["whole_targets"], 2);
        assert_eq!(blocked["queue"]["walk"], serde_json::json!([]));
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        assert!(body_of(refused).await.contains("not-accepted"));
    }

    #[tokio::test]
    async fn a_query_lists_each_kind_separated_by_commas_and_names_the_root_with_colons() {
        // Arrange
        let dir = project();
        let app = read_only(dir.path(), Assets::None);
        let listing = |page: serde_json::Value| page["listing"].clone();

        // Act
        let several = listing(
            page_of_at(
                app.clone(),
                &format!("{PAGE_PATH}?state=,on-hold,,blocked,"),
            )
            .await,
        );
        let root = listing(page_of_at(app.clone(), &format!("{PAGE_PATH}?namespace=::")).await);
        let tags =
            listing(page_of_at(app.clone(), &format!("{PAGE_PATH}?tag=%23mass,power")).await);
        let order = call(app, Method::GET, &format!("{PAGE_PATH}?order=top-down")).await;

        // Assert: empty entries are left out, `::` is the root, a tag loses
        // its `#`, and an order that does not exist is refused.
        assert_eq!(several["states"], serde_json::json!(["on-hold", "blocked"]));
        assert_eq!(root["namespaces"], serde_json::json!([""]));
        assert_eq!(tags["tags"], serde_json::json!(["mass", "power"]));
        assert_eq!(order.status(), StatusCode::BAD_REQUEST);
        assert!(body_of(order).await.contains("roots-down"));
    }

    #[tokio::test]
    async fn an_edit_shows_on_the_next_request_without_a_restart() {
        // Arrange: one router, kept across the edit.
        let dir = project();
        let app = read_only(dir.path(), Assets::None);
        let description = |page: &serde_json::Value| {
            page["nodes"]
                .as_array()
                .expect("a page lists its nodes")
                .iter()
                .find(|node| node["id"] == "root")
                .expect("the root is listed")["local"]["description"]
                .clone()
        };
        let before = page_of(app.clone()).await;

        // Act
        write_argument(dir.path(), "the claim, reworded");
        let after = page_of(app).await;

        // Assert
        assert_eq!(description(&before), "the claim");
        assert_eq!(description(&after), "the claim, reworded");
    }

    #[tokio::test]
    async fn a_recorded_acceptance_shows_on_the_next_request() {
        // Arrange
        let dir = project();
        let app = read_only(dir.path(), Assets::None);
        let before = page_of(app.clone()).await;
        let hash = before["nodes"][0]["view_hash"]
            .as_str()
            .expect("the leaf can be approved");

        // Act: a record appended by anything else, here through the core.
        let response = inka_core::wire::decide(
            dir.path(),
            "iwata",
            inka_core::wire::DecisionRequest {
                target: Some("leaf".to_owned()),
                view_hash: Some(hash.to_owned()),
                side: Some(inka_core::graph::Side::Pro),
                decision: inka_core::wire::DecisionData::Accept {
                    comment: None,
                    until: None,
                },
            },
            "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            inka_core::identity::Issuers::shipped(),
            None,
        );
        assert!(
            matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
            "{response:?}"
        );
        let after = page_of(app).await;

        // Assert
        assert_eq!(before["established"], 0);
        assert_eq!(after["established"], 1);
    }

    #[tokio::test]
    async fn a_project_that_fails_the_check_is_answered_with_its_findings() {
        // Arrange
        let dir = project();
        std::fs::write(dir.path().join("argument/a.inka"), "fiat leaf {\n")
            .expect("the argument is broken");
        let app = read_only(dir.path(), Assets::None);

        // Act
        let broken = page_of(app.clone()).await;
        write_argument(dir.path(), "the claim");
        let fixed = page_of(app).await;

        // Assert: findings as data, and the same server presents the fix.
        assert_eq!(broken["kind"], "rejected");
        assert_eq!(broken["findings"][0]["severity"], "error");
        assert_eq!(broken["findings"][0]["location"]["line"], 1);
        assert_eq!(fixed["kind"], "argument");
    }

    #[tokio::test]
    async fn refuses_every_method_that_would_write() {
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
            let app = bundle_router(Assets::None);

            let response = call(app, method.clone(), FILES_PATH).await;

            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} should be refused"
            );
        }
    }

    const TOKEN: &str = "the-session-token";
    const HOST: &str = "127.0.0.1:8080";

    /// The usual loopback address, on `port`.
    fn local(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    /// A server recording as `iwata` over `project_dir`, answering to [`HOST`].
    fn recording(project_dir: &Path) -> Router {
        recording_as("iwata", project_dir)
    }

    /// A server recording as `approver` over `project_dir`, answering to
    /// [`HOST`].
    fn recording_as(approver: &str, project_dir: &Path) -> Router {
        recording_signed(approver, None, project_dir)
    }

    /// As [`recording_as`], signing every record with `device`.
    fn recording_signed(approver: &str, device: Option<Device>, project_dir: &Path) -> Router {
        router(
            App {
                project_dir: project_dir.to_path_buf(),
                recording: Some(Arc::new(Recording {
                    approver: approver.to_owned(),
                    device,
                    token: TOKEN.to_owned(),
                    hosts: loopback_hosts(local(8080)),
                })),
                hosts: None,
            },
            Assets::None,
        )
    }

    /// The hash the page shows for `id`.
    async fn hash_of(app: Router, id: &str) -> String {
        let response = send(app, Method::GET, PAGE_PATH, &[("host", HOST)], None).await;
        let page: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the page is JSON");
        page["nodes"]
            .as_array()
            .expect("a page lists its nodes")
            .iter()
            .find(|node| node["id"] == id)
            .expect("the node is listed")["view_hash"]
            .as_str()
            .expect("the node can be decided on")
            .to_owned()
    }

    fn acceptance(target: &str, view_hash: &str) -> String {
        format!(
            r#"{{"target":"{target}","view_hash":"{view_hash}","side":"pro","decision":{{"label":"accept","comment":null}}}}"#
        )
    }

    /// Sends one request with headers and an optional JSON body.
    async fn send(
        app: Router,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> axum::response::Response {
        if let Some(answer) = through_the_page(&app, &method, path, headers, body).await {
            return answer;
        }
        raw(app, method, path, headers, body).await
    }

    /// What the guard answers the attempt named `what`, of the tests that
    /// try requests one header away from a valid one: a request under a
    /// foreign name is not addressed here, and any other is not from a page
    /// of this server. Neither is the refusal of a core of another version,
    /// which such a test must not pass on.
    fn guard_refusal(what: &str) -> &'static str {
        if what == "a foreign name pointed at loopback" {
            "this request is not addressed to this server"
        } else {
            "this request does not come from a page this server served for this run"
        }
    }

    /// The headers a decision from one of this server's own pages carries.
    const OWN_PAGE: [(&str, &str); 4] = [
        ("host", HOST),
        ("origin", "http://127.0.0.1:8080"),
        (TOKEN_HEADER, TOKEN),
        (CORE_HEADER, inka_core::manifest::RUNNING_VERSION),
    ];

    fn records(dir: &Path) -> Vec<serde_json::Value> {
        std::fs::read_to_string(dir.join("records/iwata.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a record is JSON"))
            .collect()
    }

    #[tokio::test]
    async fn a_read_only_server_says_it_records_as_nobody_and_routes_no_write() {
        // Arrange
        let dir = project();
        let app = read_only(dir.path(), Assets::None);

        // Act
        let session = call(app.clone(), Method::GET, SESSION_PATH).await;
        let attempt = send(
            app,
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("leaf", "sha256:00")),
        )
        .await;

        // Assert: no session, and the path is simply not there to post to.
        let session: serde_json::Value =
            serde_json::from_str(&body_of(session).await).expect("the session is JSON");
        assert_eq!(session["reviewer"], serde_json::Value::Null);
        assert_ne!(attempt.status(), StatusCode::OK);
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_recording_server_tells_its_own_page_who_it_records_as() {
        // Arrange
        let dir = project();

        // Act
        let response = send(
            recording(dir.path()),
            Method::GET,
            SESSION_PATH,
            &[("host", HOST)],
            None,
        )
        .await;

        // Assert
        let session: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the session is JSON");
        assert_eq!(session["reviewer"]["approver"], "iwata");
        assert_eq!(session["reviewer"].get("key_id"), None);
        assert_eq!(session["reviewer"]["token"], TOKEN);
        // It records unsigned: the display name and the certificate are
        // there, and are null.
        assert_eq!(
            session["reviewer"].get("display_name"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            session["reviewer"].get("certificate"),
            Some(&serde_json::Value::Null)
        );
    }

    #[tokio::test]
    async fn a_signing_server_tells_its_own_page_the_display_name_it_signs_under() {
        // Arrange
        let dir = project();

        // Act
        let response = send(
            recording_signed("iwata", Some(iwata_s_device()), dir.path()),
            Method::GET,
            SESSION_PATH,
            &[("host", HOST)],
            None,
        )
        .await;

        // Assert
        let session: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the session is JSON");
        assert_eq!(session["reviewer"]["approver"], "iwata");
        assert_eq!(session["reviewer"]["display_name"], "Iwata Satoru");
    }

    #[tokio::test]
    async fn a_decision_from_the_server_s_own_page_appends_the_record_review_writes() {
        // Arrange
        let dir = project();
        let app = recording(dir.path());
        let hash = hash_of(app.clone(), "leaf").await;

        // Act
        let response = send(
            app.clone(),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("leaf", &hash)),
        )
        .await;

        // Assert: one record, in the form and the file `inka review` uses.
        assert_eq!(response.status(), StatusCode::OK);
        // The answer names the one record written.
        let answer: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the answer is JSON");
        assert_eq!(answer["outcome"], "recorded");
        assert_eq!(
            answer["records"].as_array().map(Vec::len),
            Some(1),
            "{answer}"
        );
        let written = records(dir.path());
        assert_eq!(written.len(), 1);
        let record = &written[0];
        assert_eq!(record["v"], 3);
        assert_eq!(record["target"], "fiat:leaf");
        assert_eq!(record["view_hash"], hash.as_str());
        assert_eq!(record["side"], "pro");
        assert_eq!(record["label"], "accept");
        assert_eq!(record["reviewer"], "iwata");
        // The project has no policy, and so no phase and no version of one.
        assert_eq!(record["phase"], serde_json::Value::Null);
        assert_eq!(record["policy_hash"], serde_json::Value::Null);
        assert_eq!(record["frontend"], "serve");
        // And the next page reflects it.
        let page = send(app, Method::GET, PAGE_PATH, &[("host", HOST)], None).await;
        let page: serde_json::Value =
            serde_json::from_str(&body_of(page).await).expect("the page is JSON");
        assert_eq!(page["established"], 1);
    }

    #[tokio::test]
    async fn a_decision_on_a_server_with_a_device_is_signed_by_it() {
        // Arrange
        let dir = project();
        let app = recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let hash = hash_of(app.clone(), "leaf").await;

        // Act
        let response = send(
            app,
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("leaf", &hash)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::OK);
        let written = records(dir.path());
        assert_eq!(written.len(), 1);
        let record =
            serde_json::from_str::<inka_core::record::node::Record>(&written[0].to_string())
                .expect("the line reads")
                .verified(inka_core::identity::Issuers::shipped())
                .expect("the line verifies");
        assert_eq!(
            record.signer().map(inka_core::identity::Signer::reviewer),
            Some("iwata")
        );
    }

    /// iwata's device, with a certificate valid at any time.
    fn iwata_s_device() -> Device {
        let key = inka_core::identity::test_issuer::device_key(4);
        let certificate = inka_core::identity::test_issuer::Grant {
            reviewer: "iwata",
            provider: inka_core::identity::Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 0,
            valid_before: u64::MAX,
        }
        .issue(
            key.public_key(),
            &inka_core::identity::test_issuer::current(),
        );
        Device::new(key, certificate, inka_core::identity::Issuers::shipped(), 0)
            .expect("the device signs")
    }

    /// The page a server signing with iwata's device sends.
    async fn signed_page(dir: &Path) -> serde_json::Value {
        let page = send(
            recording_signed("iwata", Some(iwata_s_device()), dir),
            Method::GET,
            PAGE_PATH,
            &[("host", HOST)],
            None,
        )
        .await;
        serde_json::from_str(&body_of(page).await).expect("the page is JSON")
    }

    /// Posts `decision` on `target` to a server signing with iwata's device.
    async fn decide_signed(
        dir: &Path,
        target: Option<&str>,
        decision: serde_json::Value,
    ) -> serde_json::Value {
        let page = signed_page(dir).await;
        let view_hash = target.map(|id| node_of(&page, id)["view_hash"].clone());
        let side = target.map(|id| node_of(&page, id)["side"].clone());
        let body = serde_json::json!({
            "target": target,
            "view_hash": view_hash,
            "side": side,
            "decision": decision,
        })
        .to_string();
        let response = send(
            recording_signed("iwata", Some(iwata_s_device()), dir),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&body),
        )
        .await;
        serde_json::from_str(&body_of(response).await).expect("the answer is JSON")
    }

    #[tokio::test]
    async fn a_signing_server_reads_its_own_signed_acceptance_and_abstain_as_its_own() {
        // Arrange
        let dir = project_with_a_defeater();

        // Act: iwata's signing server accepts `answer`; sato holds `leaf`,
        // and iwata's server abstains on that hold.
        let accept = serde_json::json!({"label": "accept", "comment": null});
        assert_eq!(
            decide_signed(dir.path(), Some("answer"), accept).await["outcome"],
            "recorded"
        );
        let hold = serde_json::json!({"label": "hold", "comment": "not given at all"});
        let placed = decide_as("sato", dir.path(), Some("leaf"), hold).await;
        assert_eq!(placed["outcome"], "recorded", "{placed}");
        let id = placed["records"][0].clone();
        let on_hold = serde_json::json!({"label": "abstain", "comment": null, "hold": id});
        assert_eq!(
            decide_signed(dir.path(), None, on_hold).await["outcome"],
            "recorded"
        );

        // Assert: the page read again gives the acceptance as iwata's own,
        // not as one of others, and the hold as dealt with.
        let page = signed_page(dir.path()).await;
        let answer = node_of(&page, "answer");
        assert_eq!(answer["own"]["label"], "accept", "{answer}");
        assert_eq!(answer["review"], serde_json::Value::Null, "{answer}");
        let leaf = node_of(&page, "leaf");
        assert_eq!(
            leaf["review"],
            serde_json::json!({"state": "on_hold", "by": [{"reviewer": "sato", "display_name": null, "frontend": "serve"}], "undecided": false})
        );
        assert_eq!(leaf["holds"][0]["abstained"], true, "{leaf}");
        // Both records are signed.
        for record in records_of(dir.path(), "iwata") {
            assert!(record.get("sig").is_some(), "{record}");
        }
    }

    /// A project without a policy: a root with a supporter and a counterclaim
    /// that an answer defeats.
    fn project_with_a_defeater() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest is written");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory is created");
        std::fs::write(
            dir.path().join("argument").join("a.inka"),
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    the claim is too strong\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    it is as strong as the evidence\n    ```\n}\n",
        )
        .expect("the argument is written");
        dir
    }

    /// The page a server recording as `approver` sends.
    async fn page_for(approver: &str, dir: &Path) -> serde_json::Value {
        let page = send(
            recording_as(approver, dir),
            Method::GET,
            PAGE_PATH,
            &[("host", HOST)],
            None,
        )
        .await;
        serde_json::from_str(&body_of(page).await).expect("the page is JSON")
    }

    fn node_of<'p>(page: &'p serde_json::Value, id: &str) -> &'p serde_json::Value {
        page["nodes"]
            .as_array()
            .expect("a page lists its nodes")
            .iter()
            .find(|node| node["id"] == id)
            .expect("the node is listed")
    }

    /// Posts `decision` on `target`, with the hash the page shows for it, to
    /// a server recording as `approver`, and returns the answer.
    async fn decide_as(
        approver: &str,
        dir: &Path,
        target: Option<&str>,
        decision: serde_json::Value,
    ) -> serde_json::Value {
        let page = page_for(approver, dir).await;
        let view_hash = target.map(|id| node_of(&page, id)["view_hash"].clone());
        // The side the page shows the target on goes with the hash.
        let side = target.map(|id| node_of(&page, id)["side"].clone());
        let body = serde_json::json!({
            "target": target,
            "view_hash": view_hash,
            "side": side,
            "decision": decision,
        })
        .to_string();
        let response = send(
            recording_as(approver, dir),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&body),
        )
        .await;
        serde_json::from_str(&body_of(response).await).expect("the answer is JSON")
    }

    /// The records of `approver`.
    fn records_of(dir: &Path, approver: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(dir.join("records").join(format!("{approver}.jsonl")))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("a record is JSON"))
            .collect()
    }

    /// Turns the one record of `iwata` into `carol`'s, signed under a
    /// certificate of the test issuer, which the binary of the tests trusts.
    /// With `tampered`, a comment is added to it after it was signed.
    fn sign_as_carol(dir: &Path, tampered: bool) {
        use inka_core::record::node::{NodeFields, Record};
        let iwata = dir.join("records").join("iwata.jsonl");
        let written = serde_json::from_str::<Record>(
            std::fs::read_to_string(&iwata)
                .expect("iwata's file")
                .trim_end(),
        )
        .expect("the record reads");
        std::fs::remove_file(&iwata).expect("the file is removed");
        let fields = NodeFields {
            reviewer: "carol".to_owned(),
            comment: None,
            signature: None,
            ..written.fields()
        };
        let signed = inka_core::identity::test_issuer::signed(fields.clone(), "1001", 1);
        let record = if tampered {
            Record::new(NodeFields {
                comment: Some("added afterwards".to_owned()),
                signature: signed.signature().cloned(),
                ..fields
            })
            .expect("a valid record")
        } else {
            signed
        };
        std::fs::write(
            dir.join("records").join("carol.jsonl"),
            format!("{}\n", serde_json::to_string(&record).expect("JSON")),
        )
        .expect("the record is written");
    }

    #[tokio::test]
    async fn a_signed_store_is_read_by_the_page_and_the_decisions_and_refused_when_changed() {
        // Arrange: the leaf accepted by carol, signed.
        let dir = project_with_a_defeater();
        let accept = serde_json::json!({"label": "accept", "comment": null});
        assert_eq!(
            decide_as("iwata", dir.path(), Some("leaf"), accept.clone()).await["outcome"],
            "recorded"
        );
        sign_as_carol(dir.path(), false);

        // Act & Assert: the page counts the signed acceptance, and a
        // decision is recorded beside it.
        let page = page_for("bob", dir.path()).await;
        assert_eq!(page["kind"], "argument", "{page}");
        assert_eq!(
            node_of(&page, "leaf")["review"],
            serde_json::json!({"state": "accepted_by_others", "by": [{"reviewer": "carol", "display_name": "carol", "frontend": "serve"}]})
        );
        let hash = node_of(&page, "leaf")["view_hash"]
            .as_str()
            .expect("the leaf can be decided on")
            .to_owned();
        assert_eq!(
            decide_as("bob", dir.path(), Some("leaf"), accept).await["outcome"],
            "recorded"
        );
        assert_eq!(records_of(dir.path(), "bob").len(), 1);

        // Arrange: the signed record changed without being signed again.
        let dir = project_with_a_defeater();
        assert_eq!(
            decide_as(
                "iwata",
                dir.path(),
                Some("leaf"),
                serde_json::json!({"label": "accept", "comment": null})
            )
            .await["outcome"],
            "recorded"
        );
        sign_as_carol(dir.path(), true);

        // Act & Assert: the page is rejected, naming the file and the line.
        let page = page_for("bob", dir.path()).await;
        assert_eq!(page["kind"], "rejected", "{page}");
        assert!(
            page.to_string()
                .contains("carol.jsonl:1: the signature of the record does not verify"),
            "{page}"
        );
        // A decision is refused, and nothing is appended.
        let response = send(
            recording_as("bob", dir.path()),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("leaf", &hash)),
        )
        .await;
        let answer: serde_json::Value =
            serde_json::from_str(&body_of(response).await).expect("the answer is JSON");
        assert_eq!(answer["outcome"], "refused", "{answer}");
        assert!(
            answer["message"]
                .as_str()
                .is_some_and(|message| message.contains("does not verify")),
            "{answer}"
        );
        assert_eq!(
            records_of(dir.path(), "bob"),
            Vec::<serde_json::Value>::new()
        );
        assert_eq!(
            std::fs::read_dir(dir.path().join("records"))
                .expect("the store")
                .filter(|entry| entry
                    .as_ref()
                    .is_ok_and(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl")))
                .count(),
            1,
            "only carol's file"
        );
    }

    #[tokio::test]
    async fn a_recording_server_covers_a_held_node_edited_and_moved_under_another_lister() {
        // Arrange: bob holds the leaf under `left`; the leaf is then edited
        // and moved under `right`.
        let dir = tempfile::tempdir().expect("a temp dir creates");
        std::fs::create_dir(dir.path().join("argument")).expect("creates");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"moved\"\n\n[values]\nfiles = []\n",
        )
        .expect("writes");
        let source = |leaf: &str, left: &str, right: &str| {
            format!(
                "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
                 structure left {{\n    ```\n    the left half\n    ```\n    supporters: {left}\n}}\n\n\
                 structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
                 fiat leaf {{\n    ```\n    {leaf}\n    ```\n}}\n\n\
                 fiat other {{\n    ```\n    something else\n    ```\n}}\n"
            )
        };
        std::fs::write(
            dir.path().join("argument/a.inka"),
            source("taken as given", "leaf", "other"),
        )
        .expect("writes");
        let storage = inka_core::storage::WorkingTree::new(dir.path());
        let argument =
            inka_core::argument::load_argument_with(dir.path(), &storage).expect("it loads");
        let store = inka_core::records::store_dir(dir.path());
        inka_core::review::apply(
            &inka_core::review::Reviewer {
                storage: &storage,
                records_dir: &store,
                approver: "bob",
                phase: &argument.manifest.phases.current,
                policy_canonical: argument.policy_canonical.as_ref(),
                frontend: inka_core::record::node::Frontend::ReviewArgs,
                issuers: inka_core::identity::Issuers::shipped(),
                device: None,
            },
            dir.path(),
            &argument,
            None,
            inka_core::review::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            crate::review::now(),
        )
        .expect("a hold");
        let hold = serde_json::from_str::<inka_core::record::node::Record>(
            std::fs::read_to_string(dir.path().join("records/bob.jsonl"))
                .expect("reads")
                .trim_end(),
        )
        .expect("a record")
        .id();
        std::fs::write(
            dir.path().join("argument/a.inka"),
            source("taken as given, edited", "other", "other, leaf"),
        )
        .expect("writes");

        // Act & Assert: a read-only server warns; a recording one covers.
        assert_eq!(
            defeaters_at_start(dir.path(), None),
            [format!(
                "warning: hold {hold} does not cover fiat:leaf under structure:right; a read-only \
                 server writes nothing: start `inka review`, or `inka serve` with --as and open its page, to cover \
                 it"
            )]
        );
        assert_eq!(
            defeaters_at_start(
                dir.path(),
                Some(&ReviewerOptions {
                    approver: "iwata".to_owned(),
                    device: None,
                }),
            ),
            [] as [String; 0],
            "a recording server leaves the start to the page"
        );
        let (started, written) = start_through_the_page(&recording(dir.path())).await;
        assert_eq!(written, Some(StatusCode::OK));
        assert_eq!(
            started.holds,
            [inka_core::files::StartedHold {
                covering: true,
                target: "fiat:leaf".to_owned(),
            }]
        );
        assert_eq!(
            records_of(dir.path(), "iwata")[0]["comment"],
            format!("covers {hold} on structure:right")
        );
        assert_eq!(defeaters_at_start(dir.path(), None), [] as [String; 0]);
    }

    #[test]
    fn a_read_only_server_says_what_a_person_can_do_where_no_session_can_cover() {
        // Arrange: bob holds the leaf under `left`; the leaf is edited and
        // moved under `right`; the stored view of the text bob held is gone.
        let dir = tempfile::tempdir().expect("a temp dir creates");
        std::fs::create_dir(dir.path().join("argument")).expect("creates");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"moved\"\n\n[values]\nfiles = []\n",
        )
        .expect("writes");
        let source = |leaf: &str, left: &str, right: &str| {
            format!(
                "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
                 structure left {{\n    ```\n    the left half\n    ```\n    supporters: {left}\n}}\n\n\
                 structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
                 fiat leaf {{\n    ```\n    {leaf}\n    ```\n}}\n\n\
                 fiat other {{\n    ```\n    something else\n    ```\n}}\n"
            )
        };
        std::fs::write(
            dir.path().join("argument/a.inka"),
            source("taken as given", "leaf", "other"),
        )
        .expect("writes");
        let storage = inka_core::storage::WorkingTree::new(dir.path());
        let argument =
            inka_core::argument::load_argument_with(dir.path(), &storage).expect("it loads");
        let store = inka_core::records::store_dir(dir.path());
        let written = inka_core::review::apply(
            &inka_core::review::Reviewer {
                storage: &storage,
                records_dir: &store,
                approver: "bob",
                phase: &argument.manifest.phases.current,
                policy_canonical: argument.policy_canonical.as_ref(),
                frontend: inka_core::record::node::Frontend::ReviewArgs,
                issuers: inka_core::identity::Issuers::shipped(),
                device: None,
            },
            dir.path(),
            &argument,
            None,
            inka_core::review::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            crate::review::now(),
        )
        .expect("a hold");
        let written = written.into_nodes();
        let hold = written[0].id();
        let hash = written[0].view_hash().to_string();
        let hex = hash.rsplit(':').next().expect("a digest");
        std::fs::remove_file(dir.path().join(format!("records/views/{hex}.json")))
            .expect("removes");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            source("taken as given, edited", "other", "other, leaf"),
        )
        .expect("writes");

        // Act & Assert
        assert_eq!(
            defeaters_at_start(dir.path(), None),
            [format!(
                "warning: hold {hold} does not cover fiat:leaf under structure:right: no hold \
                 names it there, and the text it was placed on is not stored; restore that stored \
                 view, or release the hold"
            )]
        );
    }

    #[tokio::test]
    async fn a_recording_server_covers_a_twin_a_hold_does_not_reach_and_a_read_only_one_warns() {
        // Arrange: a project whose root rests on `left` and
        // `right`; bob holds the leaf under `left`, and then a twin of the
        // leaf is written under `right`.
        let dir = tempfile::tempdir().expect("a temp dir creates");
        std::fs::create_dir(dir.path().join("argument")).expect("creates");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"twins\"\n\n[values]\nfiles = []\n",
        )
        .expect("writes");
        let source = |twin: &str| {
            format!(
                "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
                 structure left {{\n    ```\n    the left half\n    ```\n    supporters: leaf\n}}\n\n\
                 structure right {{\n    ```\n    the right half\n    ```\n    supporters: other{twin}\n}}\n\n\
                 fiat leaf {{\n    ```\n    taken as given\n    ```\n}}\n\n\
                 fiat other {{\n    ```\n    something else\n    ```\n}}\n"
            )
        };
        std::fs::write(dir.path().join("argument/a.inka"), source("")).expect("writes");
        let storage = inka_core::storage::WorkingTree::new(dir.path());
        let argument =
            inka_core::argument::load_argument_with(dir.path(), &storage).expect("it loads");
        let store = inka_core::records::store_dir(dir.path());
        let reviewer = inka_core::review::Reviewer {
            storage: &storage,
            records_dir: &store,
            approver: "bob",
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: inka_core::record::node::Frontend::ReviewArgs,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        inka_core::review::apply(
            &reviewer,
            dir.path(),
            &argument,
            None,
            inka_core::review::Operation::Hold {
                target: "leaf".to_owned(),
                comment: Some("not given at all".to_owned()),
            },
            crate::review::now(),
        )
        .expect("a hold");
        let hold = serde_json::from_str::<inka_core::record::node::Record>(
            std::fs::read_to_string(dir.path().join("records/bob.jsonl"))
                .expect("reads")
                .trim_end(),
        )
        .expect("a record")
        .id();
        std::fs::write(
            dir.path().join("argument/a.inka"),
            source(", twin") + "\nfiat twin {\n    ```\n    taken as given\n    ```\n}\n",
        )
        .expect("writes");

        // Act & Assert: a read-only server writes nothing, and says what a
        // session would cover.
        assert_eq!(
            defeaters_at_start(dir.path(), None),
            [format!(
                "warning: hold {hold} does not cover fiat:twin under structure:right; a read-only \
                 server writes nothing: start `inka review`, or `inka serve` with --as and open its page, to cover \
                 it"
            )]
        );
        assert_eq!(
            records_of(dir.path(), "iwata"),
            [] as [serde_json::Value; 0]
        );

        // Act: a server that records starts, and its page opens.
        let said = defeaters_at_start(
            dir.path(),
            Some(&ReviewerOptions {
                approver: "iwata".to_owned(),
                device: None,
            }),
        );
        let (started, written) = start_through_the_page(&recording(dir.path())).await;

        // Assert: the server says nothing; the page covers the place with a
        // hold of the server's reviewer.
        assert_eq!(said, [] as [String; 0]);
        assert_eq!(written, Some(StatusCode::OK));
        assert_eq!(
            started.holds,
            [inka_core::files::StartedHold {
                covering: true,
                target: "fiat:twin".to_owned(),
            }]
        );
        let written = records_of(dir.path(), "iwata");
        assert_eq!(written.len(), 1);
        assert_eq!(
            written[0]["comment"],
            format!("covers {hold} on structure:right")
        );
        assert_eq!(written[0]["frontend"], "serve");
        assert_eq!(defeaters_at_start(dir.path(), None), [] as [String; 0]);
    }

    #[tokio::test]
    async fn a_recording_server_registers_the_defeaters_at_start_and_a_read_only_one_warns() {
        // Arrange: two defeaters in the source, and no record.
        let dir = project_with_a_defeater();

        // Act & Assert: a read-only server writes nothing, and says which
        // are missing.
        assert_eq!(
            defeaters_at_start(dir.path(), None),
            [
                "warning: 2 defeaters are not registered: answer, doubt; a read-only server \
                 writes nothing: start `inka review`, or `inka serve` with --as and open its page, to register \
                 them"
            ]
        );
        assert!(!dir.path().join("records").exists());

        // Act: a server that records starts, and its page opens.
        let reviewer = ReviewerOptions {
            approver: "iwata".to_owned(),
            device: None,
        };
        let said = defeaters_at_start(dir.path(), Some(&reviewer));
        let app = recording(dir.path());
        let (started, status) = start_through_the_page(&app).await;

        // Assert: the server says nothing; the page places one hold on each,
        // with the fixed comment, as the server's reviewer.
        assert_eq!(said, [] as [String; 0]);
        assert_eq!(status, Some(StatusCode::OK));
        assert_eq!(
            started.holds,
            ["answer", "doubt"].map(|id| inka_core::files::StartedHold {
                covering: false,
                target: format!("fiat:{id}"),
            })
        );
        let written = records_of(dir.path(), "iwata");
        assert_eq!(written.len(), 2);
        for record in &written {
            assert_eq!(record["label"], "hold");
            assert_eq!(record["comment"], "registered from source");
            assert_eq!(record["frontend"], "serve");
        }

        // Opened again, the page has nothing to write, and a read-only
        // server nothing to say.
        let (again, status) = start_through_the_page(&app).await;
        assert_eq!(again.holds, []);
        assert_eq!(status, None);
        assert_eq!(defeaters_at_start(dir.path(), None), [""; 0]);
        assert_eq!(records_of(dir.path(), "iwata"), written);
    }

    #[tokio::test]
    async fn a_page_is_given_sides_holds_and_states_and_asks_for_every_operation() {
        // Arrange
        let dir = project_with_a_defeater();
        // What came of a decision; the records it wrote are named beside it.
        let recorded = serde_json::json!("recorded");
        let accept = |label: &str| serde_json::json!({"label": label, "comment": null});

        // Act & Assert: an accept on the pro side and a resolved on the con
        // side.
        for (id, label) in [
            ("leaf", "accept"),
            ("answer", "accept"),
            ("doubt", "resolved"),
        ] {
            assert_eq!(
                decide_as("iwata", dir.path(), Some(id), accept(label)).await["outcome"],
                recorded,
                "{id}"
            );
        }
        let labels: Vec<_> = records_of(dir.path(), "iwata")
            .iter()
            .map(|record| record["label"].clone())
            .collect();
        assert_eq!(labels, ["accept", "accept", "resolved"]);
        // The page says which side each node is on, and whether a node of
        // the con side still stands.
        let page = page_for("sato", dir.path()).await;
        assert_eq!(node_of(&page, "leaf")["side"], "pro");
        assert_eq!(node_of(&page, "doubt")["side"], "con");
        assert_eq!(
            node_of(&page, "doubt")["status"],
            serde_json::json!({"state": "defeater_resolved"})
        );
        assert_eq!(node_of(&page, "leaf")["status"]["state"], "established");

        // A decline is a hold: the page says the node is on hold, by whom,
        // and gives the hold with the text it was placed on.
        let hold = serde_json::json!({"label": "hold", "comment": "not given at all"});
        let placed = decide_as("sato", dir.path(), Some("leaf"), hold).await;
        assert_eq!(placed["outcome"], recorded);
        let page = page_for("abe", dir.path()).await;
        let leaf = node_of(&page, "leaf");
        // The identifier a release names the hold by is the page's to give.
        let id = leaf["holds"][0]["id"].clone();
        assert!(
            id.as_str().is_some_and(|id| id.starts_with("sha256:")),
            "{leaf}"
        );
        // The answer names the record it wrote by that same identifier.
        assert_eq!(placed["records"], serde_json::json!([id]), "{placed}");
        assert_eq!(
            leaf["review"],
            serde_json::json!({"state": "on_hold", "by": [{"reviewer": "sato", "display_name": null, "frontend": "serve"}], "undecided": true})
        );
        assert_eq!(
            leaf["status"],
            serde_json::json!({"state": "blamed", "reasons": [{
                "cause": "on_hold",
                "by": {"reviewer": "sato", "display_name": null, "frontend": "serve"},
                "comment": "not given at all",
                "target": "fiat:leaf",
            }]})
        );
        assert_eq!(leaf["holds"][0]["by"]["reviewer"], "sato");
        assert_eq!(leaf["holds"][0]["text"]["description"], "taken as given");
        let sent = page.to_string();
        assert!(!sent.contains("declined"), "{sent}");

        // An accept of a node on hold is refused, with what is missing,
        // and writes nothing.
        let before = records_of(dir.path(), "abe");
        let refused = decide_as("abe", dir.path(), Some("leaf"), accept("accept")).await;
        assert_eq!(refused["outcome"], "refused");
        assert!(
            refused["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("`leaf` is on hold")),
            "{refused}"
        );
        assert_eq!(records_of(dir.path(), "abe"), before);

        // An abstain on the node, one on the hold, and the release.
        let abstain = serde_json::json!({"label": "abstain", "comment": null});
        assert_eq!(
            decide_as("abe", dir.path(), Some("root"), abstain).await["outcome"],
            recorded
        );
        let on_hold = serde_json::json!({"label": "abstain", "comment": null, "hold": id});
        assert_eq!(
            decide_as("abe", dir.path(), None, on_hold).await["outcome"],
            recorded
        );
        let release = serde_json::json!({"label": "release", "hold": id, "comment": "it is given"});
        assert_eq!(
            decide_as("abe", dir.path(), None, release).await["outcome"],
            recorded
        );
        let written = records_of(dir.path(), "abe");
        let labels: Vec<_> = written
            .iter()
            .map(|record| record["label"].clone())
            .collect();
        assert_eq!(labels, ["abstain", "abstain", "release"]);
        assert_eq!(written[1]["re"], id);
        assert_eq!(written[2]["re"], id);
        // The answer names the outcome and nothing of the record.
        let page = page_for("abe", dir.path()).await;
        assert_eq!(node_of(&page, "leaf")["holds"], serde_json::json!([]));
        assert_eq!(node_of(&page, "leaf")["status"]["state"], "established");
    }

    #[tokio::test]
    async fn a_page_offers_its_reviewer_what_only_others_have_accepted() {
        // Arrange: iwata accepts the leaf.
        let dir = project();
        let iwata = recording(dir.path());
        let hash = hash_of(iwata.clone(), "leaf").await;
        let response = send(
            iwata.clone(),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("leaf", &hash)),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let review_of_leaf = async |app: Router| {
            let page = send(app, Method::GET, PAGE_PATH, &[("host", HOST)], None).await;
            let page: serde_json::Value =
                serde_json::from_str(&body_of(page).await).expect("the page is JSON");
            page["nodes"]
                .as_array()
                .expect("a page lists its nodes")
                .iter()
                .find(|node| node["id"] == "leaf")
                .expect("the node is listed")["review"]
                .clone()
        };

        // Act
        let for_sato = review_of_leaf(recording_as("sato", dir.path())).await;
        let for_iwata = review_of_leaf(iwata).await;
        let for_nobody = review_of_leaf(read_only(dir.path(), Assets::None)).await;

        // Assert: the leaf is still sato's to judge, and nobody else's.
        assert_eq!(
            for_sato,
            serde_json::json!({"state": "accepted_by_others", "by": [{"reviewer": "iwata", "display_name": null, "frontend": "serve"}]})
        );
        assert_eq!(for_iwata, serde_json::Value::Null);
        assert_eq!(for_nobody, serde_json::Value::Null);
    }

    #[tokio::test]
    async fn a_decision_cannot_name_who_it_is_recorded_as() {
        // Arrange: a request that tries to bring its own approver.
        let dir = project();
        let app = recording(dir.path());
        let hash = hash_of(app.clone(), "leaf").await;
        let body = format!(
            r#"{{"target":"leaf","view_hash":"{hash}","side":"pro","approver":"mallory","key_id":"mallory","decision":{{"label":"accept","comment":null}}}}"#
        );

        // Act
        send(app, Method::POST, DECISIONS_PATH, &OWN_PAGE, Some(&body)).await;

        // Assert: whatever was recorded, it was recorded as the server's reviewer.
        assert!(!dir.path().join("records/mallory.jsonl").exists());
        for record in records(dir.path()) {
            assert_eq!(record["reviewer"], "iwata");
        }
    }

    #[tokio::test]
    async fn a_decision_on_content_edited_since_it_was_shown_is_refused_and_writes_nothing() {
        // Arrange: the page showed the root, then the root was reworded.
        let dir = project();
        let app = recording(dir.path());
        let shown = hash_of(app.clone(), "root").await;
        write_argument(dir.path(), "the claim, reworded");

        // Act
        let response = send(
            app,
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&acceptance("root", &shown)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(body_of(response).await.contains("\"changed\""));
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_text_being_written_is_shown_with_the_values_of_the_project_and_writes_nothing() {
        // Arrange: a project with a value.
        let dir = project();
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = [\"values.toml\"]\n",
        )
        .expect("the manifest is written");
        std::fs::write(dir.path().join("values.toml"), "mass = \"12 kg\"\n")
            .expect("the values are written");
        let ask = |text: &str| {
            let app = recording(dir.path());
            let body = serde_json::json!({ "text": text }).to_string();
            async move {
                let response = send(app, Method::POST, PREVIEW_PATH, &OWN_PAGE, Some(&body)).await;
                assert_eq!(response.status(), StatusCode::OK);
                serde_json::from_str::<serde_json::Value>(&body_of(response).await)
                    .expect("the preview is JSON")
            }
        };

        // Act / Assert: a value is put in, as the block would read.
        assert_eq!(
            ask("The mass is {$mass}.\n").await,
            serde_json::json!({"outcome": "rendered", "text": "The mass is 12 kg."})
        );
        // `{$}` is text, not the name of a value.
        assert_eq!(
            ask("costs {$} and {$mass}").await,
            serde_json::json!({"outcome": "rendered", "text": "costs {$} and 12 kg"})
        );
        // A name the project does not define is said as `inka check` says it.
        assert_eq!(
            ask("the {$volume}").await,
            serde_json::json!({"outcome": "undefined", "messages": ["undefined variable `volume`"]})
        );
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());

        // A read-only server offers no form, and no preview.
        let response = send(
            read_only(dir.path(), Assets::None),
            Method::POST,
            PREVIEW_PATH,
            &[("host", HOST)],
            Some(r#"{"text":"x"}"#),
        )
        .await;
        assert!(!response.status().is_success());
    }

    #[tokio::test]
    async fn a_decline_without_a_reason_is_refused() {
        // Arrange
        let dir = project();
        let app = recording(dir.path());
        let hash = hash_of(app.clone(), "leaf").await;
        let body = format!(
            r#"{{"target":"leaf","view_hash":"{hash}","side":"pro","decision":{{"label":"hold","comment":" "}}}}"#
        );

        // Act
        let response = send(app, Method::POST, DECISIONS_PATH, &OWN_PAGE, Some(&body)).await;

        // Assert
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_decision_that_does_not_come_from_the_server_s_own_page_is_refused() {
        // Arrange: each request is one header away from a valid one.
        let dir = project();
        let app = recording(dir.path());
        let hash = hash_of(app.clone(), "leaf").await;
        let body = acceptance("leaf", &hash);
        let attempts: [(&str, Vec<(&str, &str)>); 5] = [
            (
                "no token",
                vec![
                    ("host", HOST),
                    ("origin", "http://127.0.0.1:8080"),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "a wrong token",
                vec![
                    ("host", HOST),
                    (TOKEN_HEADER, "the-session-tokeX"),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "another site's page",
                vec![
                    ("host", HOST),
                    ("origin", "https://evil.example"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "this server on another port",
                vec![
                    ("host", HOST),
                    ("origin", "http://127.0.0.1:9999"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "a foreign name pointed at loopback",
                vec![
                    ("host", "evil.example:8080"),
                    ("origin", "http://evil.example:8080"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
        ];

        for (what, headers) in attempts {
            // Act
            let response = send(
                app.clone(),
                Method::POST,
                DECISIONS_PATH,
                &headers,
                Some(&body),
            )
            .await;

            // Assert: refused for where it comes from, not for its core,
            // which is the server's.
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{what}");
            assert_eq!(body_of(response).await, guard_refusal(what), "{what}");
        }
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn a_recording_server_answers_reads_only_under_its_own_name() {
        // A page under a foreign name resolved to loopback is same-origin
        // with itself; it must not be able to read the session's token.
        let dir = project();
        let app = recording(dir.path());

        for path in [SESSION_PATH, PAGE_PATH] {
            let foreign = send(
                app.clone(),
                Method::GET,
                path,
                &[("host", "evil.example:8080")],
                None,
            )
            .await;
            let own = send(
                app.clone(),
                Method::GET,
                path,
                &[("host", "localhost:8080")],
                None,
            )
            .await;

            assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(own.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn a_read_only_server_on_loopback_serves_files_only_under_its_own_name() {
        // The files are the argument itself: a page under a foreign name
        // resolved to the loopback address must not read them.
        let dir = project();
        std::fs::write(dir.path().join("argument/figure.png"), b"png").expect("written");
        let app = router(
            App {
                project_dir: dir.path().to_path_buf(),
                recording: None,
                hosts: Some(loopback_hosts(local(8080))),
            },
            Assets::None,
        );

        for path in [FILES_PATH, "/api/files/argument/figure.png"] {
            let foreign = send(
                app.clone(),
                Method::GET,
                path,
                &[("host", "evil.example:8080")],
                None,
            )
            .await;
            let none = send(app.clone(), Method::GET, path, &[], None).await;
            let own = send(
                app.clone(),
                Method::GET,
                path,
                &[("host", "localhost:8080")],
                None,
            )
            .await;

            assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(none.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(own.status(), StatusCode::OK, "{path}");
        }
    }

    #[tokio::test]
    async fn a_read_only_server_beyond_loopback_answers_to_any_name() {
        // One listening beyond this machine is reached by names it cannot
        // know; it is exposed on purpose, and serves what it serves to all.
        let dir = project();
        let app = router(
            App {
                project_dir: dir.path().to_path_buf(),
                recording: None,
                hosts: None,
            },
            Assets::None,
        );
        let response = send(
            app,
            Method::GET,
            FILES_PATH,
            &[("host", "reviews.example:8080")],
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_recording_server_offers_no_retraction_edit_or_deletion() {
        let dir = project();
        let app = recording(dir.path());

        for method in [Method::PUT, Method::DELETE, Method::PATCH] {
            for path in [WRITE_PATH, ACCOUNTS_PATH, FILES_PATH, SESSION_PATH] {
                let response = send(app.clone(), method.clone(), path, &OWN_PAGE, None).await;

                assert_eq!(
                    response.status(),
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path}"
                );
            }
        }
    }

    /// A recording router that was bound to `bound`.
    fn recording_on(project_dir: &Path, bound: SocketAddr) -> Router {
        router(
            App {
                project_dir: project_dir.to_path_buf(),
                recording: Some(Arc::new(Recording {
                    approver: "iwata".to_owned(),
                    device: None,
                    token: TOKEN.to_owned(),
                    hosts: loopback_hosts(bound),
                })),
                hosts: None,
            },
            Assets::None,
        )
    }

    /// Whether a write with these `Host` and `Origin` headers gets past the
    /// guard. It is sent to the write route itself, not through the page,
    /// so the router's guard is what answers; the body is not a write, and
    /// is refused after the guard, with another status than 403.
    async fn passes_guard(app: Router, host: &str, origin: &str) -> bool {
        let headers = [
            ("host", host),
            ("origin", origin),
            (TOKEN_HEADER, TOKEN),
            (CORE_HEADER, inka_core::version()),
        ];
        let response = raw(app, Method::POST, WRITE_PATH, &headers, Some("{}")).await;
        response.status() != StatusCode::FORBIDDEN
    }

    #[tokio::test]
    async fn a_server_bound_to_another_loopback_address_answers_to_that_address() {
        // Any of 127.0.0.0/8 is loopback, and the operator is told to open
        // the address that was bound.
        let dir = project();
        let app = recording_on(dir.path(), SocketAddr::from(([127, 0, 0, 2], 8080)));

        assert!(passes_guard(app.clone(), "127.0.0.2:8080", "http://127.0.0.2:8080").await);
        assert!(passes_guard(app.clone(), "localhost:8080", "http://localhost:8080").await);
        assert!(!passes_guard(app.clone(), "127.0.0.3:8080", "http://127.0.0.3:8080").await);
        assert!(!passes_guard(app, "evil.example:8080", "http://evil.example:8080").await);
    }

    #[tokio::test]
    async fn a_server_on_the_default_port_answers_to_names_without_a_port() {
        // A browser drops `:80` from both headers.
        let dir = project();
        let app = recording_on(dir.path(), local(80));

        assert!(passes_guard(app.clone(), "127.0.0.1", "http://127.0.0.1").await);
        assert!(passes_guard(app.clone(), "localhost:80", "http://localhost").await);
        assert!(!passes_guard(app.clone(), "127.0.0.1:8080", "http://127.0.0.1:8080").await);
        assert!(!passes_guard(app, "evil.example", "http://evil.example").await);
    }

    #[tokio::test]
    async fn a_write_as_large_as_the_limit_reaches_the_route_and_a_larger_one_does_not() {
        // A body of `len` bytes that is JSON but no write.
        fn body(len: usize) -> String {
            let pad = len - r#"{"pad":""}"#.len();
            format!(r#"{{"pad":"{}"}}"#, "a".repeat(pad))
        }
        let dir = project();
        let app = recording(dir.path());

        let within = raw(
            app.clone(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&body(MAX_WRITE_BODY)),
        )
        .await;
        let beyond = raw(
            app,
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&body(MAX_WRITE_BODY + 1)),
        )
        .await;

        // Read whole, it is refused as no write, not for its size.
        assert_ne!(within.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_ne!(within.status(), StatusCode::FORBIDDEN);
        assert_eq!(beyond.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn a_server_on_another_port_does_not_answer_to_names_without_one() {
        let dir = project();
        let app = recording_on(dir.path(), local(8080));

        assert!(!passes_guard(app, "127.0.0.1", "http://127.0.0.1").await);
    }

    #[test]
    fn each_run_records_under_a_token_of_its_own() {
        let reviewer = ReviewerOptions {
            approver: "iwata".to_owned(),
            device: None,
        };

        let first = Recording::new(&reviewer, local(8080)).expect("a session starts");
        let second = Recording::new(&reviewer, local(8080)).expect("a session starts");

        assert_eq!(first.token.len(), 64);
        assert_ne!(first.token, second.token);
    }

    #[tokio::test]
    async fn explains_itself_when_the_viewer_bundle_is_missing() {
        let app = bundle_router(Assets::None);

        let response = call(app, Method::GET, "/").await;

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(body_of(response).await.contains("npm run build"));
    }

    #[tokio::test]
    async fn serves_the_viewer_bundle_when_there_is_one() {
        // Arrange: a directory standing in for a built bundle.
        let bundle = std::env::temp_dir().join("inka-serve-test-bundle");
        std::fs::create_dir_all(&bundle).expect("the test bundle should be creatable");
        std::fs::write(bundle.join("index.html"), "<title>inka</title>")
            .expect("the test bundle should be writable");
        let app = bundle_router(Assets::Directory(bundle.clone()));

        // Act
        let response = call(app, Method::GET, "/index.html").await;

        // Assert
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body_of(response).await.contains("inka"));
        std::fs::remove_dir_all(&bundle).expect("the test bundle should be removable");
    }

    #[tokio::test]
    async fn serves_the_embedded_bundle_with_its_entry_point_at_the_root() {
        let app = bundle_router(Assets::Embedded(BUNDLE));

        let response = call(app, Method::GET, "/").await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .expect("the page should declare its type"),
            "text/html; charset=utf-8"
        );
        assert_eq!(body_of(response).await, "<title>inka</title>");
    }

    #[tokio::test]
    async fn serves_an_embedded_asset_with_its_media_type() {
        let app = bundle_router(Assets::Embedded(BUNDLE));

        let response = call(app, Method::GET, "/assets/app.js").await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .expect("the asset should declare its type"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(body_of(response).await, "console.log('inka')");
    }

    #[tokio::test]
    async fn falls_back_to_the_embedded_entry_point_for_unknown_paths() {
        // The same shape as the directory variant: browser-side routes land
        // on the viewer rather than on a 404.
        let app = bundle_router(Assets::Embedded(BUNDLE));

        let response = call(app, Method::GET, "/some/route").await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_of(response).await, "<title>inka</title>");
    }

    /// The policy a response carries, split into its directives.
    fn policy_of(response: &axum::response::Response) -> Vec<(String, Vec<String>)> {
        response
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .expect("the response should carry a content security policy")
            .to_str()
            .expect("the policy should be text")
            .split(';')
            .map(|directive| {
                let mut words = directive.split_whitespace().map(str::to_owned);
                let name = words.next().expect("a directive has a name");
                (name, words.collect())
            })
            .collect()
    }

    fn sources<'a>(policy: &'a [(String, Vec<String>)], directive: &str) -> &'a [String] {
        policy
            .iter()
            .find(|(name, _)| name == directive)
            .map_or(&[], |(_, sources)| sources.as_slice())
    }

    #[tokio::test]
    async fn the_viewer_is_served_under_a_policy_that_allows_no_inline_script_and_no_other_origin()
    {
        // Arrange
        let app = bundle_router(Assets::Embedded(BUNDLE));

        // Act
        let response = call(app, Method::GET, "/").await;

        // Assert: what is not named is refused, and scripts come from this
        // server only.
        let policy = policy_of(&response);
        assert_eq!(sources(&policy, "default-src"), ["'none'"]);
        assert_eq!(
            sources(&policy, "script-src"),
            ["'self'", "'wasm-unsafe-eval'"]
        );
        // Nothing anywhere in the policy lets text act or names another
        // origin: every source is this server or nothing, but for the
        // compiling of the core's WebAssembly module, which is a script's.
        for (directive, sources) in &policy {
            for source in sources {
                assert!(
                    source == "'self'"
                        || source == "'none'"
                        || (directive == "script-src" && source == "'wasm-unsafe-eval'"),
                    "`{directive}` allows `{source}`"
                );
            }
        }
        // An image is one of this server's: the file of a figure.
        assert_eq!(sources(&policy, "img-src"), ["'self'"]);
        // What `default-src` does not cover is closed by name.
        for directive in ["base-uri", "form-action", "frame-ancestors"] {
            assert_eq!(sources(&policy, directive), ["'none'"], "{directive}");
        }
    }

    #[tokio::test]
    async fn every_response_carries_the_policy_wherever_it_comes_from() {
        // Arrange: a directory standing in for a built bundle, and a project.
        let directory = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(directory.path().join("index.html"), "<title>inka</title>")
            .expect("the test bundle should be writable");
        let on_disk = Assets::Directory(directory.path().to_path_buf());
        let dir = project();

        // Act
        let responses = [
            (
                "the embedded entry point",
                call(bundle_router(Assets::Embedded(BUNDLE)), Method::GET, "/").await,
            ),
            (
                "an embedded asset",
                call(
                    bundle_router(Assets::Embedded(BUNDLE)),
                    Method::GET,
                    "/assets/app.js",
                )
                .await,
            ),
            (
                "a bundle on disk",
                call(bundle_router(on_disk), Method::GET, "/").await,
            ),
            (
                "the page that says the bundle is missing",
                call(bundle_router(Assets::None), Method::GET, "/").await,
            ),
            (
                "the project's files",
                call(read_only(dir.path(), Assets::None), Method::GET, FILES_PATH).await,
            ),
            (
                "a refused method",
                call(
                    read_only(dir.path(), Assets::None),
                    Method::POST,
                    FILES_PATH,
                )
                .await,
            ),
            (
                "a recording server",
                send(
                    recording(dir.path()),
                    Method::GET,
                    SESSION_PATH,
                    &[("host", HOST)],
                    None,
                )
                .await,
            ),
            (
                "a refused request to a recording server",
                send(
                    recording(dir.path()),
                    Method::GET,
                    SESSION_PATH,
                    &[("host", "elsewhere.example")],
                    None,
                )
                .await,
            ),
        ];

        // Assert
        for (what, response) in &responses {
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_SECURITY_POLICY)
                    .map(|value| value.to_str().expect("the policy should be text")),
                Some(CONTENT_SECURITY_POLICY),
                "{what}"
            );
        }
    }

    #[test]
    fn refuses_an_assets_directory_that_is_not_there() {
        let missing = Path::new("definitely/not/a/bundle");

        let resolved = resolve_assets(Some(missing), BUNDLE);

        assert!(resolved.is_err_and(|message| message.contains("definitely/not/a/bundle")));
    }

    #[test]
    fn prefers_an_explicit_directory_over_the_embedded_bundle() {
        let directory = std::env::temp_dir();

        let resolved = resolve_assets(Some(&directory), BUNDLE);

        assert_eq!(resolved, Ok(Assets::Directory(directory)));
    }

    #[test]
    fn uses_the_embedded_bundle_when_nothing_is_asked_for() {
        assert_eq!(resolve_assets(None, BUNDLE), Ok(Assets::Embedded(BUNDLE)));
    }

    #[test]
    fn accepts_a_build_without_a_bundle() {
        // Nothing was asked for, and the bundle may simply not have been built.
        assert_eq!(resolve_assets(None, &[]), Ok(Assets::None));
    }

    #[test]
    fn names_the_media_type_of_every_kind_of_file_the_bundle_holds() {
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(
            content_type("assets/index-abc123.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            content_type("assets/index-abc123.css"),
            "text/css; charset=utf-8"
        );
        assert_eq!(content_type("favicon.svg"), "image/svg+xml");
        assert_eq!(content_type("unknown.bin"), "application/octet-stream");
        assert_eq!(content_type("README"), "application/octet-stream");
    }

    /// A defeater raised on the leaf, as a page asks for it.
    fn raise() -> serde_json::Value {
        serde_json::json!({
            "label": "raise",
            "id": "overreach",
            "description": "The claim goes beyond its ground.",
            "until": null,
            "from_hold": null,
        })
    }

    fn source_of(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("argument").join("a.inka")).expect("the source reads")
    }

    #[tokio::test]
    async fn a_recording_server_writes_a_defeater_raised_from_its_page() {
        // Arrange
        let dir = project_with_a_defeater();

        // Act
        let answer = decide_as("iwata", dir.path(), Some("leaf"), raise()).await;

        // Assert: the defeater is in the source, after the block it argues
        // against and in its `defeaters:`, with the reviewer's hold on it;
        // the answer names it and the record.
        assert_eq!(answer["outcome"], "recorded", "{answer}");
        assert_eq!(answer["defeaters"], serde_json::json!(["fiat:overreach"]));
        let source = source_of(dir.path());
        assert!(source.contains("fiat overreach {"), "{source}");
        assert!(source.contains("defeaters: overreach"), "{source}");
        let written = records_of(dir.path(), "iwata");
        assert_eq!(written.len(), 1);
        assert_eq!(written[0]["target"], "fiat:overreach");
        assert_eq!(written[0]["comment"], "raised in review");
        assert_eq!(written[0]["frontend"], "serve");
    }

    #[tokio::test]
    async fn a_read_only_server_writes_no_defeater() {
        // Arrange
        let dir = project_with_a_defeater();
        let before = source_of(dir.path());
        let body = serde_json::json!({
            "target": "leaf",
            "view_hash": node_of(&page_for("iwata", dir.path()).await, "leaf")["view_hash"],
            "side": "pro",
            "decision": raise(),
        })
        .to_string();

        // Act
        let response = send(
            read_only(dir.path(), Assets::None),
            Method::POST,
            DECISIONS_PATH,
            &OWN_PAGE,
            Some(&body),
        )
        .await;

        // Assert
        // The path is simply not there to post to.
        assert!(!response.status().is_success(), "{}", response.status());
        assert_eq!(source_of(dir.path()), before);
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_defeater_that_does_not_come_from_the_server_s_own_page_is_refused() {
        // Arrange: each request is one header away from a valid one.
        let dir = project_with_a_defeater();
        let before = source_of(dir.path());
        let body = serde_json::json!({
            "target": "leaf",
            "view_hash": node_of(&page_for("iwata", dir.path()).await, "leaf")["view_hash"],
            "side": "pro",
            "decision": raise(),
        })
        .to_string();
        let attempts: [(&str, Vec<(&str, &str)>); 3] = [
            (
                "no token",
                vec![
                    ("host", HOST),
                    ("origin", "http://127.0.0.1:8080"),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "another site's page",
                vec![
                    ("host", HOST),
                    ("origin", "https://evil.example"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "a foreign name pointed at loopback",
                vec![
                    ("host", "evil.example:8080"),
                    ("origin", "http://evil.example:8080"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
        ];

        for (what, headers) in attempts {
            // Act
            let response = send(
                recording(dir.path()),
                Method::POST,
                DECISIONS_PATH,
                &headers,
                Some(&body),
            )
            .await;

            // Assert: refused for where it comes from, not for its core,
            // which is the server's.
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{what}");
            assert_eq!(body_of(response).await, guard_refusal(what), "{what}");
        }
        assert_eq!(source_of(dir.path()), before);
        assert!(!dir.path().join("records").exists());
    }

    // The routes a page that computes in the browser uses (#446). The page's
    // part is played here by the native core over the files it was handed,
    // as the Wasm build does in the browser.

    use inka_core::files::Files;

    /// The snapshot `GET /api/files` answers with, as JSON.
    async fn snapshot_of(app: Router) -> serde_json::Value {
        let response = send(app, Method::GET, FILES_PATH, &[("host", HOST)], None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .expect("a snapshot says it is not cached"),
            "no-store"
        );
        serde_json::from_str(&body_of(response).await).expect("the snapshot is JSON")
    }

    /// The first bytes of a PNG image, which is all the route looks at.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    /// The files of a snapshot, decoded.
    fn files_of_snapshot(snapshot: &serde_json::Value) -> Files {
        snapshot["files"]
            .as_object()
            .expect("the files of a snapshot")
            .iter()
            .map(|(path, content)| {
                (
                    path.clone(),
                    Base64::decode_vec(content.as_str().expect("base64 text")).expect("base64"),
                )
            })
            .collect()
    }

    /// What a page sends to have `writes` written on `snapshot`'s state:
    /// the records appended to a record file as the lines appended, which
    /// the snapshot's bytes of the file are followed by; every other file
    /// whole.
    fn write_body(snapshot: &serde_json::Value, writes: &Files) -> String {
        let read = files_of_snapshot(snapshot);
        let mut files = serde_json::Map::new();
        let mut append: Vec<String> = Vec::new();
        for (path, content) in writes {
            let is_record_file = path.starts_with("records/")
                && !path.starts_with("records/views/")
                && Path::new(path).extension().is_some_and(|e| e == "jsonl");
            if is_record_file {
                let before = read.get(path).cloned().unwrap_or_default();
                let added = content
                    .strip_prefix(before.as_slice())
                    .expect("a record file is appended to");
                append.extend(
                    std::str::from_utf8(added)
                        .expect("UTF-8")
                        .lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_owned),
                );
            } else {
                files.insert(path.clone(), Base64::encode_string(content).into());
            }
        }
        serde_json::json!({"state": snapshot["state"], "files": files, "append": append})
            .to_string()
    }

    /// The defeater a page raises on `leaf` from `files`, as `approver`:
    /// the argument file with it written in, and the hold on it.
    fn raised_on(files: &Files, approver: &str) -> inka_core::files::Decided {
        let page = serde_json::to_value(
            inka_core::files::page(
                files,
                Some(inka_core::counting::Reviewing::unsigned(approver)),
                inka_core::identity::Issuers::shipped(),
                &inka_core::queue::QueueChoice::default(),
            )
            .expect("inside"),
        )
        .expect("JSON");
        let leaf = page["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["id"] == "leaf")
            .expect("leaf")
            .clone();
        let request = serde_json::json!({
            "target": "leaf",
            "view_hash": leaf["view_hash"],
            "side": leaf["side"],
            "decision": {
                "label": "raise",
                "id": "worry",
                "description": "it may not hold",
                "until": null,
                "from_hold": null,
            },
        });
        let decided = inka_core::files::decide(
            files,
            approver,
            serde_json::from_value(request).expect("a request"),
            crate::review::now(),
            inka_core::identity::Issuers::shipped(),
            None,
        )
        .expect("inside");
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        decided
    }

    /// The decision a page makes on `files`: an acceptance of `leaf`, by
    /// `approver`, at the clock's instant, for `device` when it signs.
    fn decided_on(
        files: &Files,
        approver: &str,
        device: Option<&Device>,
    ) -> inka_core::files::Decided {
        let reviewing = match device {
            Some(device) => inka_core::counting::Reviewing::signed(device.signer()),
            None => inka_core::counting::Reviewing::unsigned(approver),
        };
        let page = serde_json::to_value(
            inka_core::files::page(
                files,
                Some(reviewing),
                inka_core::identity::Issuers::shipped(),
                &inka_core::queue::QueueChoice::default(),
            )
            .expect("inside"),
        )
        .expect("JSON");
        let hash = page["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|node| node["id"] == "leaf")
            .expect("leaf")["view_hash"]
            .as_str()
            .expect("a hash")
            .to_owned();
        let decided = inka_core::files::decide(
            files,
            approver,
            serde_json::from_str(&acceptance("leaf", &hash)).expect("a request"),
            crate::review::now(),
            inka_core::identity::Issuers::shipped(),
            device,
        )
        .expect("inside");
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        decided
    }

    #[tokio::test]
    async fn a_snapshot_holds_what_the_core_reads_and_the_page_from_it_is_the_server_s() {
        // Arrange
        let dir = project();
        std::fs::write(dir.path().join("notes.txt"), "not the project's").expect("written");

        // Act
        let snapshot = snapshot_of(read_only(dir.path(), Assets::None)).await;
        let files = files_of_snapshot(&snapshot);

        // Assert: the files the core reads, and nothing else.
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(names, ["argument/a.inka", "inka.toml"]);
        assert_eq!(
            snapshot["project"],
            page_of(read_only(dir.path(), Assets::None)).await["project"]
        );
        let mut from_files = serde_json::to_value(
            inka_core::files::page(
                &files,
                None,
                inka_core::identity::Issuers::shipped(),
                &inka_core::queue::QueueChoice::default(),
            )
            .expect("inside"),
        )
        .expect("JSON");
        from_files["project"] = snapshot["project"].clone();
        assert_eq!(
            from_files,
            page_of(read_only(dir.path(), Assets::None)).await
        );
    }

    #[tokio::test]
    async fn each_kind_of_image_is_shown_with_its_own_type() {
        // Arrange: the first bytes of each image type that is shown.
        let images: [(&str, &[u8], &str); 4] = [
            ("figure.png", PNG, "image/png"),
            (
                "figure.jpg",
                &[0xff, 0xd8, 0xff, 0xe0, 0, 0x10],
                "image/jpeg",
            ),
            ("figure.gif", b"GIF89a\x01\x00\x01\x00", "image/gif"),
            ("figure.webp", b"RIFF\x04\x00\x00\x00WEBPVP8 ", "image/webp"),
        ];
        let dir = project();
        for (name, bytes, _) in &images {
            std::fs::write(dir.path().join("argument").join(name), bytes).expect("written");
        }

        for (name, _, expected) in &images {
            // Act
            let response = call(
                read_only(dir.path(), Assets::None),
                Method::GET,
                &format!("/api/files/argument/{name}"),
            )
            .await;

            // Assert
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .expect("a type"),
                expected,
                "{name}"
            );
            assert!(
                response
                    .headers()
                    .get(header::CONTENT_DISPOSITION)
                    .expect("a disposition")
                    .to_str()
                    .expect("text")
                    .starts_with("inline"),
                "{name}"
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_SECURITY_POLICY)
                    .expect("a policy"),
                files::PROJECT_FILE_POLICY,
                "{name}"
            );
        }
    }

    #[tokio::test]
    async fn an_svg_a_figure_may_show_is_shown_as_an_image_and_any_other_is_a_download() {
        // Arrange: one that draws with a style and an image written in it
        // as data, one that refers outside itself, and one that is an SVG
        // by its name alone.
        let dir = project();
        let write = |name: &str, content: &str| {
            std::fs::write(dir.path().join("argument").join(name), content).expect("written");
        };
        write(
            "drawn.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>rect { fill: red }</style>\
             <rect/><image href=\"data:image/png;base64,iVBORw0KGgo=\"/></svg>",
        );
        write(
            "outside.svg",
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"https://example.org/x.png\"/></svg>",
        );
        write("named.svg", "not an SVG at all");
        let answer = async |name: &str| {
            let response = call(
                read_only(dir.path(), Assets::None),
                Method::GET,
                &format!("/api/files/argument/{name}"),
            )
            .await;
            let header = |name| {
                response
                    .headers()
                    .get(name)
                    .expect("the header")
                    .to_str()
                    .expect("text")
                    .to_owned()
            };
            (
                header(header::CONTENT_TYPE),
                header(header::CONTENT_DISPOSITION),
                header(header::CONTENT_SECURITY_POLICY),
                header(header::X_CONTENT_TYPE_OPTIONS),
            )
        };

        // Act
        let drawn = answer("drawn.svg").await;
        let outside = answer("outside.svg").await;
        let named = answer("named.svg").await;

        // Assert: the one a project could load as a figure is an image,
        // under the policy that lets it draw; the others are saved.
        assert_eq!(drawn.0, "image/svg+xml");
        assert!(drawn.1.starts_with("inline"), "{}", drawn.1);
        assert_eq!(drawn.2, files::PROJECT_SVG_POLICY);
        assert_eq!(drawn.3, "nosniff");
        for other in [outside, named] {
            assert_eq!(other.0, "application/octet-stream");
            assert!(other.1.starts_with("attachment"), "{}", other.1);
            assert_eq!(other.2, files::PROJECT_FILE_POLICY);
            assert_eq!(other.3, "nosniff");
        }
    }

    #[tokio::test]
    async fn a_file_of_the_project_is_read_and_nothing_outside_it_or_in_git() {
        // Arrange
        let dir = project();
        std::fs::write(dir.path().join("argument/figure.png"), PNG).expect("written");
        std::fs::write(
            dir.path().join("argument/figure.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
        )
        .expect("written");
        std::fs::create_dir(dir.path().join(".git")).expect("made");
        std::fs::write(dir.path().join(".git/config"), "[core]").expect("written");
        let outside = tempfile::tempdir().expect("a directory");
        std::fs::write(outside.path().join("secret"), "outside").expect("written");

        // Act & Assert
        let image = call(
            read_only(dir.path(), Assets::None),
            Method::GET,
            "/api/files/argument/figure.png",
        )
        .await;
        assert_eq!(image.status(), StatusCode::OK);
        assert_eq!(
            image.headers().get(header::CONTENT_TYPE).expect("a type"),
            "image/png"
        );
        // Shown, under a policy that lets it do nothing else.
        assert_eq!(
            image
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .expect("a policy"),
            files::PROJECT_FILE_POLICY
        );
        assert!(
            image
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .expect("a disposition")
                .to_str()
                .expect("text")
                .starts_with("inline")
        );
        // Anything that is not a plain image is a download, never a page.
        let svg = call(
            read_only(dir.path(), Assets::None),
            Method::GET,
            "/api/files/argument/figure.svg",
        )
        .await;
        assert_eq!(svg.status(), StatusCode::OK);
        assert_eq!(
            svg.headers().get(header::CONTENT_TYPE).expect("a type"),
            "application/octet-stream"
        );
        assert!(
            svg.headers()
                .get(header::CONTENT_DISPOSITION)
                .expect("a disposition")
                .to_str()
                .expect("text")
                .starts_with("attachment")
        );
        // Held to the digest the local view holds: served while the bytes
        // have it, refused once they no longer do.
        let digest = files::sha256_hex(PNG);
        let held = call(
            read_only(dir.path(), Assets::None),
            Method::GET,
            &format!("/api/files/argument/figure.png?sha256={digest}"),
        )
        .await;
        assert_eq!(held.status(), StatusCode::OK);
        std::fs::write(dir.path().join("argument/figure.png"), b"changed").expect("written");
        let changed = call(
            read_only(dir.path(), Assets::None),
            Method::GET,
            &format!("/api/files/argument/figure.png?sha256={digest}"),
        )
        .await;
        assert_eq!(changed.status(), StatusCode::CONFLICT);
        for path in [
            "/api/files/.git/config",
            "/api/files/argument/%2E%2E/%2E%2E/etc/passwd",
            "/api/files/argument",
            "/api/files/argument/missing.png",
        ] {
            let response = call(read_only(dir.path(), Assets::None), Method::GET, path).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret"),
                dir.path().join("argument/link"),
            )
            .expect("linked");
            let response = call(
                read_only(dir.path(), Assets::None),
                Method::GET,
                "/api/files/argument/link",
            )
            .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn what_a_page_s_decision_wrote_is_written_as_review_writes_it() {
        // Arrange
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::OK);
        let written = records(dir.path());
        assert_eq!(written.len(), 1);
        assert_eq!(written[0]["target"], "fiat:leaf");
        assert_eq!(written[0]["frontend"], "serve");
    }

    #[tokio::test]
    async fn a_record_another_reviewer_added_since_the_page_read_makes_the_write_fail() {
        // Arrange: sato has a record file the page reads, and appends to it
        // after; the target's hash does not change.
        let dir = project();
        std::fs::create_dir(dir.path().join("records")).expect("made");
        std::fs::write(dir.path().join("records/sato.jsonl"), "").expect("written");
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        let sato = decided_on(&files_of_snapshot(&snapshot), "sato", None);
        std::fs::write(
            dir.path().join("records/sato.jsonl"),
            &sato.writes["records/sato.jsonl"],
        )
        .expect("sato records");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(records(dir.path()), Vec::<serde_json::Value>::new());
    }

    #[tokio::test]
    async fn records_are_appended_after_a_last_record_that_ends_no_line() {
        // Arrange: iwata's file holds one record and no final line ending.
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let first = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        let line = first.writes["records/iwata.jsonl"].clone();
        let trimmed = line.strip_suffix(b"\n").expect("a line").to_vec();
        std::fs::create_dir_all(dir.path().join("records")).expect("made");
        std::fs::write(dir.path().join("records/iwata.jsonl"), &trimmed).expect("written");
        let snapshot = snapshot_of(recording(dir.path())).await;
        let body = serde_json::json!({
            "state": snapshot["state"],
            "files": {},
            "append": [said_again(&line)],
        });

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&body.to_string()),
        )
        .await;

        // Assert: two records, each on its own line.
        assert_eq!(response.status(), StatusCode::OK);
        let written = std::fs::read_to_string(dir.path().join("records/iwata.jsonl"))
            .expect("the file reads");
        assert_eq!(written.lines().count(), 2, "{written}");
        assert!(written.ends_with('\n'));
        assert_eq!(records(dir.path()).len(), 2);
    }

    /// The record of `line` said again with a comment: another record, one
    /// line, as a page sends it.
    fn said_again(line: &[u8]) -> String {
        let record = serde_json::from_str::<inka_core::record::node::Record>(
            std::str::from_utf8(line).expect("UTF-8").trim_end(),
        )
        .expect("a record");
        let mut fields = record.fields();
        fields.comment = Some("said again".to_owned());
        serde_json::to_string(&inka_core::record::node::Record::new(fields).expect("a record"))
            .expect("a record serializes")
    }

    #[tokio::test]
    async fn an_argument_file_takes_one_defeater_and_nothing_else() {
        // Arrange
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let files = files_of_snapshot(&snapshot);
        let (name, before) = files
            .iter()
            .find(|(name, _)| name.starts_with("argument/"))
            .map(|(name, content)| {
                (
                    name.clone(),
                    String::from_utf8(content.clone()).expect("UTF-8"),
                )
            })
            .expect("an argument file");
        let mut sources = inka_core::source::SourceMap::new();
        let file_id = sources.add_file(name.clone().into(), before.clone());
        let raised = inka_core::format::with_defeater(
            file_id,
            &before,
            "leaf",
            &inka_core::format::NewDefeater {
                id: "worry",
                description: "it may not hold",
                until: None,
            },
            &std::collections::HashMap::<String, String>::new(),
        )
        .expect("parses")
        .expect("leaf is there");
        let body = |after: &str| {
            serde_json::json!({
                "state": snapshot["state"],
                "files": {name.clone(): Base64::encode_string(after.as_bytes())},
            })
            .to_string()
        };

        // Act & Assert: anything else is refused, and writes nothing.
        for other in [
            raised.replace("the claim", "another claim"),
            before.replace("the claim", "x"),
        ] {
            let response = send(
                recording(dir.path()),
                Method::POST,
                WRITE_PATH,
                &OWN_PAGE,
                Some(&body(&other)),
            )
            .await;
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{other}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&name)).expect("reads"),
            before
        );
        // One defeater, as the core writes it, without the reviewer's hold
        // on it that a raise writes in the same step, is refused too.
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&body(&raised)),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body_of(response).await.contains("raised in review"),
            "the refusal names the hold"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&name)).expect("reads"),
            before
        );
        // The raise, with its hold, is written.
        let decided = raised_on(&files, "iwata");
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(dir.path().join(&name)).expect("reads"),
            decided.writes[&name]
        );
        assert!(
            std::fs::read_to_string(dir.path().join("records/iwata.jsonl"))
                .expect("the hold is written")
                .contains("raised in review")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn nothing_is_written_through_a_link() {
        // Arrange: the record directory is a link to a directory outside.
        let dir = project();
        let outside = tempfile::tempdir().expect("a directory");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("records")).expect("a link");
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            std::fs::read_dir(outside.path()).expect("lists").count(),
            0,
            "nothing written outside"
        );
    }

    /// Makes a pipe at `path`, with no writer.
    #[cfg(unix)]
    fn pipe_at(path: &Path) {
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pipe_is_not_found_and_not_waited_on() {
        // Arrange
        let dir = project();
        pipe_at(&dir.path().join("argument/figure.png"));

        // Act: a pipe with no writer would hold a blocking open forever.
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            send(
                recording(dir.path()),
                Method::GET,
                &format!("{FILES_PATH}/argument/figure.png"),
                &[("host", HOST)],
                None,
            ),
        )
        .await
        .expect("answered without waiting for a writer");

        // Assert
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_read_that_became_a_pipe_makes_the_write_a_change() {
        // Arrange: a decision on the snapshot; then the reviewer's record
        // file, or an argument file the page computed from, is a pipe.
        for what in ["records/iwata.jsonl", "argument/a.inka"] {
            let dir = project();
            std::fs::create_dir(dir.path().join("records")).expect("made");
            std::fs::write(dir.path().join("records/iwata.jsonl"), "").expect("written");
            let snapshot = snapshot_of(recording(dir.path())).await;
            let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
            std::fs::remove_file(dir.path().join(what)).expect("removed");
            pipe_at(&dir.path().join(what));

            // Act
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                send(
                    recording(dir.path()),
                    Method::POST,
                    WRITE_PATH,
                    &OWN_PAGE,
                    Some(&write_body(&snapshot, &decided.writes)),
                ),
            )
            .await
            .expect("answered without waiting for a writer");

            // Assert
            assert_eq!(response.status(), StatusCode::CONFLICT, "{what}");
        }
    }

    #[tokio::test]
    async fn an_argument_file_gone_since_the_page_read_it_makes_the_write_a_change() {
        // Arrange
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = raised_on(&files_of_snapshot(&snapshot), "iwata");
        std::fs::remove_file(dir.path().join("argument/a.inka")).expect("removed");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_record_file_made_after_the_page_saw_it_missing_is_not_appended_to() {
        // Arrange: the store is there, without the reviewer's file, which
        // someone makes after the page read the project.
        let dir = project();
        std::fs::create_dir(dir.path().join("records")).expect("made");
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        std::fs::write(dir.path().join("records/iwata.jsonl"), "unseen\n").expect("written");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("records/iwata.jsonl")).expect("reads"),
            "unseen\n"
        );
    }

    #[tokio::test]
    async fn a_stored_view_is_held_to_the_hash_its_name_is() {
        // Arrange
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        let (view_name, view) = decided
            .writes
            .iter()
            .find(|(name, _)| name.starts_with("records/views/"))
            .map(|(name, content)| (name.clone(), content.clone()))
            .expect("the decision stores its view");
        let other_name = format!("records/views/{}.json", "0".repeat(64));
        let attempts = [
            (view_name.clone(), b"null".to_vec()),
            (view_name, b"{}".to_vec()),
            (other_name, view),
        ];

        for (name, content) in attempts {
            // Act
            let body = serde_json::json!({
                "state": snapshot["state"],
                "files": {name.clone(): Base64::encode_string(&content)},
            })
            .to_string();
            let response = send(
                recording(dir.path()),
                Method::POST,
                WRITE_PATH,
                &OWN_PAGE,
                Some(&body),
            )
            .await;

            // Assert
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{name}"
            );
        }
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_view_stored_after_the_page_read_the_project_is_a_change() {
        // Arrange: the page read no stored view; the same view is stored
        // after it read the project, by another writer.
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        let (view_name, view) = decided
            .writes
            .iter()
            .find(|(name, _)| name.starts_with("records/views/"))
            .map(|(name, content)| (name.clone(), content.clone()))
            .expect("the decision stores its view");
        let stored = dir.path().join(&view_name);
        std::fs::create_dir_all(stored.parent().expect("a directory")).expect("made");
        std::fs::write(&stored, &view).expect("written");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert: nothing written; the page reads the project again.
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(!dir.path().join("records/iwata.jsonl").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_values_file_a_link_takes_elsewhere_after_the_page_read_is_a_change() {
        // Arrange: the manifest names its values through a plain directory.
        let dir = project();
        std::fs::write(dir.path().join("values.toml"), "v = \"root\"\n").expect("written");
        std::fs::create_dir_all(dir.path().join("nested/deeper")).expect("made");
        std::fs::write(dir.path().join("nested/values.toml"), "v = \"nested\"\n").expect("written");
        std::fs::create_dir(dir.path().join("alias")).expect("made");
        let manifest = std::fs::read_to_string(dir.path().join("inka.toml")).expect("read");
        std::fs::write(
            dir.path().join("inka.toml"),
            manifest.replace("files = []", "files = [\"alias/../values.toml\"]"),
        )
        .expect("written");
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        // The directory becomes a link: the core now reads the other values.
        std::fs::remove_dir(dir.path().join("alias")).expect("removed");
        std::os::unix::fs::symlink(dir.path().join("nested/deeper"), dir.path().join("alias"))
            .expect("a link");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(!dir.path().join("records/iwata.jsonl").exists());
    }

    #[tokio::test]
    async fn a_page_writes_only_its_reviewer_s_records_views_and_argument_files() {
        // Arrange
        let dir = project();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let files = files_of_snapshot(&snapshot);
        let sato = decided_on(&files, "sato", None);
        let sato_file = sato.writes["records/sato.jsonl"].clone();
        let sato_line = std::str::from_utf8(&sato_file)
            .expect("UTF-8")
            .lines()
            .last()
            .expect("a record")
            .to_owned();
        let body = |files: serde_json::Value, append: &[&str]| {
            serde_json::json!({"state": snapshot["state"], "files": files, "append": append})
                .to_string()
        };
        let attempts = [
            (
                "the manifest",
                body(
                    serde_json::json!({"inka.toml": Base64::encode_string(b"[project]")}),
                    &[],
                ),
            ),
            (
                "another reviewer's file, sent whole",
                body(
                    serde_json::json!({"records/sato.jsonl": Base64::encode_string(&sato_file)}),
                    &[],
                ),
            ),
            (
                "another reviewer's record, appended to the own file",
                body(serde_json::json!({}), &[sato_line.as_str()]),
            ),
        ];

        for (what, body) in attempts {
            // Act
            let response = send(
                recording(dir.path()),
                Method::POST,
                WRITE_PATH,
                &OWN_PAGE,
                Some(&body),
            )
            .await;

            // Assert
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what}"
            );
        }
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_signing_server_signs_what_its_page_wrote_and_writes_only_signed_records() {
        // Arrange
        let dir = project();
        let device = iwata_s_device();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let session: serde_json::Value = serde_json::from_str(
            &body_of(send(app(), Method::GET, SESSION_PATH, &[("host", HOST)], None).await).await,
        )
        .expect("JSON");
        let certificate = session["reviewer"]["certificate"]
            .as_str()
            .expect("a signing server hands its page the certificate");
        let certified = Device::certified(
            inka_core::identity::certificate_of(
                certificate,
                inka_core::identity::Issuers::shipped(),
            )
            .expect("the certificate holds"),
            inka_core::identity::Issuers::shipped(),
            u64::try_from(jiff::Timestamp::now().as_second()).expect("after 1970"),
        )
        .expect("valid");
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", Some(&certified));
        let addressed =
            String::from_utf8(decided.writes["records/iwata.jsonl"].clone()).expect("UTF-8");

        // An addressed record is not written as it is.
        let unsigned = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // Act: the page has it signed, then writes it.
        let line = addressed.lines().last().expect("a line");
        let signed = send(
            app(),
            Method::POST,
            SIGN_PATH,
            &OWN_PAGE,
            Some(&serde_json::json!({"records": [line]}).to_string()),
        )
        .await;
        assert_eq!(signed.status(), StatusCode::OK);
        let signed: serde_json::Value = serde_json::from_str(&body_of(signed).await).expect("JSON");
        let signed_line = signed["records"][0].as_str().expect("a signed line");
        let mut writes = decided.writes.clone();
        writes.insert(
            "records/iwata.jsonl".to_owned(),
            format!("{signed_line}\n").into_bytes(),
        );
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::OK);
        let record = serde_json::from_str::<inka_core::record::node::Record>(
            records(dir.path())[0].to_string().as_str(),
        )
        .expect("a record")
        .verified(inka_core::identity::Issuers::shipped())
        .expect("it verifies");
        assert_eq!(record.signature().expect("signed").key_id, device.key_id());
    }

    /// A project with a policy and a defeater no record
    /// registers.
    fn project_with_a_policy() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest is written");
        std::fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { draft, pdr }\ncurrent pdr\n",
        )
        .expect("the policy is written");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory is created");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: cell\n    \
             defeaters: doubt\n}\n\nfiat cell {\n    ```\n    the cell\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n",
        )
        .expect("the argument is written");
        dir
    }

    #[tokio::test]
    async fn a_page_has_its_records_signed_and_written() {
        // Arrange
        let dir = project_with_a_policy();
        let device = iwata_s_device();
        let app = recording_signed("iwata", Some(iwata_s_device()), dir.path());

        // Act: the page starts the session, which registers the defeater:
        // the core drafts a record, the server signs it and writes it.
        let (started, written) = start_through_the_page(&app).await;

        // Assert: the store of the project loads, and holds the record,
        // signed with the key on the device.
        assert_eq!(started.failed, None);
        assert_eq!(written, Some(StatusCode::OK));
        let stored = inka_core::records::load(
            &dir.path().join("records"),
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the store loads");
        let [record] = stored.on_nodes() else {
            panic!("one record: {stored:?}");
        };
        assert_eq!(record.target().to_string(), "fiat:doubt");
        assert_eq!(record.signature().expect("signed").key_id, device.key_id());
        assert!(record.signer().is_some(), "verified as it was loaded");
    }

    #[tokio::test]
    async fn a_record_of_another_record_version_is_not_written() {
        // Arrange: a page of a project, and a record of the session's
        // reviewer with another record version, made now.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let other = serde_json::json!({
            "v": 4,
            "target": "fiat:doubt",
            "view_hash": "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29",
            "side": "con",
            "label": "hold",
            "comment": "why",
            "re": null,
            "ancestors": [],
            "tags": [],
            "reviewer": "iwata",
            "timestamp": crate::review::now(),
            "phase": "pdr",
            "until": null,
            "policy_hash": null,
            "frontend": "serve",
            "key_id": null,
            "sig": null,
            "cert": null,
        });
        let mut writes = Files::new();
        writes.insert(
            "records/iwata.jsonl".to_owned(),
            format!("{other}\n").into_bytes(),
        );

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;

        // Assert: refused, naming both versions, and nothing written.
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(response).await;
        assert!(
            said.contains("record version 4 is not read: this inka reads record version 3"),
            "{said}"
        );
        assert!(!dir.path().join("records/iwata.jsonl").exists());
    }

    /// The decision on a part of the policy a page makes on `files` as
    /// `approver`: with `device`, as a session that signs.
    fn decided_on_part(
        files: &Files,
        approver: &str,
        decision: &serde_json::Value,
        device: Option<&Device>,
    ) -> inka_core::files::Decided {
        let page = inka_core::files::policy_page(
            files,
            Some(inka_core::counting::Reviewing::unsigned(approver)),
            inka_core::identity::Issuers::shipped(),
            None,
        )
        .expect("inside");
        let page = serde_json::to_value(page).expect("JSON");
        let request = serde_json::json!({
            "version": page["proposal"]["version"],
            "replaced": page["proposal"]["proposed"],
            "decision": decision,
        });
        inka_core::files::decide_on_part_in(
            files,
            approver,
            serde_json::from_value(request).expect("a request"),
            crate::review::now(),
            inka_core::identity::Issuers::shipped(),
            device,
            inka_core::record::node::Frontend::Serve,
        )
        .expect("inside")
    }

    /// The path, relative to the project, of the one stored version among
    /// `writes`.
    fn stored_version_of(writes: &Files) -> String {
        writes
            .keys()
            .find(|path| path.starts_with("records/policies/"))
            .expect("a record on a part stores the version")
            .clone()
    }

    #[tokio::test]
    async fn a_record_on_a_part_is_written_with_the_version_of_the_policy_it_stores() {
        // Arrange: a page of a session that records unsigned accepts a part
        // of the policy of a project.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        assert!(
            matches!(decided.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            decided.response
        );
        let version = stored_version_of(&decided.writes);

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert: the record on the part and the version are there, as
        // `inka review --policy` leaves them, and the store loads.
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read(dir.path().join(&version)).expect("the version is stored"),
            decided.writes[&version]
        );
        let stored = inka_core::records::load(
            &dir.path().join("records"),
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the store loads");
        let [record] = stored.on_parts() else {
            panic!("one record on a part: {stored:?}");
        };
        assert_eq!(record.part().to_string(), "current");
        assert_eq!(
            record.frontend(),
            inka_core::record::node::Frontend::Serve,
            "made in inka serve"
        );
        assert_eq!(stored.versions().len(), 1);

        // And a second record of the same version keeps the stored version
        // as it is, read by the page that writes it.
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "hold", "part": "phases", "comment": "why two?"}),
            None,
        );
        assert_eq!(
            decided.writes.keys().collect::<Vec<_>>(),
            ["records/iwata.jsonl"],
            "the version is stored already"
        );
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(records(dir.path()).len(), 2);
    }

    #[tokio::test]
    async fn a_version_of_the_policy_is_stored_only_as_itself_and_with_a_record_on_a_part() {
        // Arrange
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        let version = stored_version_of(&decided.writes);
        // The version without its record; another text under its name; and
        // a name that is no hash.
        let alone: Files = [(version.clone(), decided.writes[&version].clone())].into();
        let mut edited = decided.writes.clone();
        edited.insert(version.clone(), b"current draft\n".to_vec());
        let mut misnamed = decided.writes.clone();
        let text = misnamed.remove(&version).expect("the version");
        misnamed.insert("records/policies/latest.inkapolicy".to_owned(), text);

        for (what, writes, says) in [
            (
                "a version alone",
                &alone,
                "is stored with a record on a part of the policy, in the same write; the write \
                 carries none",
            ),
            ("another text", &edited, "its text hashes to"),
            (
                "a name that is no hash",
                &misnamed,
                "its name is not the hash of a version",
            ),
        ] {
            // Act
            let response = send(
                app(),
                Method::POST,
                WRITE_PATH,
                &OWN_PAGE,
                Some(&write_body(&snapshot, writes)),
            )
            .await;

            // Assert: refused, and nothing written.
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what}"
            );
            let said = body_of(response).await;
            assert!(said.contains(says), "{what}: {said}");
            assert!(!dir.path().join("records").exists(), "{what}");
        }
    }

    /// The canonical text of the policy `text`, and where its version is
    /// stored, relative to the project.
    fn version_of(text: &str) -> (String, Vec<u8>) {
        let mut sources = inka_core::source::SourceMap::new();
        let file = sources.add_file("other.inkapolicy".into(), text.to_owned());
        let parsed = inka_core::policy::parse(file, text);
        assert!(parsed.errors.is_empty(), "the policy reads");
        let canonical = inka_core::policy::canonical::canonical(&parsed.policy);
        let hex = canonical.version.to_string().replace("sha256:", "");
        (
            format!("records/policies/{hex}.inkapolicy"),
            canonical.text.into_bytes(),
        )
    }

    #[tokio::test]
    async fn a_valid_version_that_is_not_the_one_in_the_file_is_not_stored() {
        // Arrange: a record on a part of the policy in the file, sent with
        // a version that holds what its name says and is another policy.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        let mut writes = decided.writes.clone();
        writes.remove(&stored_version_of(&decided.writes));
        let (name, text) = version_of("phases { draft, pdr }\ncurrent draft\n");
        writes.insert(name, text);

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;

        // Assert: refused, and neither the record nor the version written.
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(response).await;
        assert!(
            said.contains("is not the version of the policy in the file"),
            "{said}"
        );
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_policy_edited_since_the_page_read_it_makes_the_write_of_its_version_a_change() {
        // Arrange: the page decides on the policy it read; the file is
        // edited before the write.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        std::fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { draft, pdr }\ncurrent draft\n",
        )
        .expect("the policy is edited");

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_version_under_a_name_in_uppercase_is_refused_and_nothing_is_written() {
        // Arrange: the bytes of the version in the file, under the hash
        // spelled in uppercase, which is not how the core spells it.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        let version = stored_version_of(&decided.writes);
        let hex = version
            .trim_start_matches("records/policies/")
            .trim_end_matches(".inkapolicy");
        let shouted = format!("records/policies/{}.inkapolicy", hex.to_uppercase());
        assert_ne!(shouted, version, "the hash has a letter");
        let mut writes = decided.writes.clone();
        let text = writes.remove(&version).expect("the version");
        writes.insert(shouted.clone(), text);

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;

        // Assert: neither the record file nor a version under either name.
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(response).await;
        assert!(
            said.contains("its name is not the hash of a version"),
            "{said}"
        );
        assert!(!dir.path().join("records/iwata.jsonl").exists());
        assert!(!dir.path().join(&shouted).exists());
        assert!(!dir.path().join(&version).exists());
    }

    #[tokio::test]
    async fn a_file_under_the_name_of_the_version_is_never_replaced() {
        // Arrange: the page decides; then something that is not the version
        // appears under its name.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let accept = serde_json::json!({"label": "accept", "part": "current", "comment": null});
        let decided = decided_on_part(&files_of_snapshot(&snapshot), "iwata", &accept, None);
        let version = stored_version_of(&decided.writes);
        std::fs::create_dir_all(dir.path().join("records/policies")).expect("the directory");
        std::fs::write(dir.path().join(&version), "current draft\n").expect("another text");

        // Act: the write on the snapshot that saw no such file; then the
        // same write on a snapshot that read the file as it is.
        let unseen = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;
        let seen = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot_of(app()).await, &decided.writes)),
        )
        .await;

        // Assert: a file that came after the page read the project is a
        // change, whatever it holds; one the page read is refused. Neither
        // replaces it, and no record is appended.
        assert_eq!(unseen.status(), StatusCode::CONFLICT);
        assert_eq!(seen.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(seen).await;
        assert!(
            said.contains("a stored version is never replaced"),
            "{said}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&version)).expect("the file"),
            "current draft\n"
        );
        assert!(!dir.path().join("records/iwata.jsonl").exists());
    }

    #[tokio::test]
    async fn a_version_stored_after_the_page_read_the_project_makes_the_write_a_change() {
        // Arrange: the page decides; before its write another session
        // stores the same version.
        let dir = project_with_a_policy();
        let app = || recording(dir.path());
        let snapshot = snapshot_of(app()).await;
        let decided = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &serde_json::json!({"label": "accept", "part": "current", "comment": null}),
            None,
        );
        let version = stored_version_of(&decided.writes);
        std::fs::create_dir_all(dir.path().join("records/policies")).expect("the directory");
        std::fs::write(dir.path().join(&version), &decided.writes[&version]).expect("the version");

        // Act
        let response = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert: the page reads the project again, and nothing is appended.
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(!dir.path().join("records/iwata.jsonl").exists());
    }

    /// The device `device` as the core of a page holds it: its certificate
    /// alone, held valid now.
    fn alone(device: &Device) -> Device {
        let issuers = inka_core::identity::Issuers::shipped();
        let line = device.certificate_line().expect("the certificate line");
        Device::certified(
            inka_core::identity::certificate_of(&line, issuers).expect("the certificate holds"),
            issuers,
            u64::try_from(jiff::Timestamp::now().as_second()).expect("after 1970"),
        )
        .expect("the certificate is valid now")
    }

    /// The one line `writes` appends to the records of iwata.
    fn line_of(writes: &Files) -> String {
        String::from_utf8(writes["records/iwata.jsonl"].clone())
            .expect("UTF-8")
            .trim_end()
            .to_owned()
    }

    /// Has the server sign `lines`, as a page of its own asks.
    async fn sign(app: Router, lines: &[&str]) -> axum::response::Response {
        send(
            app,
            Method::POST,
            SIGN_PATH,
            &OWN_PAGE,
            Some(&serde_json::json!({ "records": lines }).to_string()),
        )
        .await
    }

    #[tokio::test]
    async fn a_server_that_signs_signs_the_draft_on_a_part_and_writes_it_with_its_version() {
        // Arrange: a server with a device. The core of its page holds the
        // certificate alone and drafts the record on a part for the key.
        let dir = project_with_a_policy();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let snapshot = snapshot_of(app()).await;
        let files = files_of_snapshot(&snapshot);
        let accept = serde_json::json!({"label": "accept", "part": "current", "comment": null});
        let drafted = decided_on_part(&files, "iwata", &accept, Some(&alone(&iwata_s_device())));
        assert!(
            matches!(drafted.response, DecisionResponse::Recorded { .. }),
            "{:?}",
            drafted.response
        );
        let version = stored_version_of(&drafted.writes);
        let draft = line_of(&drafted.writes);

        // Act: the draft is not written as it is; signed, it is written
        // with the version of the policy, in one write.
        let as_drafted = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &drafted.writes)),
        )
        .await;
        let nothing_yet = !dir.path().join("records").exists();
        let signing = sign(app(), &[&draft]).await;
        assert_eq!(signing.status(), StatusCode::OK);
        let answer: serde_json::Value =
            serde_json::from_str(&body_of(signing).await).expect("JSON");
        let signed = answer["records"][0].as_str().expect("a line").to_owned();
        let mut writes = drafted.writes.clone();
        writes.insert(
            "records/iwata.jsonl".to_owned(),
            format!("{signed}\n").into_bytes(),
        );
        let written = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &writes)),
        )
        .await;

        // Assert: the draft was refused with nothing written.
        assert_eq!(as_drafted.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(as_drafted).await;
        assert!(said.contains("a record does not verify"), "{said}");
        assert!(nothing_yet, "a draft is not written");
        // The signed record is the draft with its signature, under the
        // identifier the draft had, and the store reads it back verified.
        assert_eq!(written.status(), StatusCode::OK);
        let part = |line: &str| match inka_core::record::Recorded::from_line(line) {
            Ok(inka_core::record::Recorded::Part(record)) => record,
            other => panic!("a record on a part: {other:?}"),
        };
        assert_eq!(part(&signed).id(), part(&draft).id());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("records/iwata.jsonl")).expect("the file"),
            format!("{signed}\n")
        );
        assert_eq!(
            std::fs::read(dir.path().join(&version)).expect("the version is stored"),
            drafted.writes[&version]
        );
        let loaded = inka_core::records::load(
            &dir.path().join("records"),
            inka_core::identity::Issuers::shipped(),
        )
        .expect("the store loads, every line verified");
        let [record] = loaded.on_parts() else {
            panic!("one record on a part: {:?}", loaded.on_parts());
        };
        assert_eq!(
            record.signer().map(inka_core::identity::Signer::reviewer),
            Some("iwata")
        );
    }

    /// A device that holds, alone, a certificate of the test issuer for
    /// `reviewer` and the device key `key`, valid up to `valid_before`.
    fn certificate_alone_of(reviewer: &'static str, key: u8, valid_before: u64) -> Device {
        let key = inka_core::identity::test_issuer::device_key(key);
        let certificate = inka_core::identity::test_issuer::Grant {
            reviewer,
            provider: inka_core::identity::Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 0,
            valid_before,
        }
        .issue(
            key.public_key(),
            &inka_core::identity::test_issuer::current(),
        );
        Device::certified(certificate, inka_core::identity::Issuers::shipped(), 0)
            .expect("the certificate holds")
    }

    /// An accept of the part `current`, as a page asks for it.
    fn accept_of_current() -> serde_json::Value {
        serde_json::json!({"label": "accept", "part": "current", "comment": null})
    }

    /// Holds a server signing as iwata over `dir` to refusing each line of
    /// `cases`, alone and beside `draft`, which it would sign: with status
    /// 422, in words that hold `says`, and with nothing signed or written.
    async fn refuses_to_sign(dir: &Path, draft: &str, cases: &[(&str, &str, &str)]) {
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir);
        for (what, line, says) in cases {
            for lines in [vec![*line], vec![draft, *line]] {
                let response = sign(app(), &lines).await;
                assert_eq!(
                    response.status(),
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "{what}"
                );
                let said = body_of(response).await;
                assert!(said.contains(says), "{what}: {said}");
                assert!(!said.contains("\"records\""), "{what}: {said}");
            }
        }
        assert!(!dir.join("records").exists());
    }

    #[tokio::test]
    async fn a_server_signs_no_record_on_a_part_that_is_not_the_draft_of_its_session() {
        // Arrange: a server signing as iwata with one device, and records
        // on a part that are not the draft its page's core writes for it.
        let dir = project_with_a_policy();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let files = files_of_snapshot(&snapshot_of(app()).await);
        let accept = accept_of_current();
        let drafted_under = |approver: &str, device: Option<&Device>| {
            let decided = decided_on_part(&files, approver, &accept, device);
            String::from_utf8(decided.writes[&format!("records/{approver}.jsonl")].clone())
                .expect("UTF-8")
                .trim_end()
                .to_owned()
        };
        let draft = drafted_under("iwata", Some(&alone(&iwata_s_device())));
        // Unsigned: not the draft.
        let unsigned = drafted_under("iwata", None);
        // Drafted under the certificate of another reviewer, and the draft
        // of the session with its reviewer rewritten.
        let of_sato = drafted_under("sato", Some(&certificate_alone_of("sato", 4, u64::MAX)));
        let mut renamed: serde_json::Value = serde_json::from_str(&draft).expect("JSON");
        renamed["reviewer"] = "sato".into();
        let renamed = renamed.to_string();
        // Drafted for iwata under a certificate of another key, and under
        // another certificate of the same key.
        let another_key = drafted_under("iwata", Some(&certificate_alone_of("iwata", 5, u64::MAX)));
        let another_certificate = drafted_under(
            "iwata",
            Some(&certificate_alone_of("iwata", 4, u64::MAX - 1)),
        );
        // Signed already: what the server answered for the draft.
        let signing = sign(app(), &[&draft]).await;
        assert_eq!(signing.status(), StatusCode::OK);
        let answer: serde_json::Value =
            serde_json::from_str(&body_of(signing).await).expect("JSON");
        let signed = answer["records"][0].as_str().expect("a line").to_owned();

        // Act and assert
        let another = "addressed to another key";
        refuses_to_sign(
            dir.path(),
            &draft,
            &[
                (
                    "unsigned",
                    &unsigned,
                    "is signed as the core of the page drafts it",
                ),
                (
                    "another reviewer",
                    &of_sato,
                    "a record of `sato` is not this session's",
                ),
                (
                    "renamed",
                    &renamed,
                    "a record of `sato` is not this session's",
                ),
                ("another key", &another_key, another),
                ("another certificate", &another_certificate, another),
                ("signed already", &signed, "a record that is signed already"),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn a_server_signs_no_record_on_a_part_that_is_not_a_record_a_page_writes_now() {
        // Arrange: the draft of the session, and lines made from it that
        // are no record of this inka, or not one a page of `inka serve`
        // writes at this instant.
        let dir = project_with_a_policy();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let files = files_of_snapshot(&snapshot_of(app()).await);
        let decided = decided_on_part(
            &files,
            "iwata",
            &accept_of_current(),
            Some(&alone(&iwata_s_device())),
        );
        let draft = line_of(&decided.writes);
        let edited = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value: serde_json::Value = serde_json::from_str(&draft).expect("JSON");
            edit(&mut value);
            value.to_string()
        };
        let in_the_browser = edited(&|value| value["frontend"] = "browser".into());
        let hour_ago = (jiff::Timestamp::now() - jiff::Span::new().hours(1))
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let stale = edited(&|value| value["timestamp"] = hour_ago.clone().into());
        let another_version = edited(&|value| value["v"] = 4.into());
        let no_part = edited(&|value| value["target"] = "policy:nothing".into());
        let unknown_field = edited(&|value| value["extra"] = true.into());
        let no_label = edited(&|value| {
            value.as_object_mut().expect("an object").remove("label");
        });

        // Act and assert
        refuses_to_sign(
            dir.path(),
            &draft,
            &[
                (
                    "another front end",
                    &in_the_browser,
                    "is made in inka serve",
                ),
                ("stale", &stale, "minutes from this server's clock"),
                ("not JSON", "{", "not a record"),
                ("another record version", &another_version, "not a record"),
                ("no such part", &no_part, "not a record"),
                ("an unknown field", &unknown_field, "not a record"),
                ("no label", &no_label, "not a record"),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn a_certificate_that_expired_signs_no_record_on_a_part() {
        // Arrange: a server whose certificate was valid when it started and
        // is not at the instant of the draft.
        let dir = project_with_a_policy();
        let issuers = inka_core::identity::Issuers::shipped();
        let key = inka_core::identity::test_issuer::device_key(4);
        let certificate = inka_core::identity::test_issuer::Grant {
            reviewer: "iwata",
            provider: inka_core::identity::Provider::GitHub,
            account: "1001",
            display_name: "Iwata Satoru",
            valid_after: 0,
            valid_before: 1_000,
        }
        .issue(
            key.public_key(),
            &inka_core::identity::test_issuer::current(),
        );
        let expired =
            || Device::new(key.clone(), certificate.clone(), issuers, 500).expect("valid in 1970");
        let app = || recording_signed("iwata", Some(expired()), dir.path());
        let snapshot = snapshot_of(app()).await;
        let accept = serde_json::json!({"label": "accept", "part": "current", "comment": null});
        // A draft stamped now, as a page that did not look at the validity
        // would make it.
        let held_in_1970 =
            Device::certified(certificate.clone(), issuers, 500).expect("valid in 1970");
        let drafted = decided_on_part(
            &files_of_snapshot(&snapshot),
            "iwata",
            &accept,
            Some(&held_in_1970),
        );
        let draft = line_of(&drafted.writes);

        // Act
        let signing = sign(app(), &[&draft]).await;
        let writing = send(
            app(),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &drafted.writes)),
        )
        .await;

        // Assert: nothing is signed, and the draft is not written.
        assert_eq!(signing.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let said = body_of(signing).await;
        assert!(
            said.contains("the signed record does not verify")
                && said.contains("lies outside the certificate's validity"),
            "{said}"
        );
        assert_eq!(writing.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_signing_server_writes_no_record_on_a_part_that_its_key_did_not_sign() {
        // Arrange: a record on a part written unsigned, and one signed by
        // the key of another device of the same reviewer.
        let dir = project_with_a_policy();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let snapshot = snapshot_of(app()).await;
        let files = files_of_snapshot(&snapshot);
        let accept = serde_json::json!({"label": "accept", "part": "current", "comment": null});
        let unsigned = decided_on_part(&files, "iwata", &accept, None);
        let other = {
            let key = inka_core::identity::test_issuer::device_key(5);
            let certificate = inka_core::identity::test_issuer::Grant {
                reviewer: "iwata",
                provider: inka_core::identity::Provider::GitHub,
                account: "1001",
                display_name: "Iwata Satoru",
                valid_after: 0,
                valid_before: u64::MAX,
            }
            .issue(
                key.public_key(),
                &inka_core::identity::test_issuer::current(),
            );
            Device::new(key, certificate, inka_core::identity::Issuers::shipped(), 0)
                .expect("the device signs")
        };
        let by_another_key = decided_on_part(&files, "iwata", &accept, Some(&other));

        // Act and assert
        for (what, decided, says) in [
            (
                "unsigned",
                &unsigned,
                "this session writes records signed with the key on this device",
            ),
            (
                "another key",
                &by_another_key,
                "this session writes records signed with the key on this device",
            ),
        ] {
            let response = send(
                app(),
                Method::POST,
                WRITE_PATH,
                &OWN_PAGE,
                Some(&write_body(&snapshot, &decided.writes)),
            )
            .await;
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what}"
            );
            let said = body_of(response).await;
            assert!(said.contains(says), "{what}: {said}");
        }
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn a_manifest_changed_since_the_page_read_it_makes_the_write_a_change() {
        // Arrange: a page of a project decides, and writes a record. Before
        // it is written the manifest becomes another.
        let dir = project_with_a_defeater();
        let snapshot = snapshot_of(recording(dir.path())).await;
        let decided = decided_on(&files_of_snapshot(&snapshot), "iwata", None);
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"another\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest is written");

        // Act
        let response = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &OWN_PAGE,
            Some(&write_body(&snapshot, &decided.writes)),
        )
        .await;

        // Assert: the project changed, which the page reads again for.
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let said = body_of(response).await;
        assert!(
            said.contains("inka.toml changed after it was read; nothing was written"),
            "{said}"
        );
        assert!(!dir.path().join("records").exists());
    }

    #[tokio::test]
    async fn what_is_signed_is_of_the_session_and_of_now() {
        // Arrange
        let dir = project();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let snapshot = snapshot_of(app()).await;
        let files = files_of_snapshot(&snapshot);
        let sato = decided_on(&files, "sato", None);
        let sato_line = String::from_utf8(sato.writes["records/sato.jsonl"].clone())
            .expect("UTF-8")
            .trim_end()
            .to_owned();
        let iwata = decided_on(&files, "iwata", None);
        let mut long_ago: serde_json::Value = serde_json::from_str(
            String::from_utf8(iwata.writes["records/iwata.jsonl"].clone())
                .expect("UTF-8")
                .trim_end(),
        )
        .expect("JSON");
        long_ago["timestamp"] = "2020-01-01T00:00:00Z".into();

        for (what, line) in [
            ("another reviewer's record", sato_line),
            ("a record stamped long ago", long_ago.to_string()),
            ("not a record", "{}".to_owned()),
        ] {
            // Act
            let response = send(
                app(),
                Method::POST,
                SIGN_PATH,
                &OWN_PAGE,
                Some(&serde_json::json!({"records": [line]}).to_string()),
            )
            .await;

            // Assert
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{what}"
            );
        }
    }

    #[tokio::test]
    async fn signing_and_writing_are_routed_only_where_they_may_be_and_only_from_the_own_page() {
        let dir = project();
        // A read-only server routes neither.
        for path in [SIGN_PATH, WRITE_PATH] {
            let response = send(
                read_only(dir.path(), Assets::None),
                Method::POST,
                path,
                &[("host", HOST)],
                Some("{}"),
            )
            .await;
            // Not routed: what answers is the fallback for the bundle.
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
        }
        // A server that records unsigned does not sign.
        let unsigned = send(
            recording(dir.path()),
            Method::POST,
            SIGN_PATH,
            &OWN_PAGE,
            Some(r#"{"records":[]}"#),
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::SERVICE_UNAVAILABLE);
        // A write that does not come from the server's own page is refused.
        let foreign = send(
            recording(dir.path()),
            Method::POST,
            WRITE_PATH,
            &[
                ("host", HOST),
                ("origin", "http://evil.example"),
                (TOKEN_HEADER, TOKEN),
                (CORE_HEADER, inka_core::version()),
            ],
            Some(r#"{"state":{"files":{},"directories":{}},"files":{}}"#),
        )
        .await;
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            body_of(foreign).await,
            "this request does not come from a page this server served for this run"
        );
        // A snapshot is read only under the server's own name.
        let rebound = send(
            recording(dir.path()),
            Method::GET,
            FILES_PATH,
            &[("host", "evil.example:8080")],
            None,
        )
        .await;
        assert_eq!(rebound.status(), StatusCode::FORBIDDEN);
    }

    /// A request of a scripted session, made from the identifier of the hold
    /// placed earlier in it.
    type Asked = Box<dyn Fn(&str) -> String>;

    #[tokio::test]
    async fn a_session_through_the_page_writes_the_records_the_core_writes_on_the_disk() {
        // Arrange: two copies of one project. On one, each operation is made
        // as a page makes it — the core on the snapshot, the server writing
        // what it wrote; on the other, by the core on the disk, as
        // `inka review` makes it.
        let through_page = project();
        let on_disk = project();
        let app = recording(through_page.path());
        let leaf = hash_of(app.clone(), "leaf").await;
        let root = hash_of(app.clone(), "root").await;
        let operations: [(&str, Asked); 4] = [
            ("accept", Box::new(move |_| acceptance("leaf", &leaf))),
            (
                "hold",
                Box::new(move |_| {
                    format!(
                        r#"{{"target":"root","view_hash":"{root}","side":"pro","decision":{{"label":"hold","comment":"not yet"}}}}"#
                    )
                }),
            ),
            (
                "abstain on the hold",
                Box::new(|hold| {
                    format!(
                        r#"{{"target":null,"view_hash":null,"decision":{{"label":"abstain","comment":"not mine","hold":"{hold}"}}}}"#
                    )
                }),
            ),
            (
                "release the hold",
                Box::new(|hold| {
                    format!(
                        r#"{{"target":null,"view_hash":null,"decision":{{"label":"release","comment":"now it is","hold":"{hold}"}}}}"#
                    )
                }),
            ),
        ];

        // Act
        let mut holds = (String::new(), String::new());
        for (what, request) in &operations {
            let response = send(
                app.clone(),
                Method::POST,
                DECISIONS_PATH,
                &OWN_PAGE,
                Some(&request(&holds.0)),
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK, "{what}");
            let answer: serde_json::Value =
                serde_json::from_str(&body_of(response).await).expect("JSON");
            let disk = inka_core::wire::decide(
                on_disk.path(),
                "iwata",
                serde_json::from_str(&request(&holds.1)).expect("a request"),
                crate::review::now(),
                inka_core::identity::Issuers::shipped(),
                None,
            );
            let disk = serde_json::to_value(&disk).expect("JSON");
            assert_eq!(disk["outcome"], "recorded", "{what}: {disk}");
            if *what == "hold" {
                holds = (
                    answer["records"][0].as_str().expect("an id").to_owned(),
                    disk["records"][0].as_str().expect("an id").to_owned(),
                );
            }
        }

        // Assert: the same records, but for the instant each was made at
        // and the identifiers that follow from it.
        let without_instants = |dir: &Path| {
            records(dir)
                .into_iter()
                .map(|mut record| {
                    record["timestamp"] = serde_json::Value::Null;
                    record["re"] = serde_json::Value::Null;
                    record
                })
                .collect::<Vec<_>>()
        };
        let written = without_instants(through_page.path());
        assert_eq!(written.len(), 4);
        assert_eq!(written, without_instants(on_disk.path()));
    }

    #[tokio::test]
    async fn a_conversion_that_does_not_come_from_the_server_s_own_page_is_refused() {
        // Arrange: each request is one header away from a valid one.
        let dir = project_with_a_policy();
        let app = recording(dir.path());
        let body = r#"{"state":{"files":{},"directories":{}},"roles":[],"online":true}"#;
        let attempts: [(&str, Vec<(&str, &str)>); 5] = [
            (
                "no token",
                vec![
                    ("host", HOST),
                    ("origin", "http://127.0.0.1:8080"),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "a wrong token",
                vec![
                    ("host", HOST),
                    (TOKEN_HEADER, "the-session-tokeX"),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "another site's page",
                vec![
                    ("host", HOST),
                    ("origin", "https://evil.example"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "this server on another port",
                vec![
                    ("host", HOST),
                    ("origin", "http://127.0.0.1:9999"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
            (
                "a foreign name pointed at loopback",
                vec![
                    ("host", "evil.example:8080"),
                    ("origin", "http://evil.example:8080"),
                    (TOKEN_HEADER, TOKEN),
                    (CORE_HEADER, inka_core::version()),
                ],
            ),
        ];

        for (what, headers) in attempts {
            // Act
            let response = raw(
                app.clone(),
                Method::POST,
                ACCOUNTS_PATH,
                &headers,
                Some(body),
            )
            .await;

            // Assert: refused for where it comes from, not for its core,
            // which is the server's.
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{what}");
            assert_eq!(body_of(response).await, guard_refusal(what), "{what}");
        }
        // And the same request from the server's own page gets past the
        // guard: it is answered by the route.
        let own = raw(app, Method::POST, ACCOUNTS_PATH, &OWN_PAGE, Some(body)).await;
        assert_ne!(own.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_request_that_writes_is_held_to_the_core_of_the_server_s_version() {
        // Arrange: a server that signs, which routes every route that
        // writes or signs, and requests one header away from a valid one.
        let dir = project_with_a_policy();
        let app = || recording_signed("iwata", Some(iwata_s_device()), dir.path());
        let own_page_of = |core: Option<&'static str>| {
            let mut headers = vec![
                ("host", HOST),
                ("origin", "http://127.0.0.1:8080"),
                (TOKEN_HEADER, TOKEN),
            ];
            headers.extend(core.map(|core| (CORE_HEADER, core)));
            headers
        };

        for path in [WRITE_PATH, SIGN_PATH, ACCOUNTS_PATH] {
            for core in [Some("0.0.1"), None] {
                // Act
                let response = raw(app(), Method::POST, path, &own_page_of(core), Some("{}")).await;

                // Assert: refused by the guard, as data the page reads.
                assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path} {core:?}");
                let refusal: serde_json::Value =
                    serde_json::from_str(&body_of(response).await).expect("the refusal is JSON");
                assert_eq!(refusal["refused"], "core_version", "{path} {core:?}");
                assert_eq!(refusal["core"], serde_json::json!(core), "{path} {core:?}");
                assert_eq!(refusal["server"], inka_core::version(), "{path} {core:?}");
            }
            // The core of the server's version gets past the guard: the
            // route answers, and refuses a body that is no request of its.
            let own = raw(
                app(),
                Method::POST,
                path,
                &own_page_of(Some(inka_core::version())),
                Some("{}"),
            )
            .await;
            assert_eq!(own.status(), StatusCode::UNPROCESSABLE_ENTITY, "{path}");

            // A request that is not from the server's own page is not told
            // which inka this is, whatever core it states.
            let foreign = raw(
                app(),
                Method::POST,
                path,
                &[("host", HOST), (CORE_HEADER, "0.0.1")],
                Some("{}"),
            )
            .await;
            assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
            assert_eq!(
                body_of(foreign).await,
                "this request does not come from a page this server served for this run",
                "{path}"
            );
        }
        assert!(!dir.path().join("records").exists());

        // Reading is not held to it: a page of another core is handed the
        // session, which says which inka serves, and the files.
        let other = [("host", HOST), (CORE_HEADER, "0.0.1")];
        let session = raw(app(), Method::GET, SESSION_PATH, &other, None).await;
        assert_eq!(session.status(), StatusCode::OK);
        let session: serde_json::Value =
            serde_json::from_str(&body_of(session).await).expect("JSON");
        assert_eq!(session["inka_version"], inka_core::version());
        let files = raw(app(), Method::GET, FILES_PATH, &other, None).await;
        assert_eq!(files.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_read_only_server_routes_no_conversion() {
        // Arrange
        let dir = project_with_a_policy();
        let app = read_only(dir.path(), Assets::None);
        let body = r#"{"state":{"files":{},"directories":{}},"roles":[],"online":false}"#;

        // Act
        let response = raw(app, Method::POST, ACCOUNTS_PATH, &OWN_PAGE, Some(body)).await;

        // Assert: the path is not there to post to.
        assert!(!response.status().is_success(), "{}", response.status());
    }
}

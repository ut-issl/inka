//! The routes of a server that hands a page the project's files instead of
//! computing for it (#446): the page reads the files, computes the page and
//! the decision with the core built as Wasm, has its records signed, and
//! writes back what the decision wrote.
//!
//! - `GET /api/files`: the files the core reads, in one snapshot, with the
//!   state of what was read (`inka_core::files::snapshot`).
//! - `GET /api/files/<path>`: one file inside the project, such as the
//!   image of a figure, read when the page shows it; with `?sha256=<hex>`,
//!   only while its bytes have that digest — the one the local view holds.
//! - `POST /api/sign`: on a server that signs, the records a page wrote for
//!   the session, signed with the key on the device. What is signed is held
//!   to its form, not decided on: a record of the session's reviewer, made
//!   in `inka serve`, at an instant within [`TIMESTAMP_WINDOW`] of this
//!   server's clock, unsigned or addressed to this key.
//! - `POST /api/write`: on a recording server, the files a decision wrote,
//!   written in one step if the files the page computed from are as it read
//!   them, and nothing otherwise. Only what a decision writes is written:
//!   records appended to the reviewer's file, stored views, and argument
//!   files.
//!
//! The write routes sit behind the guard of a recording server, as the
//! decisions do.

use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};

use axum::Json;
use axum::extract::{Path as RoutePath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use inka_core::identity::{Issuers, UNSIGNED_SIG};
use inka_core::manifest::Format;
use inka_core::record::v2::{Frontend, Record};
use inka_core::records;
use inka_core::storage::{
    FileWrite, ReadState, Storage, WireState, WorkingTree, WriteError, path_under,
};
use inka_core::wire;
use serde::{Deserialize, Serialize};
use ssh_key::encoding::base64::{Base64, Encoding};

use super::{App, Recording, content_type};
use crate::review::now;

/// How far the instant of a record may lie from this server's clock, in
/// seconds, for the record to be signed or written: a page stamps a
/// decision with the browser's clock, which this bounds.
pub(super) const TIMESTAMP_WINDOW: i64 = 5 * 60;

/// The snapshot `GET /api/files` answers with.
#[derive(Debug, Serialize)]
struct Snapshot {
    /// What the page remembers in the browser is this project's alone: the
    /// identifier a page of `GET /api/page` carries.
    project: String,
    /// Each file by its path relative to the project, written with `/`, its
    /// bytes in base64.
    files: BTreeMap<String, String>,
    /// What was read, which a write is conditional on.
    state: WireState,
}

/// Answers with the files the core reads, and the state of that reading.
/// Never cached: a reading of files that may have changed by the next.
pub(super) async fn files(State(app): State<App>) -> Response {
    let read = move || {
        let tree = WorkingTree::new(&app.project_dir);
        let files = inka_core::files::snapshot(&tree, &app.project_dir);
        Snapshot {
            project: wire::project_id(&app.project_dir),
            files: files
                .into_iter()
                .map(|(path, content)| (path, Base64::encode_string(&content)))
                .collect(),
            state: tree.state().to_wire(&app.project_dir),
        }
    };
    match tokio::task::spawn_blocking(read).await {
        Ok(snapshot) => ([(header::CACHE_CONTROL, "no-store")], Json(snapshot)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The digest a request for one file may name.
#[derive(Debug, Deserialize)]
pub(super) struct FileQuery {
    sha256: Option<String>,
}

/// Answers with the one file at `path` inside the project, as it is now:
/// the image of a figure, say. Anything that is not a regular file inside
/// the project's directory — once links are followed — or that is in a
/// `.git` directory is not found. When the request names a digest and the
/// file's bytes no longer have it, the answer is 409 and no bytes: the
/// page shows that the file changed instead of what it holds now.
pub(super) async fn file(
    State(app): State<App>,
    RoutePath(path): RoutePath<String>,
    Query(query): Query<FileQuery>,
) -> Response {
    let not_found = || StatusCode::NOT_FOUND.into_response();
    if path
        .split('/')
        .any(|name| name.eq_ignore_ascii_case(".git"))
    {
        return not_found();
    }
    let Ok(target) = path_under(&app.project_dir, &path) else {
        return not_found();
    };
    let read = move || -> io::Result<Vec<u8>> {
        let root = std::fs::canonicalize(&app.project_dir)?;
        let real = std::fs::canonicalize(&target)?;
        let inside = real.strip_prefix(&root).is_ok_and(|below| {
            below.components().all(|component| match component {
                Component::Normal(name) => !name.eq_ignore_ascii_case(".git"),
                _ => false,
            })
        });
        if !inside || !std::fs::metadata(&real)?.is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
        std::fs::read(real)
    };
    match tokio::task::spawn_blocking(read).await {
        Ok(Ok(bytes))
            if query
                .sha256
                .as_deref()
                .is_some_and(|expected| !expected.eq_ignore_ascii_case(&sha256_hex(&bytes))) =>
        {
            StatusCode::CONFLICT.into_response()
        }
        Ok(Ok(bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type(&path)),
                (header::CACHE_CONTROL, "no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Ok(Err(_)) => not_found(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The SHA-256 of `bytes` in lowercase hexadecimal.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;
            // Writing to a `String` cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Records a page asks to have signed, each one line of a record file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SignRequest {
    records: Vec<String>,
}

/// The records signed, in the order asked for, each one line.
#[derive(Debug, Serialize)]
struct Signed {
    records: Vec<String>,
}

/// Why a request to sign or to write is refused.
#[derive(Debug, Serialize)]
struct Refused {
    message: String,
}

fn refused(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(Refused {
            message: message.into(),
        }),
    )
        .into_response()
}

/// Signs the records a page wrote for this server's session, with the key
/// on the device. Routed only on a server that signs, behind the guard.
pub(super) async fn sign(State(app): State<App>, Json(request): Json<SignRequest>) -> Response {
    let Some(recording) = app.recording.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let signed = tokio::task::spawn_blocking(move || signed(&recording, &request.records)).await;
    match signed {
        Ok(Ok(records)) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(Signed { records }),
        )
            .into_response(),
        Ok(Err(message)) => refused(StatusCode::UNPROCESSABLE_ENTITY, message),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Each of `lines`, signed by the session's device, or why one is not.
fn signed(recording: &Recording, lines: &[String]) -> Result<Vec<String>, String> {
    let Some(device) = recording.device.as_ref().filter(|device| device.signs()) else {
        return Err("this server does not sign".to_owned());
    };
    let now = now_seconds();
    lines
        .iter()
        .map(|line| {
            let record = held(recording, line, now)?;
            if let Some(signature) = record.signature() {
                let certificate = device
                    .certificate_line()
                    .map_err(|failure| failure.to_string())?;
                if signature.key_id != device.key_id()
                    || signature.cert != certificate
                    || signature.sig != UNSIGNED_SIG
                {
                    return Err(
                        "a record that is signed already, or addressed to another key, is not \
                         signed again"
                            .to_owned(),
                    );
                }
            }
            let signed = device
                .sign(record.fields())
                .map_err(|failure| failure.to_string())?
                .verified(Issuers::shipped())
                .map_err(|failure| format!("the signed record does not verify: {failure}"))?;
            serde_json::to_string(&signed).map_err(|failure| failure.to_string())
        })
        .collect()
}

/// The record `line` holds, when it is one this session may sign or write:
/// of its reviewer, made in `inka serve`, at an instant within
/// [`TIMESTAMP_WINDOW`] of `now`.
fn held(recording: &Recording, line: &str, now: i64) -> Result<Record, String> {
    let record = Record::from_line(line).map_err(|failure| format!("not a record: {failure}"))?;
    if record.approver() != recording.approver {
        return Err(format!(
            "a record of `{}` is not this session's, which records as `{}`",
            record.approver(),
            recording.approver
        ));
    }
    if record.frontend() != Frontend::Serve {
        return Err("a record a page writes is made in inka serve".to_owned());
    }
    let instant = record
        .timestamp()
        .as_str()
        .parse::<jiff::Timestamp>()
        .map_err(|_| format!("`{}` is not an instant", record.timestamp()))?;
    if (instant.as_second() - now).abs() > TIMESTAMP_WINDOW {
        return Err(format!(
            "the record is stamped {}, more than {} minutes from this server's clock",
            record.timestamp(),
            TIMESTAMP_WINDOW / 60
        ));
    }
    Ok(record)
}

fn now_seconds() -> i64 {
    now()
        .as_str()
        .parse::<jiff::Timestamp>()
        .map_or(0, jiff::Timestamp::as_second)
}

/// The files a decision wrote, to be written if what the page computed
/// from is as it read it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WriteRequest {
    /// The state `GET /api/files` answered with.
    state: WireState,
    /// Each file by its path relative to the project, written with `/`,
    /// with its whole new content in base64.
    files: BTreeMap<String, String>,
}

/// What became of a write.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum WriteOutcome {
    /// Every file was written.
    Written,
    /// The project changed after the page read it; nothing was written,
    /// and the page reads it again.
    Changed { message: String },
    /// The write could not be made; nothing of it remains, or what remains
    /// is said.
    Failed { message: String },
}

/// Writes what a page's decision wrote, in one step, if the files it
/// computed from are as it read them. Routed only on a recording server,
/// behind the guard.
pub(super) async fn write(State(app): State<App>, Json(request): Json<WriteRequest>) -> Response {
    let Some(recording) = app.recording.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let project_dir = app.project_dir.clone();
    let outcome =
        tokio::task::spawn_blocking(move || written(&recording, &project_dir, &request)).await;
    match outcome {
        Ok(Ok(WriteOutcome::Written)) => {
            (StatusCode::OK, Json(WriteOutcome::Written)).into_response()
        }
        Ok(Ok(changed @ WriteOutcome::Changed { .. })) => {
            (StatusCode::CONFLICT, Json(changed)).into_response()
        }
        Ok(Ok(failed @ WriteOutcome::Failed { .. })) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(failed)).into_response()
        }
        Ok(Err(message)) => refused(StatusCode::UNPROCESSABLE_ENTITY, message),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The write `request` asks for, made; or why it is refused before
/// anything is written.
fn written(
    recording: &Recording,
    project_dir: &Path,
    request: &WriteRequest,
) -> Result<WriteOutcome, String> {
    let state = ReadState::from_wire(&request.state, project_dir)
        .map_err(|failure| format!("not the state of a reading: {failure}"))?;
    let format = Format::V2;
    let store = records::store_dir(project_dir, format);
    let own = format!(
        "{}/{}.jsonl",
        records::store_name(format),
        records::file_stem(&store, format, &recording.approver)
    );
    let now = now_seconds();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (name, encoded) in &request.files {
        let path = path_under(project_dir, name).map_err(|failure| failure.to_string())?;
        if !state.covers(&path) {
            return Err(format!(
                "`{name}` was not read by the page, so its write would be on nothing it saw"
            ));
        }
        let content =
            Base64::decode_vec(encoded).map_err(|_| format!("`{name}` is not in base64"))?;
        match allowed(recording, &state, &path, name, &own, &content, now) {
            Ok(()) => {}
            Err(Disallowed::Changed) => {
                return Ok(WriteOutcome::Changed {
                    message: format!("{name} changed after it was read; nothing was written"),
                });
            }
            Err(Disallowed::Refused(message)) => return Err(message),
        }
        writes.push((path, content));
    }
    let files: Vec<FileWrite<'_>> = writes
        .iter()
        .map(|(path, content)| FileWrite { path, content })
        .collect();
    Ok(match WorkingTree::new(project_dir).write(&state, &files) {
        Ok(()) => WriteOutcome::Written,
        Err(changed @ WriteError::Changed { .. }) => WriteOutcome::Changed {
            message: changed.to_string(),
        },
        Err(failure) => WriteOutcome::Failed {
            message: failure.to_string(),
        },
    })
}

/// Why a file of a write is not written.
enum Disallowed {
    /// The file is no longer what the page read: the write is answered as
    /// one on a project that changed.
    Changed,
    /// The page may not write it so.
    Refused(String),
}

impl From<String> for Disallowed {
    fn from(message: String) -> Self {
        Self::Refused(message)
    }
}

/// Whether a page may write `content` at `path` (`name` relative to the
/// project): the reviewer's own record file, with records of the session
/// appended and nothing else changed; a stored view; or an argument file.
fn allowed(
    recording: &Recording,
    state: &ReadState,
    path: &Path,
    name: &str,
    own: &str,
    content: &[u8],
    now: i64,
) -> Result<(), Disallowed> {
    let store = records::store_name(Format::V2);
    let views = format!("{store}/{}/", records::VIEWS_DIR);
    if name == own {
        let before = match std::fs::read(path) {
            Ok(before) => Some(before),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("`{name}` cannot be read: {error}").into()),
        };
        // What is appended is told from what the file holds now, which is
        // what the page read unless it changed since.
        if !state.still_holds(path, before.as_deref()) {
            return Err(Disallowed::Changed);
        }
        let before = before.unwrap_or_default();
        let appended = content.strip_prefix(before.as_slice()).ok_or_else(|| {
            format!("a write of `{name}` appends records to it and changes nothing it holds")
        })?;
        let appended = std::str::from_utf8(appended)
            .map_err(|_| format!("what is appended to `{name}` is not UTF-8"))?;
        if !appended.is_empty() && !appended.ends_with('\n') {
            return Err(format!("what is appended to `{name}` ends a line").into());
        }
        for line in appended.lines() {
            let record = held(recording, line, now)?;
            match (&recording.device, record.signature()) {
                (None, None) => {}
                (None, Some(_)) => {
                    return Err("this session records unsigned".to_owned().into());
                }
                (Some(device), _) => {
                    let verified = record
                        .clone()
                        .verified(Issuers::shipped())
                        .map_err(|failure| format!("a record does not verify: {failure}"))?;
                    let by_this_key = verified
                        .signature()
                        .is_some_and(|signature| signature.key_id == device.key_id());
                    if !by_this_key {
                        return Err(
                            "this session writes records signed with the key on this device"
                                .to_owned()
                                .into(),
                        );
                    }
                }
            }
        }
        return Ok(());
    }
    let one_below = |prefix: &str, extension: &str| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            !rest.is_empty()
                && Path::new(rest)
                    .extension()
                    .is_some_and(|found| found == extension)
        })
    };
    if one_below(&views, "json") && !name[views.len()..].contains('/') {
        serde_json::from_slice::<serde_json::Value>(content)
            .map_err(|_| format!("the stored view `{name}` is not JSON"))?;
        return Ok(());
    }
    if one_below("argument/", "inka") {
        std::str::from_utf8(content).map_err(|_| format!("`{name}` is not UTF-8"))?;
        return Ok(());
    }
    Err(format!(
        "a page writes the records of its reviewer, stored views and argument files; not `{name}`"
    )
    .into())
}

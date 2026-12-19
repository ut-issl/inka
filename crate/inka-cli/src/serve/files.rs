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
//!   A PNG, JPEG, GIF or WebP image, by its bytes, is answered to be shown,
//!   under a policy that lets it do nothing else ([`PROJECT_FILE_POLICY`]);
//!   any other file is answered as a download, never as a page, a script or
//!   an image that could run one.
//! - `POST /api/sign`: on a server that signs, the records a page wrote for
//!   the session, signed with the key on the device. What is signed is held
//!   to its form, not decided on: a record of the session's reviewer, made
//!   in `inka serve`, at an instant within [`TIMESTAMP_WINDOW`] of this
//!   server's clock, unsigned or addressed to this key. A record on a part
//!   of the policy is not signed here: the core writes none under a
//!   certificate alone.
//! - `POST /api/write`: on a recording server, what a decision wrote,
//!   written in one step if the files the page computed from are as it read
//!   them, and nothing otherwise. Only what a decision writes is written:
//!   records appended to the reviewer's file, sent as the lines appended
//!   and not as the file; stored views; an argument file with one
//!   defeater written into it, held to that by the two texts
//!   (`inka_core::format::adds_one_defeater`); and, with a record on a part
//!   of the policy, which a session that records unsigned writes in a
//!   project of format 3, the version of the policy stored under
//!   `records/policies/`, held to the hash its name is. Every file is
//!   written where its path leads inside the project, through no link.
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
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::record::v3;
use inka_core::recording::RAISED_IN_REVIEW;
use inka_core::records;
use inka_core::storage::{
    FileWrite, Read, ReadState, Storage, WireState, WireStateError, WorkingTree, WriteError,
    path_under, read_regular,
};
use inka_core::view::Mode;
use inka_core::wire;
use serde::{Deserialize, Serialize};
use ssh_key::encoding::base64::{Base64, Encoding};

use super::{App, Recording};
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
        let files = inka_core::files::snapshot(&tree, &app.project_dir)?;
        Ok::<_, inka_core::files::SnapshotError>(Snapshot {
            project: wire::project_id(&app.project_dir),
            files: files
                .into_iter()
                .map(|(path, content)| (path, Base64::encode_string(&content)))
                .collect(),
            state: tree.state().to_wire(&app.project_dir),
        })
    };
    match tokio::task::spawn_blocking(read).await {
        Ok(Ok(snapshot)) => ([(header::CACHE_CONTROL, "no-store")], Json(snapshot)).into_response(),
        // A page never computes from part of the project as if it were all.
        Ok(Err(failure)) => refused(StatusCode::INTERNAL_SERVER_ERROR, failure.to_string()),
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
        let real = inside_project(&app.project_dir, &target)?;
        read_opened(&real)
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
        Ok(Ok(bytes)) => project_file(&path, bytes),
        Ok(Err(_)) => not_found(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The policy a file of the project is answered under: it loads nothing,
/// runs nothing, and is a document of its own origin, which no page of the
/// server's can reach into.
pub(super) const PROJECT_FILE_POLICY: &str = "default-src 'none'; sandbox";

/// The type of an image `bytes` is, by its first bytes: PNG, JPEG, GIF or
/// WebP, which show and do nothing; `None` for anything else.
fn raster_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The answer with a file of the project: an image to be shown, or any
/// other file to be saved, never as anything a browser runs.
fn project_file(path: &str, bytes: Vec<u8>) -> Response {
    let name = path.rsplit('/').next().unwrap_or(path);
    // A name in a header is kept to what needs no quoting.
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let (kind, disposition) = match raster_image(&bytes) {
        Some(kind) => (kind, format!("inline; filename=\"{safe}\"")),
        None => (
            "application/octet-stream",
            format!("attachment; filename=\"{safe}\""),
        ),
    };
    let disposition = axum::http::HeaderValue::from_str(&disposition)
        .unwrap_or_else(|_| axum::http::HeaderValue::from_static("attachment"));
    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static(kind),
            ),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::CONTENT_SECURITY_POLICY,
                axum::http::HeaderValue::from_static(PROJECT_FILE_POLICY),
            ),
            (
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                axum::http::HeaderValue::from_static("nosniff"),
            ),
        ],
        bytes,
    )
        .into_response()
}

/// Where `target`, a path under `project_dir`, leads once links are
/// followed, when that is inside the project and in no `.git` directory;
/// not found otherwise.
fn inside_project(project_dir: &Path, target: &Path) -> io::Result<PathBuf> {
    let root = std::fs::canonicalize(project_dir)?;
    let real = std::fs::canonicalize(target)?;
    let inside = real.strip_prefix(&root).is_ok_and(|below| {
        below.components().all(|component| match component {
            Component::Normal(name) => !name.eq_ignore_ascii_case(".git"),
            _ => false,
        })
    });
    if inside {
        Ok(real)
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// The bytes of the regular file at `real`, read from the file opened
/// there: what is checked is the file opened, and the bytes are read from
/// it, so a change of what the path names between the two reads nothing
/// else. The last name is not followed when it is a link, and a pipe is
/// opened without waiting for a writer and refused (`read_regular`).
fn read_opened(real: &Path) -> io::Result<Vec<u8>> {
    read_regular(real, false)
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
                .sign_record(&record)
                .map_err(|failure| failure.to_string())?
                .verified(Issuers::shipped())
                .map_err(|failure| format!("the signed record does not verify: {failure}"))?;
            serde_json::to_string(&signed).map_err(|failure| failure.to_string())
        })
        .collect()
}

/// What is said of a record on a part of the policy where one is not
/// signed: on `POST /api/sign`, and in a write of a session that signs.
const PART_NOT_SIGNED: &str = "a record on a part of the policy is not signed here: a page writes \
                               one only for a session that records unsigned, and `inka review \
                               --policy` writes one signed with the key on this device";

/// The record `line` holds, read in the layout it names: a record v2, or
/// the record v3 a project of format 3 keeps, on a node or on a part of the
/// policy.
fn read_line(line: &str) -> Result<v3::Recorded, String> {
    let not_a_record =
        |failure: inka_core::record::v2::ReadError| format!("not a record: {failure}");
    match v3::node_from_line(line).map_err(not_a_record)? {
        Some(record) => Ok(v3::Recorded::Node(record)),
        None => v3::Recorded::from_line(line).map_err(not_a_record),
    }
}

/// The record on a node `line` holds, when it holds one.
fn on_a_node(line: &str) -> Option<Record> {
    match read_line(line) {
        Ok(v3::Recorded::Node(record)) => Some(record),
        _ => None,
    }
}

/// The version of the records the store of a project of `format` holds.
fn record_version(format: Format) -> u64 {
    match format {
        Format::V2 => inka_core::record::v2::RECORD_VERSION,
        Format::V3 => v3::RECORD_VERSION,
    }
}

/// The record on a node `line` holds, when it is one this session may sign:
/// held as [`held_line`] holds it, and not on a part of the policy.
fn held(recording: &Recording, line: &str, now: i64) -> Result<Record, String> {
    match held_line(recording, line, now)? {
        v3::Recorded::Node(record) => Ok(record),
        v3::Recorded::Part(_) => Err(PART_NOT_SIGNED.to_owned()),
    }
}

/// The record `line` holds, when it is one this session may write: of its
/// reviewer, made in `inka serve`, at an instant within
/// [`TIMESTAMP_WINDOW`] of `now`.
fn held_line(recording: &Recording, line: &str, now: i64) -> Result<v3::Recorded, String> {
    let record = read_line(line)?;
    let frontend = match &record {
        v3::Recorded::Node(record) => record.frontend(),
        v3::Recorded::Part(record) => record.frontend(),
    };
    if record.reviewer() != recording.approver {
        return Err(format!(
            "a record of `{}` is not this session's, which records as `{}`",
            record.reviewer(),
            recording.approver
        ));
    }
    if frontend != Frontend::Serve {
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
    /// with its whole new content in base64: stored views and argument
    /// files. Not the reviewer's record file, whose records come in
    /// `append`.
    #[serde(default)]
    files: BTreeMap<String, String>,
    /// The records appended to the reviewer's record file, each one line,
    /// in order: only what is new, so that a write stays small however long
    /// the file grows.
    #[serde(default)]
    append: Vec<String>,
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
    /// The write could not be made; nothing of it remains, or, when
    /// `partial`, some of it may: what remains is said in `message`.
    Failed {
        message: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        partial: bool,
    },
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
    written_through(recording, project_dir, request, |state, files| {
        WorkingTree::new(project_dir).write(state, files)
    })
}

/// As [`written`], with the conditional write of the working tree made by
/// `write`, which is handed the state the write is conditional on.
fn written_through(
    recording: &Recording,
    project_dir: &Path,
    request: &WriteRequest,
    write: impl FnOnce(&ReadState, &[FileWrite<'_>]) -> Result<(), WriteError>,
) -> Result<WriteOutcome, String> {
    let state =
        ReadState::from_wire(&request.state, project_dir).map_err(|failure| match failure {
            WireStateError::Unrepresentable(_) => failure.to_string(),
            _ => format!("not the state of a reading: {failure}"),
        })?;
    // The state holds the bytes of the files the manifest names, not the way
    // a name with `..` leads to one: a link changed since the page read the
    // project could have the core read another file than the page did.
    if let Err(failure) = inka_core::files::names_still_bound(project_dir) {
        return Ok(WriteOutcome::Changed {
            message: format!("{failure}; nothing was written"),
        });
    }
    // The manifest says which records the store holds, and what the page
    // wrote, it wrote for the manifest it read: under another one a record
    // of the page is of the wrong version, or goes to another store. That is
    // a project that changed, which the page reads again, and no record to
    // refuse.
    let manifest = project_dir.join("inka.toml");
    if state.observed(&manifest) && changed_since(&state, &manifest) {
        return Ok(changed("inka.toml"));
    }
    // The format is read here whether the page read the manifest or not,
    // and the write is conditional on that reading too: a manifest that
    // names another format by the time the files are written makes the
    // write a change, and no record is appended to a store that has stopped
    // holding its version.
    let (format, read) = format_of(project_dir, &state)?;
    let store = records::store_dir(project_dir, format);
    let own = format!(
        "{}/{}.jsonl",
        records::store_name(format),
        records::file_stem(&store, format, &recording.approver)
    );
    let now = now_seconds();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    // The defeaters the argument files gain: each comes with its hold.
    let mut raised: Vec<(String, String)> = Vec::new();
    // The versions of the policy the write stores: each comes with a record
    // on a part.
    let mut stored: Vec<String> = Vec::new();
    if !request.append.is_empty() {
        let path = path_under(project_dir, &own).map_err(|failure| failure.to_string())?;
        match appended(recording, format, &state, &path, &own, &request.append, now) {
            Ok(content) => writes.push((path, content)),
            Err(Disallowed::Changed) => return Ok(changed(&own)),
            Err(Disallowed::Refused(message)) => return Err(message),
        }
    }
    for (name, encoded) in &request.files {
        if name == &own {
            return Err(format!(
                "the records of `{name}` are sent as the lines appended, not as the file"
            ));
        }
        let path = path_under(project_dir, name).map_err(|failure| failure.to_string())?;
        if !state.covers(&path) {
            return Err(format!(
                "`{name}` was not read by the page, so its write would be on nothing it saw"
            ));
        }
        let content =
            Base64::decode_vec(encoded).map_err(|_| format!("`{name}` is not in base64"))?;
        match allowed(project_dir, format, &state, &path, name, &content) {
            Ok(Allowed::Write) => writes.push((path, content)),
            // A view, or a version, that is stored already is kept as it is.
            Ok(Allowed::Kept) => {}
            Ok(Allowed::Stores) => {
                stored.push(name.clone());
                writes.push((path, content));
            }
            Ok(Allowed::Raises(id)) => {
                raised.push((name.clone(), id));
                writes.push((path, content));
            }
            Err(Disallowed::Changed) => return Ok(changed(name)),
            Err(Disallowed::Refused(message)) => return Err(message),
        }
    }
    // A version is stored when a record on a part is written, and by
    // nothing else: one sent with no such record is not stored.
    if let Some(name) = stored.first()
        && !(request.append.iter()).any(|line| matches!(read_line(line), Ok(v3::Recorded::Part(_))))
    {
        return Err(format!(
            "`{name}` is a version of the policy, which is stored with a record on a part of \
             the policy, in the same write; the write carries none"
        ));
    }
    for (name, id) in &raised {
        if !holds_raised(&request.append, id) {
            return Err(format!(
                "`{name}` gains the defeater `{id}`, which is written with the reviewer's hold \
                 on it, `{RAISED_IN_REVIEW}`, in the same write; the write carries none"
            ));
        }
    }
    for (path, _) in &writes {
        if let Err(message) = writable(project_dir, path) {
            // A file the page read that is no longer what it read changed:
            // the page reads the project again, as for any other change.
            if state.observed(path) && changed_since(&state, path) {
                return Ok(changed(&path.display().to_string()));
            }
            return Err(message);
        }
    }
    let files: Vec<FileWrite<'_>> = writes
        .iter()
        .map(|(path, content)| FileWrite { path, content })
        .collect();
    Ok(outcome_of(write(&read, &files)))
}

/// What the page is told of a write: written, a change it reads the
/// project again for, or a failure — `partial` when the write left files
/// behind, a staging file it could not remove among them, which the
/// message names.
fn outcome_of(written: Result<(), WriteError>) -> WriteOutcome {
    match written {
        Ok(()) => WriteOutcome::Written,
        Err(changed @ WriteError::Changed { .. }) => WriteOutcome::Changed {
            message: changed.to_string(),
        },
        Err(failure) => WriteOutcome::Failed {
            partial: matches!(failure, WriteError::Left { .. }),
            message: failure.to_string(),
        },
    }
}

/// Whether one of the records `lines` appends is the reviewer's hold on the
/// defeater `id` that a raise writes with it: a hold on a `fiat` of that id,
/// in the namespace of the node it argues against, with the comment
/// [`RAISED_IN_REVIEW`].
fn holds_raised(lines: &[String], id: &str) -> bool {
    lines
        .iter()
        .filter_map(|line| on_a_node(line))
        .any(|record| {
            let target = record.target();
            record.label() == Label::Hold
                && record.comment() == Some(RAISED_IN_REVIEW)
                && target.kind() == Mode::Fiat
                && (target.id() == id
                    || target
                        .id()
                        .rsplit_once("::")
                        .is_some_and(|(_, last)| last == id))
        })
}

/// Whether the file at `path`, which `state` saw, no longer reads as it saw
/// it: other bytes, gone, or no longer a regular file.
fn changed_since(state: &ReadState, path: &Path) -> bool {
    match read_regular(path, true) {
        Ok(bytes) => !state.still_holds(path, Some(&bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => !state.still_holds(path, None),
        Err(_) => true,
    }
}

fn changed(name: &str) -> WriteOutcome {
    WriteOutcome::Changed {
        message: format!("{name} changed after it was read; nothing was written"),
    }
}

/// Whether the file at `path` may be written where it is: every name from
/// the project's directory down to it is a directory or the file itself,
/// none of them a link, and none of them `.git`; what is not there yet is
/// made there. A link inside the project could take a write anywhere.
fn writable(project_dir: &Path, path: &Path) -> Result<(), String> {
    let below = path
        .strip_prefix(project_dir)
        .map_err(|_| format!("{} is not inside the project", path.display()))?;
    let mut at = project_dir.to_path_buf();
    let names: Vec<_> = below.components().collect();
    for (index, component) in names.iter().enumerate() {
        let Component::Normal(name) = component else {
            return Err(format!("{} is not inside the project", path.display()));
        };
        if name.eq_ignore_ascii_case(".git") {
            return Err(format!("{} is in a .git directory", path.display()));
        }
        at.push(name);
        match std::fs::symlink_metadata(&at) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a link; a page writes no file through one",
                    at.display()
                ));
            }
            Ok(metadata) if index + 1 < names.len() && !metadata.is_dir() => {
                return Err(format!("{} is not a directory", at.display()));
            }
            Ok(metadata) if index + 1 == names.len() && !metadata.is_file() => {
                return Err(format!("{} is not a regular file", at.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("{} cannot be inspected: {error}", at.display())),
        }
    }
    Ok(())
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

/// What the file at `path` reads now, or `None` when it is not there. A
/// file the state saw that can no longer be read — replaced by a
/// directory or a pipe, say — changed since the page read it. A pipe is
/// not waited on: it is opened without blocking and refused.
fn now_holding(state: &ReadState, path: &Path, name: &str) -> Result<Option<Vec<u8>>, Disallowed> {
    match read_regular(path, true) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) if state.observed(path) => Err(Disallowed::Changed),
        Err(error) => Err(format!("`{name}` cannot be read: {error}").into()),
    }
}

/// The reviewer's record file `name` at `path` with the records `lines`
/// appended, when the file still holds what the page read and each line
/// is a record this session may write.
fn appended(
    recording: &Recording,
    format: Format,
    state: &ReadState,
    path: &Path,
    name: &str,
    lines: &[String],
    now: i64,
) -> Result<Vec<u8>, Disallowed> {
    if !state.covers(path) {
        return Err(format!(
            "`{name}` was not read by the page, so its write would be on nothing it saw"
        )
        .into());
    }
    let before = now_holding(state, path, name)?;
    // What is appended to is what the file holds now, which is what the
    // page read unless it changed since. A file the page saw only as a name
    // missing from a listing is appended to only while it is still missing:
    // its bytes, whatever made them, are none the page saw.
    if !state.still_holds(path, before.as_deref()) || (!state.observed(path) && before.is_some()) {
        return Err(Disallowed::Changed);
    }
    for line in lines {
        if line.contains('\n') || line.contains('\r') {
            return Err(format!("a record appended to `{name}` is one line").into());
        }
        let record = match held_line(recording, line, now)? {
            v3::Recorded::Node(record) => record,
            // A record on a part is a record v3, which a session that
            // records unsigned writes as the core built it. One that signs
            // has its records signed where the key is kept, and no record
            // on a part is signed there.
            v3::Recorded::Part(record) => {
                if format != Format::V3 {
                    return Err(format!(
                        "a record v{} is not written to the records of this project, whose \
                         format holds records v{}",
                        v3::RECORD_VERSION,
                        record_version(format)
                    )
                    .into());
                }
                if recording.device.is_some() {
                    return Err(PART_NOT_SIGNED.to_owned().into());
                }
                if record.signature().is_some() {
                    return Err("this session records unsigned".to_owned().into());
                }
                continue;
            }
        };
        // The store of a project holds the records of its format alone: one
        // line of another version and it would no longer load.
        if record.version() != record_version(format) {
            return Err(format!(
                "a record v{} is not written to the records of this project, whose format \
                 holds records v{}",
                record.version(),
                record_version(format)
            )
            .into());
        }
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
    let mut content = before.unwrap_or_default();
    // A last record with no line ending gets one before what follows it.
    if !content.is_empty() && !content.ends_with(b"\n") {
        content.push(b'\n');
    }
    for line in lines {
        content.extend_from_slice(line.as_bytes());
        content.push(b'\n');
    }
    Ok(content)
}

/// What a page may do with a file it asks to write.
enum Allowed {
    /// Write it.
    Write,
    /// Leave it: a stored view that is there already, valid.
    Kept,
    /// Write it: an argument file that gains the defeater of this id.
    Raises(String),
    /// Write it: a version of the policy, stored with a record on a part.
    Stores,
}

/// Whether a page may write `content` at `path` (`name` relative to the
/// project): a stored view, held to the hash its name is; an argument file
/// with one defeater written into it; or, in a project of `format` 3, a
/// version of the policy, held to the hash its name is.
fn allowed(
    project_dir: &Path,
    format: Format,
    state: &ReadState,
    path: &Path,
    name: &str,
    content: &[u8],
) -> Result<Allowed, Disallowed> {
    let store = records::store_name(Format::V2);
    let views = format!("{store}/{}/", records::VIEWS_DIR);
    let policies = format!("{}/{}/", records::store_name(format), records::POLICIES_DIR);
    let one_below = |prefix: &str, extension: &str| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            !rest.is_empty()
                && Path::new(rest)
                    .extension()
                    .is_some_and(|found| found == extension)
        })
    };
    if one_below(&views, "json") && !name[views.len()..].contains('/') {
        records::check_view_file(path, content)
            .map_err(|failure| format!("`{name}`: {failure}"))?;
        // A view is stored under the hash of its content: one that is there
        // and is the view its name says is the same view, and is kept, when
        // the page read it so. One the page did not see — a name missing
        // from the listing it read — came after the page read the project:
        // keeping it would let the record go out on a view the locked check
        // never holds, so the page reads the project again.
        return match now_holding(state, path, name)? {
            Some(existing) if records::check_view_file(path, &existing).is_ok() => {
                if state.observed(path) && state.still_holds(path, Some(&existing)) {
                    Ok(Allowed::Kept)
                } else {
                    Err(Disallowed::Changed)
                }
            }
            _ => Ok(Allowed::Write),
        };
    }
    if format == Format::V3
        && one_below(&policies, records::POLICY_EXTENSION)
        && !name[policies.len()..].contains('/')
    {
        records::check_version_file(path, content)
            .map_err(|failure| format!("`{name}`: {failure}"))?;
        // A version is stored under the hash of its text, as a view is
        // under the hash of its content: one that is there and is that
        // version is kept, when the page read it so, and one the page did
        // not see came after it read the project.
        return match now_holding(state, path, name)? {
            Some(existing) if records::check_version_file(path, &existing).is_ok() => {
                if state.observed(path) && state.still_holds(path, Some(&existing)) {
                    Ok(Allowed::Kept)
                } else {
                    Err(Disallowed::Changed)
                }
            }
            // What is there under the name and is not that version is not
            // replaced: a stored version is never edited, and the store
            // does not load with it, which `inka check` reports.
            Some(_) => Err(format!(
                "`{name}` is there and does not hold the version its name says; a stored \
                 version is never replaced"
            )
            .into()),
            None => Ok(Allowed::Stores),
        };
    }
    if one_below("argument/", "inka") {
        let after = std::str::from_utf8(content).map_err(|_| format!("`{name}` is not UTF-8"))?;
        let Some(before) = now_holding(state, path, name)? else {
            // Gone since the page read it: the project changed.
            if state.observed(path) {
                return Err(Disallowed::Changed);
            }
            return Err(format!(
                "`{name}` is not there: a defeater is written into a file of the argument"
            )
            .into());
        };
        if !state.still_holds(path, Some(&before)) {
            return Err(Disallowed::Changed);
        }
        let before = std::str::from_utf8(&before).map_err(|_| format!("`{name}` is not UTF-8"))?;
        let values = values_of(project_dir)?;
        let mut sources = inka_core::source::SourceMap::new();
        let file_id = sources.add_file(path.to_path_buf(), before.to_owned());
        let id = inka_core::format::adds_one_defeater(file_id, before, after, &values)
            .map_err(|why| format!("`{name}`: {why}"))?;
        return Ok(Allowed::Raises(id));
    }
    Err(format!(
        "a page writes the records of its reviewer, stored views, argument files and, in a \
         project of format 3, the version of the policy a record on a part stores; not `{name}`"
    )
    .into())
}

/// The format of the project, as its manifest names it: which records its
/// store holds. With it, `state` and this reading of the manifest in one
/// state: what a write that rests on the format is conditional on. A
/// manifest `state` saw otherwise makes that state one that matches nothing.
fn format_of(project_dir: &Path, state: &ReadState) -> Result<(Format, ReadState), String> {
    let path = project_dir.join("inka.toml");
    // Read as every file of the project is: a pipe is not waited on.
    let outcome = read_regular(&path, true);
    let mut read = state.clone();
    WorkingTree::new(project_dir).take_in(
        &mut read,
        Read::File {
            path: &path,
            outcome: &outcome,
        },
    );
    let manifest = outcome.map_err(|failure| format!("inka.toml cannot be read: {failure}"))?;
    let manifest = String::from_utf8(manifest).map_err(|_| "inka.toml is not UTF-8".to_owned())?;
    let format = inka_core::manifest::parse_manifest(&manifest)
        .map(|manifest| manifest.project.format)
        .map_err(|failure| format!("inka.toml does not read: {failure}"))?;
    Ok((format, read))
}

/// The project's values, which decide how the description of a defeater is
/// laid out.
fn values_of(project_dir: &Path) -> Result<std::collections::HashMap<String, String>, String> {
    // Read as every file of the project is: a pipe is not waited on.
    let manifest = read_regular(&project_dir.join("inka.toml"), true)
        .map_err(|failure| format!("inka.toml cannot be read: {failure}"))?;
    let manifest = String::from_utf8(manifest).map_err(|_| "inka.toml is not UTF-8".to_owned())?;
    let manifest = inka_core::manifest::parse_manifest(&manifest)
        .map_err(|failure| format!("inka.toml does not read: {failure}"))?;
    inka_core::values::load_values(
        project_dir,
        &manifest.values.files,
        &WorkingTree::new(project_dir),
    )
    .map_err(|failure| failure.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_OF_FORMAT_2: &str = "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n";
    const MANIFEST_OF_FORMAT_3: &str =
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n";

    /// A project of format 2 whose one node is `leaf`.
    fn project_of_format_2() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(dir.path().join("inka.toml"), MANIFEST_OF_FORMAT_2).expect("the manifest");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        )
        .expect("the argument");
        dir
    }

    /// A session that records as `iwata`, unsigned.
    fn iwata() -> Recording {
        Recording {
            approver: "iwata".to_owned(),
            device: None,
            token: String::new(),
            hosts: Vec::new(),
        }
    }

    /// A request that appends one record v2 of `iwata` to a record file its
    /// state saw missing. The state says nothing of the manifest.
    fn appending_a_record_v2() -> WriteRequest {
        use inka_core::record::v2::RecordFields;
        let record = Record::new(RecordFields {
            target: "fiat:leaf".parse().expect("a target"),
            view_hash: "sha256:46cfe84b61664b78e7a65838113d1969e348a105508d33931c5aacf59dcbff29"
                .parse()
                .expect("a hash"),
            side: inka_core::graph::Side::Pro,
            label: Label::Accept,
            comment: None,
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            approver: "iwata".to_owned(),
            timestamp: now(),
            phase: "M1".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::Serve,
            signature: None,
        })
        .expect("a record v2");
        let mut state = WireState::default();
        state.files.insert("records/iwata.jsonl".to_owned(), None);
        WriteRequest {
            state,
            files: BTreeMap::new(),
            append: vec![serde_json::to_string(&record).expect("JSON")],
        }
    }

    #[test]
    fn a_manifest_the_page_did_not_read_that_changes_before_the_write_makes_it_a_change() {
        // Arrange: a write that appends a record v2, on a state without the
        // manifest. The server reads the format, 2, and admits the record;
        // before the files are written the manifest becomes one of format
        // 3, whose store takes no record v2.
        let dir = project_of_format_2();
        let manifest = dir.path().join("inka.toml");
        let request = appending_a_record_v2();

        // Act
        let outcome = written_through(&iwata(), dir.path(), &request, |state, files| {
            std::fs::write(&manifest, MANIFEST_OF_FORMAT_3).expect("the manifest changes");
            WorkingTree::new(dir.path()).write(state, files)
        });

        // Assert: the project changed, and nothing is written.
        let Ok(WriteOutcome::Changed { message }) = &outcome else {
            panic!("a change: {outcome:?}");
        };
        assert!(message.contains("inka.toml"), "{message}");
        assert!(!dir.path().join("records").exists());
    }

    #[test]
    fn a_manifest_the_page_did_not_read_that_stays_as_it_is_lets_the_write_through() {
        // Arrange
        let dir = project_of_format_2();
        let request = appending_a_record_v2();

        // Act
        let outcome = written(&iwata(), dir.path(), &request);

        // Assert
        assert!(matches!(outcome, Ok(WriteOutcome::Written)), "{outcome:?}");
        let written =
            std::fs::read_to_string(dir.path().join("records/iwata.jsonl")).expect("the records");
        assert_eq!(written, format!("{}\n", request.append[0]));
    }

    #[test]
    fn a_write_that_left_a_staging_file_is_a_partial_failure_that_names_it() {
        let staged = PathBuf::from("records/.iwata.jsonl.inka-stage-0");

        let outcome = outcome_of(Err(WriteError::Left {
            path: PathBuf::from("records/iwata.jsonl"),
            source: io::Error::from(io::ErrorKind::PermissionDenied),
            left: vec![staged.clone()],
            changed: Vec::new(),
            unread: Vec::new(),
        }));

        let WriteOutcome::Failed { partial, message } = outcome else {
            panic!("a failure: {outcome:?}");
        };
        assert!(partial);
        assert!(message.contains(&staged.display().to_string()), "{message}");
    }

    #[test]
    fn a_write_that_left_nothing_is_no_partial_failure() {
        let outcome = outcome_of(Err(WriteError::Io {
            path: PathBuf::from("records/iwata.jsonl"),
            source: io::Error::from(io::ErrorKind::PermissionDenied),
        }));

        assert!(
            matches!(outcome, WriteOutcome::Failed { partial: false, .. }),
            "{outcome:?}"
        );
    }
}

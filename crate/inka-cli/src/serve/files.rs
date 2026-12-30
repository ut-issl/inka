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
//!   under a policy that lets it do nothing else ([`PROJECT_FILE_POLICY`]),
//!   and so is an SVG a figure may show (`inka_core::items::shown_as`),
//!   under a policy that lets it draw and nothing else
//!   ([`PROJECT_SVG_POLICY`]); any other file is answered as a download,
//!   never as a page, a script or an image that could run one.
//! - `POST /api/sign`: on a server that signs, the records a page wrote for
//!   the session, signed with the key on the device. What is signed is held
//!   to its form, not decided on: a record of the session's reviewer, made
//!   in `inka serve`, at an instant within [`TIMESTAMP_WINDOW`] of this
//!   server's clock, unsigned or addressed to this key. A record on a part
//!   of the policy is signed as a record on a node is, and only as the
//!   draft addressed to this key: the server holds neither to the argument
//!   or the policy, which the core in the page did.
//! - `POST /api/write`: on a recording server, what a decision wrote,
//!   written in one step if the files the page computed from are as it read
//!   them, and nothing otherwise. Only what a decision writes is written:
//!   records appended to the reviewer's file, sent as the lines appended
//!   and not as the file; stored views; an argument file with one
//!   defeater written into it, held to that by the two texts
//!   (`inka_core::format::adds_one_defeater`); and, with a record on a part
//!   of the policy, the version of the policy stored under
//!   `records/policies/`, held to the hash its name is. On a server that
//!   signs, every record appended, on a node or on a part, verifies under
//!   the certificate of the device: a draft is not written. Every file is
//!   written where its path leads inside the project, through no link.
//!
//! - `POST /api/accounts`: on a recording server, the names in the roles of
//!   the policy converted to accounts, by the function `inka policy
//!   accounts` runs (`crate::policy::convert`), so that the page and the
//!   command write the same file. The request names the roles, none for
//!   every role, says whether GitHub is asked, and carries the state of the
//!   snapshot: the policy file is converted only while it holds what the
//!   page read. Nothing in the request is written: the server computes the
//!   new text of the policy file, writes that file and no record, and
//!   answers with what became of each member.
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
use inka_core::identity::{Device, Issuers, Signable, UNSIGNED_SIG};
use inka_core::items::ImageType;
use inka_core::policy::accounts::ConversionReport;
use inka_core::policy::canonical::version_hash;
use inka_core::record::Recorded;
use inka_core::record::node::{Frontend, Label, Record};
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
use crate::place::writable;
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

/// The policy an SVG of the project is answered under. An SVG draws with
/// the styles written in it and the images written in it as data, which
/// the policy of any other file would refuse; it still loads nothing from
/// anywhere, runs nothing, and is a document of its own origin.
pub(super) const PROJECT_SVG_POLICY: &str =
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";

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
///
/// An SVG is an image to be shown only when it is one a figure may show:
/// named `.svg`, an SVG document by its content, and without a script, an
/// event handler, a `foreignObject` or a reference outside the file — the
/// check a project is loaded with, made on the bytes answered. The page
/// shows it as an image element, where a browser runs no script anyway;
/// the check and the policy hold the same line for an address opened by
/// itself.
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
    let inline = || format!("inline; filename=\"{safe}\"");
    let svg = || inka_core::items::shown_as(name, &bytes) == Some(ImageType::Svg);
    let (kind, disposition, policy) = match raster_image(&bytes) {
        Some(kind) => (kind, inline(), PROJECT_FILE_POLICY),
        None if svg() => (ImageType::Svg.media_type(), inline(), PROJECT_SVG_POLICY),
        None => (
            "application/octet-stream",
            format!("attachment; filename=\"{safe}\""),
            PROJECT_FILE_POLICY,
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
                axum::http::HeaderValue::from_static(policy),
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
///
/// A line is held to its form ([`held_line`]) and to this key: a record on
/// a node is unsigned or the draft addressed to this key, and a record on a
/// part of the policy is that draft and nothing else. What the record says
/// — its target, the hash it names, the version of the policy — is not
/// looked at: the core in the page decided it, and the server decides
/// nothing again. What is signed verifies before it is answered: under the
/// certificate of the device, for the reviewer the certificate names, at an
/// instant the certificate is valid at.
fn signed(recording: &Recording, lines: &[String]) -> Result<Vec<String>, String> {
    let Some(device) = recording.device.as_ref().filter(|device| device.signs()) else {
        return Err("this server does not sign".to_owned());
    };
    let now = now_seconds();
    lines
        .iter()
        .map(|line| match held_line(recording, line, now)? {
            Recorded::Node(record) => {
                if let Some(signature) = record.signature()
                    && !drafted_for(device, signature)?
                {
                    return Err(SIGNED_ALREADY.to_owned());
                }
                signed_by(device, record.fields())
            }
            Recorded::Part(record) => {
                // Only the draft: an unsigned record on a part has another
                // identifier than the signed one, which a release names.
                match record.signature() {
                    Some(signature) if drafted_for(device, signature)? => {}
                    Some(_) => return Err(SIGNED_ALREADY.to_owned()),
                    None => return Err(PART_NOT_DRAFTED.to_owned()),
                }
                signed_by(device, record.fields())
            }
        })
        .collect()
}

/// What is said of a record that carries a signature and is not the draft
/// this device signs.
const SIGNED_ALREADY: &str =
    "a record that is signed already, or addressed to another key, is not signed again";

/// What is said of a record on a part of the policy sent to be signed
/// without the `key_id` and the `cert` of the device.
const PART_NOT_DRAFTED: &str = "a record on a part of the policy is signed as the core of the \
                                page drafts it for this session: with the `key_id` and the \
                                `cert` of this device, and `-` for `sig`";

/// Whether `signature` is that of a draft for `device`: its `key_id` and
/// its `cert`, and the placeholder in place of the signature.
fn drafted_for(
    device: &Device,
    signature: &inka_core::record::node::Signature,
) -> Result<bool, String> {
    let certificate = device
        .certificate_line()
        .map_err(|failure| failure.to_string())?;
    Ok(signature.key_id == device.key_id()
        && signature.cert == certificate
        && signature.sig == UNSIGNED_SIG)
}

/// The record `fields` make, signed by `device` and verified as the store
/// will read it, as one line.
fn signed_by<F>(device: &Device, fields: F) -> Result<String, String>
where
    F: inka_core::identity::Unsigned,
    F::Record: serde::Serialize,
{
    let signed = device.sign(fields).map_err(|failure| failure.to_string())?;
    let signed = Signable::verified(signed, Issuers::shipped())
        .map_err(|failure| format!("the signed record does not verify: {failure}"))?;
    serde_json::to_string(&signed).map_err(|failure| failure.to_string())
}

/// The record `line` holds: the record a project keeps, on a node or on
/// a part of the policy.
fn read_line(line: &str) -> Result<Recorded, String> {
    Recorded::from_line(line).map_err(|failure| format!("not a record: {failure}"))
}

/// The record on a node `line` holds, when it holds one.
fn on_a_node(line: &str) -> Option<Record> {
    match read_line(line) {
        Ok(Recorded::Node(record)) => Some(record),
        _ => None,
    }
}

/// The record `line` holds, when it is one this session may write: of its
/// reviewer, made in `inka serve`, at an instant within
/// [`TIMESTAMP_WINDOW`] of `now`.
fn held_line(recording: &Recording, line: &str, now: i64) -> Result<Recorded, String> {
    let record = read_line(line)?;
    let frontend = match &record {
        Recorded::Node(record) => record.frontend(),
        Recorded::Part(record) => record.frontend(),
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
    // The manifest is read here whether the page read it or not, and the
    // write is conditional on that reading too: a manifest that no longer
    // reads, or names another policy file, by the time the files are
    // written makes the write a change.
    let (manifest, mut read) = manifest_of(project_dir, &state)?;
    let store = records::store_dir(project_dir);
    let own = format!(
        "{}/{}.jsonl",
        records::RECORDS_DIR,
        records::file_stem(&store, &recording.approver)
    );
    let now = now_seconds();
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    // The defeaters the argument files gain: each comes with its hold.
    let mut raised: Vec<(String, String)> = Vec::new();
    // The versions of the policy the write stores: each comes with a record
    // on a part.
    let mut stored: Vec<(String, Vec<u8>)> = Vec::new();
    // The reviewer's file with the records appended. It is written after
    // every other file, as the core writes it (`records::record`): a write
    // that fails part-way leaves no record that names a view, or is on a
    // part of a version, that is not stored.
    let mut record_file: Option<(PathBuf, Vec<u8>)> = None;
    if !request.append.is_empty() {
        let path = path_under(project_dir, &own).map_err(|failure| failure.to_string())?;
        match appended(recording, &state, &path, &own, &request.append, now) {
            Ok(content) => record_file = Some((path, content)),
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
        match allowed(project_dir, &state, &path, name, &content) {
            Ok(Allowed::Write) => writes.push((path, content)),
            // A view, or a version, that is stored already is kept as it is.
            Ok(Allowed::Kept) => {}
            Ok(Allowed::Stores) => {
                stored.push((name.clone(), content.clone()));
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
    if let Some(changed) =
        versions_held(project_dir, &manifest, &state, &mut read, &stored, request)?
    {
        return Ok(changed);
    }
    for (name, id) in &raised {
        if !holds_raised(&request.append, id) {
            return Err(format!(
                "`{name}` gains the defeater `{id}`, which is written with the reviewer's hold \
                 on it, `{RAISED_IN_REVIEW}`, in the same write; the write carries none"
            ));
        }
    }
    writes.extend(record_file);
    in_the_project(project_dir, &state, &read, &writes, write)
}

/// Writes `writes` through `write`, each file where its path leads inside
/// the project, through no link and into no `.git`; or says why one is
/// refused. `state` is what the page read, and `read` what the write is
/// conditional on.
fn in_the_project(
    project_dir: &Path,
    state: &ReadState,
    read: &ReadState,
    writes: &[(PathBuf, Vec<u8>)],
    write: impl FnOnce(&ReadState, &[FileWrite<'_>]) -> Result<(), WriteError>,
) -> Result<WriteOutcome, String> {
    for (path, _) in writes {
        if let Err(message) = writable(project_dir, path, "a page") {
            // A file the page read that is no longer what it read changed:
            // the page reads the project again, as for any other change.
            if state.observed(path) && changed_since(state, path) {
                return Ok(changed(&path.display().to_string()));
            }
            return Err(message);
        }
    }
    // Looked at above for what it says of a path; held by the storage when
    // each file is replaced, under the project's lock, so that a link put
    // there since is not written through.
    let files: Vec<FileWrite<'_>> = writes
        .iter()
        .map(|(path, content)| FileWrite {
            path,
            content,
            within: Some(project_dir),
        })
        .collect();
    match write(read, &files) {
        // What the look above answers, had the path been so then.
        Err(WriteError::Refused { path, .. })
            if state.observed(&path) && changed_since(state, &path) =>
        {
            Ok(changed(&path.display().to_string()))
        }
        Err(refused @ WriteError::Refused { .. }) => Err(refused.to_string()),
        written => Ok(outcome_of(written)),
    }
}

/// Holds the versions of the policy a write stores, `stored` by name and
/// content, to what stores one: a record on a part in the same write, and
/// the policy in the file. `Some` is the change the write is answered with
/// when the policy file is no longer what the page read; an error refuses
/// the write.
fn versions_held(
    project_dir: &Path,
    manifest: &inka_core::manifest::Manifest,
    state: &ReadState,
    read: &mut ReadState,
    stored: &[(String, Vec<u8>)],
    request: &WriteRequest,
) -> Result<Option<WriteOutcome>, String> {
    let Some((first, _)) = stored.first() else {
        return Ok(None);
    };
    // A version is stored when a record on a part is written, and by
    // nothing else: one sent with no such record is not stored.
    let on_a_part = |line: &String| matches!(read_line(line), Ok(Recorded::Part(_)));
    if !request.append.iter().any(on_a_part) {
        return Err(format!(
            "`{first}` is a version of the policy, which is stored with a record on a part of \
             the policy, in the same write; the write carries none"
        ));
    }
    // And the version stored is the one in the file: the policy of the
    // project as it reads now, which the write is conditional on. That a
    // file holds the version its name says does not make it that one.
    let (policy, in_file) = policy_in_file(project_dir, manifest, read)?;
    for (name, content) in stored {
        let sent = std::str::from_utf8(content).map(version_hash);
        if sent != Ok(in_file) {
            // A policy edited since the page read it is a project that
            // changed, which the page reads again.
            if state.observed(&policy) && changed_since(state, &policy) {
                return Ok(Some(changed(&policy.display().to_string())));
            }
            return Err(format!(
                "`{name}` is not the version of the policy in the file, which is {in_file}: a \
                 record on a part stores the version in the file, and no other"
            ));
        }
    }
    Ok(None)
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
        // A record on a part is held as one on a node is: unsigned for a
        // session that records unsigned, and for one that signs, signed
        // with the key on this device, which the draft the core of the
        // page wrote is not until `POST /api/sign` has signed it.
        let (signature, verified) = match held_line(recording, line, now)? {
            Recorded::Node(record) => (
                record.signature().cloned(),
                record.verified(Issuers::shipped()).map(|_| ()),
            ),
            Recorded::Part(record) => (
                record.signature().cloned(),
                record.verified(Issuers::shipped()).map(|_| ()),
            ),
        };
        match (&recording.device, signature) {
            (None, None) => {}
            (None, Some(_)) => {
                return Err("this session records unsigned".to_owned().into());
            }
            (Some(device), signature) => {
                verified.map_err(|failure| format!("a record does not verify: {failure}"))?;
                let by_this_key =
                    signature.is_some_and(|signature| signature.key_id == device.key_id());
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
/// with one defeater written into it; or a version of the policy, held to
/// the hash its name is.
fn allowed(
    project_dir: &Path,
    state: &ReadState,
    path: &Path,
    name: &str,
    content: &[u8],
) -> Result<Allowed, Disallowed> {
    let store = records::RECORDS_DIR;
    let views = format!("{store}/{}/", records::VIEWS_DIR);
    let policies = format!("{store}/{}/", records::POLICIES_DIR);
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
    if one_below(&policies, records::POLICY_EXTENSION) && !name[policies.len()..].contains('/') {
        records::check_version_file(path, content)
            .map_err(|failure| format!("`{name}`: {failure}"))?;
        // A version is stored under the hash of its text, as a view is
        // under the hash of its content, and is never replaced.
        return match now_holding(state, path, name)? {
            None => Ok(Allowed::Stores),
            // A file the page did not see, or saw with other bytes, came
            // after it read the project, whatever it holds: the page reads
            // the project again.
            Some(existing)
                if !state.observed(path) || !state.still_holds(path, Some(&existing)) =>
            {
                Err(Disallowed::Changed)
            }
            // One the page read, and that is the version its name says, is
            // kept as it is.
            Some(existing) if records::check_version_file(path, &existing).is_ok() => {
                Ok(Allowed::Kept)
            }
            // One the page read that is not that version is not replaced:
            // a stored version is never edited, and the store does not load
            // with it, which `inka check` reports.
            Some(_) => Err(format!(
                "`{name}` is there and does not hold the version its name says; a stored \
                 version is never replaced"
            )
            .into()),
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
        "a page writes the records of its reviewer, stored views, argument files and the \
         version of the policy a record on a part stores; not `{name}`"
    )
    .into())
}

/// The manifest of the project, which names its policy file. With it,
/// `state` and this reading of the manifest in one state: what a write is
/// conditional on. A manifest `state` saw otherwise makes that state one
/// that matches nothing.
fn manifest_of(
    project_dir: &Path,
    state: &ReadState,
) -> Result<(inka_core::manifest::Manifest, ReadState), String> {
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
    let manifest = inka_core::manifest::parse_manifest(&manifest)
        .map_err(|failure| format!("inka.toml does not read: {failure}"))?;
    Ok((manifest, read))
}

/// The policy file `manifest` names, and the hash of the version in it as
/// the core reads it: of the canonical form of its text. The reading is
/// taken into `read`, so that the write is conditional on it: a policy
/// edited before the files are written makes the write a change. Nothing is
/// decided here: the file is read and hashed, and no record is looked at.
fn policy_in_file(
    project_dir: &Path,
    manifest: &inka_core::manifest::Manifest,
    read: &mut ReadState,
) -> Result<(PathBuf, inka_core::hash::ViewHash), String> {
    let Some(section) = &manifest.policy else {
        return Err(
            "the project names no policy, so no version of one is stored beside its records"
                .to_owned(),
        );
    };
    // As the core forms it: `inka.toml` may write `/` on every platform.
    let path = project_dir.join(section.file.components().collect::<PathBuf>());
    // Read as every file of the project is: a pipe is not waited on.
    let outcome = read_regular(&path, true);
    WorkingTree::new(project_dir).take_in(
        read,
        Read::File {
            path: &path,
            outcome: &outcome,
        },
    );
    let said = |why: &dyn std::fmt::Display| format!("the policy file cannot be read: {why}");
    let text = String::from_utf8(outcome.map_err(|failure| said(&failure))?)
        .map_err(|failure| said(&failure))?;
    let mut sources = inka_core::source::SourceMap::new();
    let file_id = sources.add_file(path.clone(), text.clone());
    let parse = inka_core::policy::parse(file_id, &text);
    if !parse.errors.is_empty() {
        return Err("the policy file does not read as a policy; `inka check` says why".to_owned());
    }
    let version = inka_core::policy::canonical::canonical(&parse.policy).version;
    Ok((path, version))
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

/// A conversion of the names in the roles of the policy to accounts, as a
/// page asks for it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccountsRequest {
    /// The state `GET /api/files` answered with: the policy file is
    /// converted only while it holds what that reading saw.
    state: WireState,
    /// The roles to convert; every role when there is none.
    #[serde(default)]
    roles: Vec<String>,
    /// Whether GitHub is asked for the account of each GitHub name in those
    /// roles, which sends it the names. The network is used only when the
    /// page asks for it.
    #[serde(default)]
    online: bool,
}

/// What became of a request to convert.
#[derive(Debug)]
enum Converting {
    /// The conversion was made: what became of each member, and whether
    /// the policy file was written.
    Done(ConversionReport),
    /// The project is not what the page read; nothing was written.
    Changed(String),
    /// The conversion cannot be made of this project or of these roles;
    /// nothing was written.
    Refused(String),
    /// GitHub gave no answer to read; nothing was written.
    Unanswered(String),
    /// The policy file could not be written. When `partial`, it was
    /// replaced and could not be put back: it may hold the conversion.
    Failed { message: String, partial: bool },
}

/// Why a conversion failed at the write, as the page is told it.
#[derive(Debug, Serialize)]
struct ConversionFailed {
    message: String,
    /// Set when the policy file may have been changed all the same.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    partial: bool,
}

/// Converts the names in the roles of the policy to accounts and writes
/// the policy file, if it is as the page read it. Routed only on a
/// recording server, behind the guard.
///
/// Answers 200 with the [`ConversionReport`]; 409 when the project changed
/// since the page read it; 422 when the conversion cannot be made; 502 when
/// GitHub gave no answer to read; and 500 when the file could not be
/// written. Every answer but the first has a `message` and wrote nothing,
/// but a 500 with `partial`: the policy file was replaced, the write failed
/// after that and could not be undone, so the file may be changed.
pub(super) async fn accounts(
    State(app): State<App>,
    Json(request): Json<AccountsRequest>,
) -> Response {
    if app.recording.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let project_dir = app.project_dir.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        converted(&project_dir, &request, &crate::policy::ask_github)
    })
    .await;
    match outcome {
        Ok(Converting::Done(report)) => {
            ([(header::CACHE_CONTROL, "no-store")], Json(report)).into_response()
        }
        Ok(Converting::Changed(message)) => refused(StatusCode::CONFLICT, message),
        Ok(Converting::Refused(message)) => refused(StatusCode::UNPROCESSABLE_ENTITY, message),
        Ok(Converting::Unanswered(message)) => refused(StatusCode::BAD_GATEWAY, message),
        Ok(Converting::Failed { message, partial }) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ConversionFailed { message, partial }),
        )
            .into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The conversion `request` asks for, made by the function the command
/// runs, with GitHub asked through `ask` when the request says so.
///
/// Before it, what a write of a page is held to: the names of the manifest
/// lead where they did, the manifest and the policy file are what the page
/// read, and the policy file is written where its path leads inside the
/// project, through no link. The conversion then holds the bytes it reads
/// of the manifest and of the policy file to that reading once more, holds
/// the path of the policy file to the project again once GitHub has
/// answered, and writes under the project's lock only while everything it
/// read is still there.
fn converted(
    project_dir: &Path,
    request: &AccountsRequest,
    ask: crate::policy::Ask<'_>,
) -> Converting {
    use crate::policy::Failure;

    let state = match ReadState::from_wire(&request.state, project_dir) {
        Ok(state) => state,
        Err(failure @ WireStateError::Unrepresentable(_)) => {
            return Converting::Refused(failure.to_string());
        }
        Err(failure) => {
            return Converting::Refused(format!("not the state of a reading: {failure}"));
        }
    };
    let changed = |name: &str| {
        Converting::Changed(format!(
            "{name} changed after it was read; nothing was written"
        ))
    };
    if let Err(failure) = inka_core::files::names_still_bound(project_dir) {
        return Converting::Changed(format!("{failure}; nothing was written"));
    }
    let manifest = project_dir.join("inka.toml");
    if state.observed(&manifest) && changed_since(&state, &manifest) {
        return changed("inka.toml");
    }
    let manifest = match manifest_of(project_dir, &state) {
        Ok((manifest, _)) => manifest,
        Err(message) => return Converting::Refused(message),
    };
    let Some(section) = &manifest.policy else {
        return Converting::Refused(
            "the project names no policy, so there is no role to convert the names of".to_owned(),
        );
    };
    let shown = section.file.display().to_string();
    // As the core forms it: `inka.toml` may write `/` on every platform.
    let policy = project_dir.join(section.file.components().collect::<PathBuf>());
    // A policy the page did not read is not one it showed: there is no
    // reading to hold the file to.
    if !state.observed(&policy) {
        return Converting::Refused(format!(
            "`{shown}` was not read by the page, so its conversion would be of nothing it saw"
        ));
    }
    if changed_since(&state, &policy) {
        return changed(&shown);
    }
    if let Err(message) = writable(project_dir, &policy, "a page") {
        return Converting::Refused(message);
    }
    // What the conversion reads of the manifest and of the policy file is
    // held to what the page read, and to no other file's reading.
    let manifest_file = project_dir.join("inka.toml");
    let seen = |path: &Path, bytes: &[u8]| {
        (path == policy || path == manifest_file) && state.still_holds(path, Some(bytes))
    };
    // What the command prints on standard error is not sent: the findings
    // of a project that does not check are on its page already.
    let mut said = Vec::new();
    let outcome = crate::policy::convert(
        project_dir,
        &request.roles,
        request.online.then_some(ask),
        Some(&seen),
        &mut said,
        false,
    );
    match outcome {
        Ok(Ok(converted)) => Converting::Done(
            converted
                .conversion
                .report(&shown, converted.conversion.text.is_some()),
        ),
        Ok(Err(Failure::Diagnosed)) => Converting::Refused(
            "the project does not check; `inka check` says why; nothing was written".to_owned(),
        ),
        Ok(Err(Failure::Refused(message))) => Converting::Refused(message),
        Ok(Err(Failure::Unanswered(message))) => Converting::Unanswered(message),
        Ok(Err(Failure::Changed(message))) => Converting::Changed(message),
        Ok(Err(Failure::NotWritten(message))) => Converting::Failed {
            message,
            partial: false,
        },
        Ok(Err(Failure::Partial(message))) => Converting::Failed {
            message,
            partial: true,
        },
        // Writing to a `Vec` does not fail.
        Err(failure) => Converting::Failed {
            message: failure.to_string(),
            partial: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n";

    /// A project without a policy whose one node is `leaf`.
    fn project_without_a_policy() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest");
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

    /// The fields of a record of `iwata` on `leaf`, in a project without
    /// phases.
    fn fields() -> inka_core::record::node::NodeFields {
        inka_core::record::node::NodeFields {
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
            reviewer: "iwata".to_owned(),
            timestamp: now(),
            phase: None,
            until: None,
            policy_hash: None,
            frontend: Frontend::Serve,
            signature: None,
        }
    }

    /// A request that appends `line`, a record of `iwata`, to a record file
    /// its state saw missing. The state says nothing of the manifest.
    fn appending(line: &str) -> WriteRequest {
        let mut state = WireState::default();
        state.files.insert("records/iwata.jsonl".to_owned(), None);
        WriteRequest {
            state,
            files: BTreeMap::new(),
            append: vec![line.to_owned()],
        }
    }

    /// A request that appends one record of `iwata` on `leaf`.
    fn appending_a_record() -> WriteRequest {
        appending(&serde_json::to_string(&Record::new(fields()).expect("a record")).expect("JSON"))
    }

    #[test]
    fn a_record_of_another_record_version_is_not_written_to_the_store() {
        // Arrange: a judgement with another record version.
        let dir = project_without_a_policy();
        let line = r#"{"v":4,"target":"fiat:leaf","view_hash":"sha256:3533bbaed5495ec44f18b38f5feac91e6705f359bab42d0fd5b585f5f015523e","side":"pro","label":"accept","comment":null,"re":null,"ancestors":[],"tags":[],"reviewer":"iwata","timestamp":"2026-12-11T10:00:00Z","phase":"M1","until":null,"policy_hash":null,"frontend":"serve","key_id":null,"sig":null,"cert":null}"#;
        let request = appending(line);

        // Act
        let outcome = written(&iwata(), dir.path(), &request);

        // Assert: refused naming both versions, and nothing is written.
        let Err(message) = &outcome else {
            panic!("a refusal: {outcome:?}");
        };
        assert!(
            message.contains("record version 4 is not read: this inka reads record version 3"),
            "{message}"
        );
        assert!(!dir.path().join("records").exists());
    }

    #[test]
    fn a_manifest_the_page_did_not_read_that_changes_before_the_write_makes_it_a_change() {
        // Arrange: a write that appends a record, on a state without the
        // manifest. The server reads the manifest and admits the record;
        // before the files are written the manifest becomes another, which
        // names a policy.
        let dir = project_without_a_policy();
        let manifest = dir.path().join("inka.toml");
        let request = appending_a_record();

        // Act
        let outcome = written_through(&iwata(), dir.path(), &request, |state, files| {
            std::fs::write(
                &manifest,
                format!("{MANIFEST}\n[policy]\nfile = \"project.inkapolicy\"\n"),
            )
            .expect("the manifest changes");
            WorkingTree::new(dir.path()).write(state, files)
        });

        // Assert: the project changed, and nothing is written.
        let Ok(WriteOutcome::Changed { message }) = &outcome else {
            panic!("a change: {outcome:?}");
        };
        assert!(message.contains("inka.toml"), "{message}");
        assert!(!dir.path().join("records").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_link_after_the_look_at_its_path_is_refused_by_the_storage() {
        // Arrange: a write that appends a record to a record file the page
        // read. The server has looked at the path of the file and hands the
        // write to the storage; before the storage takes the lock, the file
        // becomes a link to a file outside the project that holds the same
        // bytes, so nothing the page read has changed.
        let held = "\n";
        let outside = tempfile::tempdir().expect("a temporary directory");
        let target = outside.path().join("elsewhere.jsonl");
        std::fs::write(&target, held).expect("the target");
        let dir = project_without_a_policy();
        let file = dir.path().join("records/iwata.jsonl");
        std::fs::create_dir(dir.path().join("records")).expect("the store");
        std::fs::write(&file, held).expect("the record file");
        let mut request = appending_a_record();
        request.state.files.insert(
            "records/iwata.jsonl".to_owned(),
            Some(sha256_hex(held.as_bytes())),
        );

        // Act
        let outcome = written_through(&iwata(), dir.path(), &request, |state, files| {
            std::fs::remove_file(&file).expect("the record file is removed");
            std::os::unix::fs::symlink(&target, &file).expect("the link");
            WorkingTree::new(dir.path()).write(state, files)
        });
        let unswapped = project_without_a_policy();
        std::fs::create_dir(unswapped.path().join("records")).expect("the store");
        std::fs::write(unswapped.path().join("records/iwata.jsonl"), held).expect("the file");
        let written = written(&iwata(), unswapped.path(), &request);

        // Assert: refused as a path that is a link is, with the file
        // outside as it was and the link still a link; the same write of a
        // project nothing was swapped in is made.
        let Err(message) = &outcome else {
            panic!("a write through a link is refused: {outcome:?}");
        };
        assert!(
            message.ends_with(
                "iwata.jsonl is a link, and the write goes through none; nothing was written"
            ),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("the target"), held);
        assert!(
            std::fs::symlink_metadata(&file)
                .expect("the link")
                .file_type()
                .is_symlink()
        );
        assert!(matches!(written, Ok(WriteOutcome::Written)), "{written:?}");
        assert_eq!(
            std::fs::read_to_string(unswapped.path().join("records/iwata.jsonl"))
                .expect("the records"),
            format!("{held}{}\n", request.append[0])
        );
    }

    #[test]
    fn a_file_the_storage_refuses_that_no_longer_holds_what_the_page_read_is_a_change() {
        // Arrange: a write that appends a record to a record file the page
        // read. By the time the storage refuses the file, it holds other
        // bytes than the page read; in the control it holds the same.
        let held = "\n";
        let project = || {
            let dir = project_without_a_policy();
            std::fs::create_dir(dir.path().join("records")).expect("the store");
            std::fs::write(dir.path().join("records/iwata.jsonl"), held).expect("the file");
            dir
        };
        let (edited, same) = (project(), project());
        let mut request = appending_a_record();
        request.state.files.insert(
            "records/iwata.jsonl".to_owned(),
            Some(sha256_hex(held.as_bytes())),
        );
        let refusing = |dir: &Path, bytes: &'static str| {
            let file = dir.join("records/iwata.jsonl");
            written_through(&iwata(), dir, &request, |_, _| {
                std::fs::write(&file, bytes).expect("the file is written");
                Err(WriteError::Refused {
                    path: file.clone(),
                    reason: format!("{} is a link", file.display()),
                })
            })
        };

        // Act
        let changed = refusing(edited.path(), "edited\n");
        let refused = refusing(same.path(), held);

        // Assert: a change the page reads the project again for, which the
        // route answers with 409; and, with the bytes it read, a refusal.
        let Ok(WriteOutcome::Changed { message }) = &changed else {
            panic!("a file that changed is a change: {changed:?}");
        };
        assert!(message.contains("iwata.jsonl"), "{message}");
        let Err(message) = &refused else {
            panic!("a file as it was read is refused: {refused:?}");
        };
        assert!(
            message.ends_with("is a link; nothing was written"),
            "{message}"
        );
    }

    #[test]
    fn a_manifest_the_page_did_not_read_that_stays_as_it_is_lets_the_write_through() {
        // Arrange
        let dir = project_without_a_policy();
        let request = appending_a_record();

        // Act
        let outcome = written(&iwata(), dir.path(), &request);

        // Assert
        assert!(matches!(outcome, Ok(WriteOutcome::Written)), "{outcome:?}");
        let written =
            std::fs::read_to_string(dir.path().join("records/iwata.jsonl")).expect("the records");
        assert_eq!(written, format!("{}\n", request.append[0]));
    }

    #[test]
    fn the_version_a_record_on_a_part_stores_is_written_before_the_record() {
        // Arrange: a project with a policy, read as a page
        // reads it, and an accept of a part decided on that reading.
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest");
        std::fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { draft, pdr }\ncurrent pdr\n",
        )
        .expect("the policy");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: cell\n}\n\n\
             fiat cell {\n    ```\n    the cell\n    ```\n}\n",
        )
        .expect("the argument");
        let tree = WorkingTree::new(dir.path());
        let files = inka_core::files::snapshot(&tree, dir.path()).expect("the snapshot");
        let state = tree.state().to_wire(dir.path());
        let page = inka_core::files::policy_page(
            &files,
            Some(inka_core::counting::Reviewing::unsigned("iwata")),
            Issuers::shipped(),
            None,
        )
        .expect("inside");
        let page = serde_json::to_value(page).expect("JSON");
        assert_eq!(page["kind"], "policy", "{page}");
        let decided = inka_core::files::decide_on_part_in(
            &files,
            "iwata",
            serde_json::from_value(serde_json::json!({
                "version": page["proposal"]["version"],
                "replaced": page["proposal"]["proposed"],
                "decision": {"label": "accept", "part": "list", "comment": null},
            }))
            .expect("a request"),
            now(),
            Issuers::shipped(),
            None,
            Frontend::Serve,
        )
        .expect("inside");
        let mut request = WriteRequest {
            state,
            files: BTreeMap::new(),
            append: Vec::new(),
        };
        for (path, content) in &decided.writes {
            if Path::new(path)
                .extension()
                .is_some_and(|ext| ext == "jsonl")
            {
                let text = std::str::from_utf8(content).expect("UTF-8");
                request.append.extend(text.lines().map(str::to_owned));
            } else {
                request
                    .files
                    .insert(path.clone(), Base64::encode_string(content));
            }
        }
        assert_eq!(
            (request.append.len(), request.files.len()),
            (1, 1),
            "{:?}",
            decided.response
        );

        // Act: the write is handed its files in the order they are made.
        let mut order = Vec::new();
        let outcome = written_through(&iwata(), dir.path(), &request, |_, files| {
            order = files
                .iter()
                .map(|file| file.path.extension().expect("an extension").to_owned())
                .collect();
            Ok(())
        });

        // Assert: the version first, then the record that is on a part of
        // it, as the core writes the two.
        assert!(matches!(outcome, Ok(WriteOutcome::Written)), "{outcome:?}");
        assert_eq!(order, ["inkapolicy", "jsonl"]);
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

    /// A project whose policy names `bob` as its lead.
    fn project_with_a_role() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(
            dir.path().join("inka.toml"),
            format!("{MANIFEST}\n[policy]\nfile = \"project.inkapolicy\"\n"),
        )
        .expect("the manifest");
        std::fs::write(dir.path().join("project.inkapolicy"), ROLE).expect("the policy");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory");
        std::fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        )
        .expect("the argument");
        dir
    }

    const ROLE: &str = "role lead { bob }\n";

    /// A request to convert every role, asking the provider, from a page
    /// that read the manifest and `policy` as the text of the policy file.
    fn converting(dir: &Path, policy: Option<&str>) -> AccountsRequest {
        let digest = |bytes: &[u8]| Some(sha256_hex(bytes));
        let manifest = std::fs::read(dir.join("inka.toml")).expect("the manifest reads");
        let mut state = WireState::default();
        state
            .files
            .insert("inka.toml".to_owned(), digest(&manifest));
        if let Some(policy) = policy {
            state
                .files
                .insert("project.inkapolicy".to_owned(), digest(policy.as_bytes()));
        }
        AccountsRequest {
            state,
            roles: Vec::new(),
            online: true,
        }
    }

    /// A provider that knows `bob` as the account 42, and does not answer
    /// for a name that is empty.
    fn knows_bob(login: &str) -> Result<Option<String>, String> {
        if login.is_empty() {
            return Err("no login was asked for".to_owned());
        }
        Ok((login == "bob").then(|| "42".to_owned()))
    }

    #[test]
    fn a_conversion_writes_the_policy_file_the_page_read_and_says_what_became_of_each_member() {
        // Arrange
        let dir = project_with_a_role();
        let request = converting(dir.path(), Some(ROLE));

        // Act
        let actual = converted(dir.path(), &request, &knows_bob);

        // Assert
        let Converting::Done(report) = actual else {
            panic!("the conversion is made: {actual:?}");
        };
        assert!(report.written);
        assert_eq!(report.file, "project.inkapolicy");
        assert_eq!(report.changed_roles, ["lead"]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("project.inkapolicy")).expect("the policy"),
            "role lead {\n    // bob\n    id(github:42)\n}\n"
        );
    }

    #[test]
    fn a_policy_file_the_page_read_otherwise_or_not_at_all_is_not_converted() {
        // Arrange: a page that read another text, and one that read none.
        let dir = project_with_a_role();
        let stale = converting(dir.path(), Some("role lead { alice }\n"));
        let unread = converting(dir.path(), None);

        // Act
        let changed = converted(dir.path(), &stale, &knows_bob);
        let refused = converted(dir.path(), &unread, &knows_bob);

        // Assert: a change for the first, a refusal for the second, and the
        // file as it was.
        assert!(matches!(changed, Converting::Changed(_)));
        let Converting::Refused(message) = refused else {
            panic!("a policy the page did not read is refused");
        };
        assert_eq!(
            message,
            "`project.inkapolicy` was not read by the page, so its conversion would be of \
             nothing it saw"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("project.inkapolicy")).expect("the policy"),
            ROLE
        );
    }

    #[test]
    fn a_manifest_edited_since_the_page_read_it_makes_the_conversion_a_change() {
        // Arrange: the manifest names another policy file by now.
        let dir = project_with_a_role();
        let request = converting(dir.path(), Some(ROLE));
        std::fs::write(dir.path().join("other.inkapolicy"), ROLE).expect("the other policy");
        std::fs::write(
            dir.path().join("inka.toml"),
            format!("{MANIFEST}\n[policy]\nfile = \"other.inkapolicy\"\n"),
        )
        .expect("the manifest");

        // Act
        let actual = converted(dir.path(), &request, &knows_bob);

        // Assert: neither file is written.
        assert!(matches!(actual, Converting::Changed(_)));
        for name in ["project.inkapolicy", "other.inkapolicy"] {
            assert_eq!(
                std::fs::read_to_string(dir.path().join(name)).expect("the policy"),
                ROLE
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_file_that_is_a_link_is_not_written_through() {
        // Arrange: the policy file is a link to a file outside the project.
        let outside = tempfile::tempdir().expect("a temporary directory");
        let target = outside.path().join("elsewhere.inkapolicy");
        std::fs::write(&target, ROLE).expect("the target");
        let dir = project_with_a_role();
        let link = dir.path().join("project.inkapolicy");
        std::fs::remove_file(&link).expect("the policy is removed");
        std::os::unix::fs::symlink(&target, &link).expect("the link");
        let request = converting(dir.path(), Some(ROLE));

        // Act
        let actual = converted(dir.path(), &request, &knows_bob);

        // Assert
        let Converting::Refused(message) = actual else {
            panic!("a write through a link is refused");
        };
        assert!(
            message.ends_with("is a link; a page writes no file through one"),
            "{message}"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("the target"), ROLE);
    }

    #[test]
    fn a_provider_that_does_not_answer_writes_nothing_and_is_not_asked_unless_the_page_says_so() {
        // Arrange
        let dir = project_with_a_role();
        let online = converting(dir.path(), Some(ROLE));
        let offline = AccountsRequest {
            online: false,
            ..converting(dir.path(), Some(ROLE))
        };
        let silent = |_: &str| Err("it could not be reached".to_owned());

        // Act
        let unanswered = converted(dir.path(), &online, &silent);
        let unasked = converted(dir.path(), &offline, &silent);

        // Assert
        let Converting::Unanswered(message) = unanswered else {
            panic!("a provider that gives no answer is said");
        };
        assert_eq!(
            message,
            "GitHub cannot be asked for the account of `bob`: it could not be reached; nothing \
             is written"
        );
        let Converting::Done(report) = unasked else {
            panic!("a conversion that asks nothing is made");
        };
        assert!(!report.written);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("project.inkapolicy")).expect("the policy"),
            ROLE
        );
    }

    #[test]
    fn a_policy_edited_while_the_provider_answers_is_a_change_and_keeps_the_edit() {
        // Arrange: the provider answers after the policy was edited.
        let dir = project_with_a_role();
        let request = converting(dir.path(), Some(ROLE));
        let file = dir.path().join("project.inkapolicy");
        let edited = "role lead { bob, carol }\n";
        let slow = |_: &str| {
            std::fs::write(&file, edited).expect("the edit");
            Ok(Some("42".to_owned()))
        };

        // Act
        let actual = converted(dir.path(), &request, &slow);

        // Assert
        assert!(matches!(actual, Converting::Changed(_)), "{actual:?}");
        assert_eq!(std::fs::read_to_string(&file).expect("the policy"), edited);
    }

    #[test]
    fn a_write_that_may_have_left_the_file_changed_is_answered_as_partial() {
        // Arrange and act: the body of each failure at the write.
        let body = |partial: bool| {
            serde_json::to_value(ConversionFailed {
                message: "failed to write".to_owned(),
                partial,
            })
            .expect("JSON")
        };

        // Assert: `partial` is said only when it is so.
        assert_eq!(
            body(true),
            serde_json::json!({"message": "failed to write", "partial": true})
        );
        assert_eq!(
            body(false),
            serde_json::json!({"message": "failed to write"})
        );
    }
}

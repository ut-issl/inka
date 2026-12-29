//! The inka core built as Wasm: the page and the decision of a review,
//! computed from a project's files by the same code the terminal and
//! `inka serve` run.
//!
//! The caller reads the project's files and hands them over as a `Map` from
//! a path relative to the project, written with `/`, to the file's bytes in
//! a `Uint8Array`. Nothing here reads or writes a file, runs `git` or reads
//! a clock: [`decide`] hands back the files it wrote, and its timestamp is
//! the caller's. No record is signed here: the key that signs is not in the
//! page. A session that signs hands over its certificate, and its records
//! are written with the key id and the certificate their signature will
//! carry, `sig` being `-` until the key fills it in where it is kept.
//!
//! The answers are JSON text: the page and the decision's response are
//! those `inka serve` sends, byte for byte, so the native build and this one
//! are compared as text.

use std::collections::BTreeMap;

use inka_core::counting::Reviewing;
use inka_core::files::{self, Files};
use inka_core::identity::{self, Device, Issuers, Signer, outside};
use inka_core::policy::review::Choice as Replaced;
use inka_core::queue::{QueueChoice, QueueOrder, StateFilter};
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Record};
use inka_core::wire::{DecisionRequest, PartDecisionRequest, PreviewRequest};
use serde::Deserialize;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const DECIDED: &'static str = r#"
/**
 * What a decision gave: the response a page reads, as JSON text, and the
 * files the decision created or changed, each with its whole new content,
 * by its path relative to the project.
 */
export interface Decided {
    response: string;
    writes: Map<string, Uint8Array>;
}

/**
 * What the start of a session gave: what it placed, as JSON text with
 * `holds` (each `{covering, target}`), `failed` (`{step, message}` or
 * `null`) and `more` (whether to start again once what was written is signed
 * and written), and the files it created or changed, by path.
 */
export interface Started {
    started: string;
    writes: Map<string, Uint8Array>;
}
"#;

#[wasm_bindgen]
extern "C" {
    /// The `Decided` the TypeScript section declares.
    #[wasm_bindgen(typescript_type = "Decided")]
    pub type DecidedJs;

    /// The `Started` the TypeScript section declares.
    #[wasm_bindgen(typescript_type = "Started")]
    pub type StartedJs;

    /// A `Map` of a project's files.
    #[wasm_bindgen(typescript_type = "Map<string, Uint8Array>")]
    pub type FilesJs;
}

/// The files of `files`, or a `TypeError` naming what is not a path with
/// the bytes of a file.
fn files_of(files: &FilesJs) -> Result<Files, JsValue> {
    let map: &js_sys::Map = files
        .dyn_ref()
        .ok_or_else(|| js_sys::TypeError::new("the files are not a Map"))?;
    let mut read = BTreeMap::new();
    let mut failure = None;
    map.for_each(&mut |value, key| {
        if failure.is_some() {
            return;
        }
        let Some(path) = key.as_string() else {
            failure = Some(js_sys::TypeError::new(
                "a path of the files is not a string",
            ));
            return;
        };
        let Some(bytes) = value.dyn_ref::<js_sys::Uint8Array>() else {
            failure = Some(js_sys::TypeError::new(&format!(
                "the file `{path}` is not a Uint8Array"
            )));
            return;
        };
        read.insert(path, bytes.to_vec());
    });
    match failure {
        Some(error) => Err(error.into()),
        None => Ok(read),
    }
}

fn error(message: &str) -> JsValue {
    js_sys::Error::new(message).into()
}

/// How a page chooses its queue, as JSON text: each list chooses any of
/// its values, and what is left out is not chosen. The names are those of
/// `inka review --state`, `--tag`, `--namespace` and `--order`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Choice {
    state: Vec<String>,
    tag: Vec<String>,
    namespace: Vec<String>,
    order: Option<String>,
}

/// The queue choice `choice` holds, the default when there is none.
fn choice_of(choice: Option<&str>) -> Result<QueueChoice, JsValue> {
    let Some(choice) = choice else {
        return Ok(QueueChoice::default());
    };
    let choice: Choice = serde_json::from_str(choice)
        .map_err(|failure| js_sys::TypeError::new(&format!("not a queue choice: {failure}")))?;
    let states = choice
        .state
        .iter()
        .map(|state| state.parse::<StateFilter>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|message| error(&message))?;
    let order = match &choice.order {
        Some(order) => order
            .parse::<QueueOrder>()
            .map_err(|message| error(&message))?,
        None => QueueOrder::default(),
    };
    Ok(QueueChoice::new(
        states,
        &choice.tag,
        &choice.namespace,
        order,
    ))
}

/// Who signs under `certificate`, one OpenSSH certificate line.
fn signer_of(certificate: &str) -> Result<Signer, JsValue> {
    identity::certified_signer(certificate, Issuers::shipped())
        .map_err(|failure| error(&format!("the certificate does not hold: {failure}")))
}

/// The page of the project made of `files`, as the JSON text `inka serve`
/// sends for it: for no reviewer, for `reviewer` recording unsigned, or —
/// with `certificate`, one OpenSSH certificate line — for the session that
/// signs under it, whose reviewer is the certificate's. The queue is
/// arranged as `choice`, JSON text with the lists `state`, `tag` and
/// `namespace` and the name `order`, chooses; the default without one.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s or `choice` is not a choice, and an `Error` when a path
/// does not name a file inside the project, the certificate does not hold
/// under an issuer key inka ships, or a state or order has no such name.
#[wasm_bindgen]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn page(
    files: &FilesJs,
    reviewer: Option<String>,
    certificate: Option<String>,
    choice: Option<String>,
) -> Result<String, JsValue> {
    let files = files_of(files)?;
    let choice = choice_of(choice.as_deref())?;
    let signer = certificate.as_deref().map(signer_of).transpose()?;
    let reviewing = match (&signer, reviewer.as_deref()) {
        (Some(signer), _) => Some(Reviewing::signed(signer)),
        (None, Some(reviewer)) => Some(Reviewing::unsigned(reviewer)),
        (None, None) => None,
    };
    let page = files::page(&files, reviewing, Issuers::shipped(), &choice)
        .map_err(|outside| error(&outside.to_string()))?;
    serde_json::to_string(&page).map_err(|failure| error(&failure.to_string()))
}

/// A text written for a new block in the project made of `files`, in
/// `namespace` (that of the node it is written on; the root when left out),
/// as the block would read: the JSON text of the preview `inka serve` sends.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s, and an `Error` when a path does not name a file inside
/// the project.
#[wasm_bindgen]
pub fn preview(files: &FilesJs, text: &str, namespace: Option<String>) -> Result<String, JsValue> {
    let files = files_of(files)?;
    let preview = files::preview(
        &files,
        &PreviewRequest {
            text: text.to_owned(),
            namespace,
        },
    )
    .map_err(|outside| error(&outside.to_string()))?;
    serde_json::to_string(&preview).map_err(|failure| error(&failure.to_string()))
}

/// The decision `request` — the JSON text a page sends — of `approver` on
/// the project made of `files`, recorded at `timestamp`, an RFC 3339 UTC
/// instant.
///
/// Without `certificate` the records are written unsigned. With one, one
/// OpenSSH certificate line valid at `timestamp`, the decision is that of
/// the session that signs under it: each record is written with the key id
/// and the certificate its signature will carry and `sig` `-`, for the
/// key to sign where it is kept.
///
/// `frontend` is the front end the records name: `"browser"` for the Web UI
/// opened directly in a browser, `"serve"` or nothing for that of `inka
/// serve`.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s, `request` is not a decision or `frontend` is not one of a
/// page, and an `Error` when a path
/// does not name a file inside the project, `timestamp` is not an instant
/// in the stored spelling, or the certificate does not hold at it.
#[wasm_bindgen]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn decide(
    files: &FilesJs,
    approver: &str,
    request: &str,
    timestamp: &str,
    certificate: Option<String>,
    frontend: Option<String>,
) -> Result<DecidedJs, JsValue> {
    let frontend = frontend_of(frontend.as_deref())?;
    let files = files_of(files)?;
    let request: DecisionRequest = serde_json::from_str(request)
        .map_err(|failure| js_sys::TypeError::new(&format!("not a decision: {failure}")))?;
    let stamp: Timestamp = timestamp
        .parse()
        .map_err(|invalid: inka_core::record::InvalidTimestamp| error(&invalid.to_string()))?;
    let device = match certificate.as_deref() {
        None => None,
        Some(certificate) => Some(device_of(certificate, timestamp)?),
    };
    let decided = files::decide_in(
        &files,
        approver,
        request,
        stamp,
        Issuers::shipped(),
        device.as_ref(),
        frontend,
    )
    .map_err(|outside| error(&outside.to_string()))?;
    let response =
        serde_json::to_string(&decided.response).map_err(|failure| error(&failure.to_string()))?;
    let answer = js_sys::Object::new();
    js_sys::Reflect::set(&answer, &"response".into(), &response.into())?;
    js_sys::Reflect::set(&answer, &"writes".into(), &writes_of(decided.writes))?;
    Ok(answer.unchecked_into())
}

/// The review of the parts of the policy of the project made of `files`, as
/// JSON text: what `inka review --policy` shows, for the page of its own the
/// Web UI reviews them on. The session is named as [`page`] names it: no
/// reviewer, `reviewer` recording unsigned, or the session that signs under
/// `certificate`. `replaced` is the version the reviewer stated as the one
/// the policy in the file replaces, JSON text — `{"kind": "no_version"}` or
/// `{"kind": "version", "version": "sha256:…"}` —; without it the review is
/// against the version the store puts forward, when it puts one forward.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s or `replaced` is not such a choice, and an `Error` when a
/// path does not name a file inside the project or the certificate does not
/// hold under an issuer key inka ships.
#[wasm_bindgen(js_name = policyPage)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn policy_page(
    files: &FilesJs,
    reviewer: Option<String>,
    certificate: Option<String>,
    replaced: Option<String>,
) -> Result<String, JsValue> {
    let files = files_of(files)?;
    let replaced: Option<Replaced> = replaced
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|failure| {
            js_sys::TypeError::new(&format!("not a choice of the version replaced: {failure}"))
        })?;
    let signer = certificate.as_deref().map(signer_of).transpose()?;
    let reviewing = match (&signer, reviewer.as_deref()) {
        (Some(signer), _) => Some(Reviewing::signed(signer)),
        (None, Some(reviewer)) => Some(Reviewing::unsigned(reviewer)),
        (None, None) => None,
    };
    let page = files::policy_page(&files, reviewing, Issuers::shipped(), replaced.as_ref())
        .map_err(|outside| error(&outside.to_string()))?;
    serde_json::to_string(&page).map_err(|failure| error(&failure.to_string()))
}

/// The decision on a part of the policy `request` — the JSON text a page
/// sends, with the version on screen, the version stated as replaced and
/// the judgement — of `approver` on the project made of `files`, recorded
/// at `timestamp`: the record `inka review --policy` writes, and the version
/// of the policy stored beside the records, handed back as the files
/// written. `certificate` and `frontend` are as for [`decide`]: under a
/// certificate the record handed back is the draft, its `sig` `-`, which
/// the key of the certificate signs where it is kept before the record and
/// the version are written to the project.
///
/// # Errors
///
/// As [`decide`], with a `TypeError` when `request` is not a decision on a
/// part.
#[wasm_bindgen(js_name = decideOnPart)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn decide_on_part(
    files: &FilesJs,
    approver: &str,
    request: &str,
    timestamp: &str,
    certificate: Option<String>,
    frontend: Option<String>,
) -> Result<DecidedJs, JsValue> {
    let frontend = frontend_of(frontend.as_deref())?;
    let files = files_of(files)?;
    let request: PartDecisionRequest = serde_json::from_str(request).map_err(|failure| {
        js_sys::TypeError::new(&format!("not a decision on a part: {failure}"))
    })?;
    let stamp: Timestamp = timestamp
        .parse()
        .map_err(|invalid: inka_core::record::InvalidTimestamp| error(&invalid.to_string()))?;
    let device = match certificate.as_deref() {
        None => None,
        Some(certificate) => Some(device_of(certificate, timestamp)?),
    };
    let decided = files::decide_on_part_in(
        &files,
        approver,
        request,
        stamp,
        Issuers::shipped(),
        device.as_ref(),
        frontend,
    )
    .map_err(|outside| error(&outside.to_string()))?;
    let response =
        serde_json::to_string(&decided.response).map_err(|failure| error(&failure.to_string()))?;
    let answer = js_sys::Object::new();
    js_sys::Reflect::set(&answer, &"response".into(), &response.into())?;
    js_sys::Reflect::set(&answer, &"writes".into(), &writes_of(decided.writes))?;
    Ok(answer.unchecked_into())
}

/// What a session of `approver` does when it starts, on the project made of
/// `files`, at `timestamp`, an RFC 3339 UTC instant: the hold it places on
/// each defeater of the source that is not registered and on each place a
/// hold does not reach. The answer is the JSON text of what was placed —
/// `holds`, each with `covering` and `target`; `failed`, the step and the
/// message when the start could not finish; and `more`, set when a session
/// under `certificate` registered something and is to start again once
/// those records are signed and written — with the files written.
/// Records are written as [`decide`] writes them, with or without
/// `certificate`, and name `frontend` as [`decide`]'s do.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s, and an `Error` when a path does not name a file inside
/// the project, `timestamp` is not an instant in the stored spelling, or the
/// certificate does not hold at it.
#[wasm_bindgen]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn start(
    files: &FilesJs,
    approver: &str,
    timestamp: &str,
    certificate: Option<String>,
    frontend: Option<String>,
) -> Result<StartedJs, JsValue> {
    let frontend = frontend_of(frontend.as_deref())?;
    let files = files_of(files)?;
    let stamp: Timestamp = timestamp
        .parse()
        .map_err(|invalid: inka_core::record::InvalidTimestamp| error(&invalid.to_string()))?;
    let device = match certificate.as_deref() {
        None => None,
        Some(certificate) => Some(device_of(certificate, timestamp)?),
    };
    let started = files::start_in(
        &files,
        approver,
        &stamp,
        Issuers::shipped(),
        device.as_ref(),
        frontend,
    )
    .map_err(|outside| error(&outside.to_string()))?;
    let said = serde_json::json!({
        "holds": started.holds,
        "failed": started.failed,
        "more": started.more,
    });
    let answer = js_sys::Object::new();
    js_sys::Reflect::set(&answer, &"started".into(), &said.to_string().into())?;
    js_sys::Reflect::set(&answer, &"writes".into(), &writes_of(started.writes))?;
    Ok(answer.unchecked_into())
}

/// The front end a decision or a session start is made in, as the page names
/// it: `"browser"` for the Web UI opened directly in a browser, `"serve"` —
/// or nothing — for the Web UI of `inka serve`. The terminal's front ends are
/// not the page's to name.
fn frontend_of(named: Option<&str>) -> Result<Frontend, JsValue> {
    match named {
        None | Some("serve") => Ok(Frontend::Serve),
        Some("browser") => Ok(Frontend::Browser),
        Some(other) => Err(js_sys::TypeError::new(&format!(
            "not a front end of a page: `{other}`; `browser` or `serve`"
        ))
        .into()),
    }
}

/// The files written, as a `Map` from path to bytes.
fn writes_of(written: Files) -> js_sys::Map {
    let writes = js_sys::Map::new();
    for (path, content) in written {
        writes.set(
            &JsValue::from_str(&path),
            &js_sys::Uint8Array::from(content.as_slice()),
        );
    }
    writes
}

/// The device holding `certificate` alone, held valid at `timestamp`.
fn device_of(certificate: &str, timestamp: &str) -> Result<Device, JsValue> {
    let held = |failure: &dyn std::fmt::Display| {
        error(&format!("the certificate does not hold: {failure}"))
    };
    let certificate = identity::certificate_of(certificate, Issuers::shipped())
        .map_err(|failure| held(&failure))?;
    let instant: jiff::Timestamp = timestamp
        .parse()
        .map_err(|failure: jiff::Error| error(&failure.to_string()))?;
    // Checked as an instant first: a fraction of a second before 1970 has
    // zero whole seconds, and would pass as 1970 itself.
    if instant < jiff::Timestamp::UNIX_EPOCH {
        return Err(error("a timestamp before 1970"));
    }
    let now = u64::try_from(instant.as_second()).map_err(|_| error("a timestamp before 1970"))?;
    Device::certified(certificate, Issuers::shipped(), now).map_err(|failure| held(&failure))
}

/// The OpenSSH line, without a comment, of the ed25519 public key whose 32
/// bytes are `raw`: as a browser exports the public half of a key it holds.
///
/// # Errors
///
/// Throws an `Error` when `raw` is not 32 bytes.
#[wasm_bindgen(js_name = publicKeyLine)]
pub fn public_key_line(raw: &[u8]) -> Result<String, JsValue> {
    outside::public_key(raw)
        .map_err(|failure| error(&failure.to_string()))?
        .to_openssh()
        .map_err(|failure| error(&failure.to_string()))
}

/// The bytes an ed25519 key signs, raw, for the sshsig of `message` under
/// `namespace`: what a page has the key it holds sign before [`sshsig`].
///
/// # Errors
///
/// Throws an `Error` for an empty namespace.
#[wasm_bindgen(js_name = signedData)]
pub fn signed_data(namespace: &str, message: &[u8]) -> Result<Vec<u8>, JsValue> {
    outside::signed_data(namespace, message).map_err(|failure| error(&failure.to_string()))
}

/// The sshsig, base64 of its binary form as the issuer reads it, that the
/// raw ed25519 `signature` of the key `public_key` (32 bytes) makes over
/// `message` under `namespace`.
///
/// # Errors
///
/// Throws an `Error` when the key is not 32 bytes, or the signature is not
/// 64 bytes or does not verify.
#[wasm_bindgen]
pub fn sshsig(
    public_key: &[u8],
    namespace: &str,
    message: &[u8],
    signature: &[u8],
) -> Result<String, JsValue> {
    let fail = |failure: &dyn std::fmt::Display| error(&failure.to_string());
    let key = outside::public_key(public_key).map_err(|failure| fail(&failure))?;
    let sshsig =
        outside::sshsig(&key, namespace, message, signature).map_err(|failure| fail(&failure))?;
    outside::encoded(&sshsig).map_err(|failure| fail(&failure))
}

/// The bytes the key of a record's certificate signs, raw, for `line`: a
/// record a session that signs drafted, its `sig` `-`.
///
/// # Errors
///
/// Throws an `Error` when `line` is not a record that waits for its
/// signature.
#[wasm_bindgen(js_name = recordToSign)]
pub fn record_to_sign(line: &str) -> Result<Vec<u8>, JsValue> {
    let record = drafted(line)?;
    outside::record_signed_data(&record).map_err(|failure| error(&failure.to_string()))
}

/// The record on a node `line` holds: the record on a node a project
/// keeps.
fn drafted(line: &str) -> Result<Record, JsValue> {
    inka_core::record::node_from_line(line)
        .map_err(|failure| error(&failure.to_string()))?
        .ok_or_else(|| error("a record on a part of the policy is not signed here"))
}

/// `line`, a drafted record, with the raw ed25519 `signature` of its
/// certificate's key filled in, as the JSON line the store holds: the line
/// a session whose key the core held would have written. The signed record
/// must verify under an issuer key inka ships.
///
/// # Errors
///
/// Throws an `Error` when `line` is not a record that waits for its
/// signature, or the signed record does not verify.
#[wasm_bindgen(js_name = recordWithSignature)]
pub fn record_with_signature(line: &str, signature: &[u8]) -> Result<String, JsValue> {
    let fail = |failure: &dyn std::fmt::Display| error(&failure.to_string());
    let record = drafted(line)?;
    let signed = outside::with_signature(&record, signature)
        .map_err(|failure| fail(&failure))?
        .verified(Issuers::shipped())
        .map_err(|failure| error(&format!("the signed record does not verify: {failure}")))?;
    serde_json::to_string(&signed).map_err(|failure| fail(&failure))
}

/// The `name` of the `Error` [`certificate_summary`] throws for a certificate
/// whose signer is none of the issuer keys inka ships.
const UNKNOWN_ISSUER_KEY: &str = "UnknownIssuerKey";

/// What a page that holds a key reads of `certificate`, one OpenSSH
/// certificate line, as JSON text: `reviewer`, `display_name`, `provider`,
/// `account`, `key_fingerprint`, `valid_after` and `valid_before` (Unix
/// seconds) and `logged_in` (`YYYY-MM-DD` or `null`). It is held to an issuer
/// key inka ships, not to a clock: whether it is valid now is the page's to
/// compare.
///
/// # Errors
///
/// Throws an `Error` when the certificate does not hold. Its `name` is
/// [`UNKNOWN_ISSUER_KEY`] when the certificate names as its signer a key
/// that is none of the issuer keys inka ships, which a newer inka may ship;
/// any other failure, of a certificate that names a key inka ships too, is
/// an `Error` by its usual name.
#[wasm_bindgen(js_name = certificateSummary)]
pub fn certificate_summary(certificate: &str) -> Result<String, JsValue> {
    let issuers = Issuers::shipped();
    let summary = outside::certificate_summary(certificate, issuers).map_err(|failure| {
        let thrown = js_sys::Error::new(&format!("the certificate does not hold: {failure}"));
        if failure == identity::SignatureError::UntrustedCertificate
            && identity::names_unknown_issuer(certificate, issuers)
        {
            thrown.set_name(UNKNOWN_ISSUER_KEY);
        }
        JsValue::from(thrown)
    })?;
    serde_json::to_string(&summary).map_err(|failure| error(&failure.to_string()))
}

/// Replays one vector of `tests/golden/hash/view/`, given as its text.
///
/// # Errors
///
/// Throws an `Error` naming what does not hold.
#[cfg(feature = "golden")]
#[wasm_bindgen(js_name = replayViewHash)]
pub fn replay_view_hash(text: &str) -> Result<(), JsValue> {
    inka_core::golden::replay_view_hash(text).map_err(|failure| error(&failure))
}

/// Replays one vector of `tests/golden/record/version-3/`, given as its text.
///
/// # Errors
///
/// Throws an `Error` naming what does not hold.
#[cfg(feature = "golden")]
#[wasm_bindgen(js_name = replayRecord)]
pub fn replay_record(text: &str) -> Result<(), JsValue> {
    inka_core::golden::replay_record(text).map_err(|failure| error(&failure))
}

/// Replays one vector of `tests/golden/policy/canonical/`, given as its text.
///
/// # Errors
///
/// Throws an `Error` naming what does not hold.
#[cfg(feature = "golden")]
#[wasm_bindgen(js_name = replayPolicy)]
pub fn replay_policy(text: &str) -> Result<(), JsValue> {
    inka_core::golden::replay_policy(text).map_err(|failure| error(&failure))
}

/// Of the files at `paths` — every file of a project as a listing names
/// them, relative to the project and written with `/`, such as the tree of
/// a commit on GitHub — those a page computes with, `manifest` being the
/// bytes of `inka.toml` when the listing has it: the files `inka serve`
/// hands a page for the same project, in order.
///
/// # Errors
///
/// Throws a `TypeError` when a path is not a string, and an `Error` saying
/// why for a name of the manifest whose `..` follows a name that is no
/// directory of the listing.
#[wasm_bindgen(js_name = wantedFiles)]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional byte argument as an owned `Option<Vec<u8>>`"
)]
pub fn wanted_files(manifest: Option<Vec<u8>>, paths: Vec<String>) -> Result<Vec<String>, JsError> {
    files::wanted(manifest.as_deref(), &paths).map_err(|error| JsError::new(&error.to_string()))
}

/// The image files the figures of the project made of `files` name, by
/// their path relative to the project, written with `/`: what a page that
/// reads a project file by file fetches once it has the argument files, so
/// that the core can check each image and hash the nodes that reach it.
/// `inka serve` hands them over with the other files.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s.
#[wasm_bindgen(js_name = figureFiles)]
pub fn figure_files(files: &FilesJs) -> Result<Vec<String>, JsValue> {
    Ok(files::figure_files(&files_of(files)?))
}

/// The record lines and stored views the parent commits of the commit a
/// project was read from hold that it lacks, and those it holds that
/// `files` — the project as read — lacks, each said as `inka eval` says
/// it; an empty array when the check holds.
///
/// `head` is `{files, links}`: what the commit holds under the store of
/// records, the files a `Map` by path and `links` the paths it holds as
/// symbolic links. `parents` is an array of the same with the parent's
/// short id as `id`, in the order the commit names them.
///
/// # Errors
///
/// Throws a `TypeError` when an argument does not have that form, and an
/// `Error` when a path does not name a file inside the project.
#[wasm_bindgen(js_name = historyCheck)]
pub fn history_check(
    files: &FilesJs,
    head: &JsValue,
    parents: &js_sys::Array,
) -> Result<Vec<String>, JsValue> {
    let files = files_of(files)?;
    let head = committed_of(head)?;
    let parents = parents
        .iter()
        .map(|parent| {
            let id = js_sys::Reflect::get(&parent, &"id".into())?
                .as_string()
                .ok_or_else(|| js_sys::TypeError::new("a parent has no `id`"))?;
            Ok((id, committed_of(&parent)?))
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    files::history_check(&files, &head, &parents).map_err(|outside| error(&outside.to_string()))
}

/// What one commit holds under the store of records: `{files, links}`.
fn committed_of(value: &JsValue) -> Result<files::Committed, JsValue> {
    let files = js_sys::Reflect::get(value, &"files".into())?;
    let files = files_of(files.unchecked_ref())?;
    let links = js_sys::Reflect::get(value, &"links".into())?;
    let links: &js_sys::Array = links
        .dyn_ref()
        .ok_or_else(|| js_sys::TypeError::new("`links` is not an array"))?;
    let links = links
        .iter()
        .map(|link| {
            link.as_string()
                .ok_or_else(|| JsValue::from(js_sys::TypeError::new("a link is not a string")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(files::Committed { files, links })
}

/// The version of inka this core is built from, as in `0.1.2`, as the
/// core itself gives it ([`inka_core::version`]), which is what `inka`
/// says of itself: the version a project's `[project] inka-version` names
/// when it is computed with this core, and the version a page states with
/// what it has a recording `inka serve` write, which writes only for the
/// core of its own version.
#[wasm_bindgen(js_name = coreVersion)]
#[must_use]
pub fn core_version() -> String {
    inka_core::version().to_owned()
}

/// The version of inka the manifest `manifest`, the bytes of `inka.toml`,
/// names in `[project] inka-version`, read as inka reads it before anything
/// else of the manifest; none when it names none written as a version.
#[wasm_bindgen(js_name = projectVersion)]
#[must_use]
pub fn project_version(manifest: &[u8]) -> Option<String> {
    inka_core::manifest::declared_version(std::str::from_utf8(manifest).ok()?)
}

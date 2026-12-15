//! The inka core built as Wasm: the page and the decision of a review,
//! computed from a project's files by the same code the terminal and
//! `inka serve` run.
//!
//! The caller reads the project's files and hands them over as a `Map` from
//! a path relative to the project, written with `/`, to the file's bytes in
//! a `Uint8Array`. Nothing here reads or writes a file, runs `git` or reads
//! a clock: [`decide`] hands back the files it wrote, and its timestamp is
//! the caller's. A record is written unsigned; the key that signs it is not
//! in the page.
//!
//! The answers are JSON text: the page and the decision's response are
//! those `inka serve` sends, byte for byte, so the native build and this one
//! are compared as text.

use std::collections::BTreeMap;

use inka_core::files::{self, Files};
use inka_core::identity::Issuers;
use inka_core::queue::QueueChoice;
use inka_core::record::Timestamp;
use inka_core::wire::DecisionRequest;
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
"#;

#[wasm_bindgen]
extern "C" {
    /// The `Decided` the TypeScript section declares.
    #[wasm_bindgen(typescript_type = "Decided")]
    pub type DecidedJs;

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

/// The page of the project made of `files`, for `reviewer` when one is
/// given, as the JSON text `inka serve` sends for it.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s, and an `Error` when a path does not name a file inside
/// the project.
#[wasm_bindgen]
#[expect(
    clippy::needless_pass_by_value,
    reason = "wasm-bindgen takes an optional string argument as an owned `Option<String>`"
)]
pub fn page(files: &FilesJs, reviewer: Option<String>) -> Result<String, JsValue> {
    let files = files_of(files)?;
    let page = files::page(
        &files,
        reviewer.as_deref(),
        Issuers::shipped(),
        &QueueChoice::default(),
    )
    .map_err(|outside| error(&outside.to_string()))?;
    serde_json::to_string(&page).map_err(|failure| error(&failure.to_string()))
}

/// The decision `request` — the JSON text a page sends — of `approver` on
/// the project made of `files`, recorded at `timestamp`, an RFC 3339 UTC
/// instant, and unsigned.
///
/// # Errors
///
/// Throws a `TypeError` when `files` is not a `Map` of paths to
/// `Uint8Array`s or `request` is not a decision, and an `Error` when a path
/// does not name a file inside the project or `timestamp` is not an
/// instant in the stored spelling.
#[wasm_bindgen]
pub fn decide(
    files: &FilesJs,
    approver: &str,
    request: &str,
    timestamp: &str,
) -> Result<DecidedJs, JsValue> {
    let files = files_of(files)?;
    let request: DecisionRequest = serde_json::from_str(request)
        .map_err(|failure| js_sys::TypeError::new(&format!("not a decision: {failure}")))?;
    let timestamp: Timestamp = timestamp
        .parse()
        .map_err(|invalid: inka_core::record::InvalidTimestamp| error(&invalid.to_string()))?;
    let decided = files::decide(&files, approver, request, timestamp, Issuers::shipped())
        .map_err(|outside| error(&outside.to_string()))?;
    let response =
        serde_json::to_string(&decided.response).map_err(|failure| error(&failure.to_string()))?;
    let writes = js_sys::Map::new();
    for (path, content) in decided.writes {
        writes.set(
            &JsValue::from_str(&path),
            &js_sys::Uint8Array::from(content.as_slice()),
        );
    }
    let answer = js_sys::Object::new();
    js_sys::Reflect::set(&answer, &"response".into(), &response.into())?;
    js_sys::Reflect::set(&answer, &"writes".into(), &writes)?;
    Ok(answer.unchecked_into())
}

/// Replays one vector of `tests/golden/hash/v2/`, given as its text.
///
/// # Errors
///
/// Throws an `Error` naming what does not hold.
#[cfg(feature = "golden")]
#[wasm_bindgen(js_name = replayHashV2)]
pub fn replay_hash_v2(text: &str) -> Result<(), JsValue> {
    inka_core::golden::replay_hash_v2(text).map_err(|failure| error(&failure))
}

/// Replays one vector of `tests/golden/record/v2/`, given as its text.
///
/// # Errors
///
/// Throws an `Error` naming what does not hold.
#[cfg(feature = "golden")]
#[wasm_bindgen(js_name = replayRecordV2)]
pub fn replay_record_v2(text: &str) -> Result<(), JsValue> {
    inka_core::golden::replay_record_v2(text).map_err(|failure| error(&failure))
}

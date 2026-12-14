//! A project handed over as its files: the page and the decision of the
//! review computed from them, with every read and write left to the caller.
//!
//! The core built as Wasm runs in a browser, which has no disk the core can
//! reach. There the caller reads the project's files itself, hands them over
//! here, and writes back the files a decision wrote. The functions are the
//! pair the terminal and `inka serve` call — [`wire::page_with`] and
//! [`wire::decide_with`] — over an [`InMemory`] storage filled with the
//! files, so a project in memory is presented and decided on by the same
//! code as one on the disk.
//!
//! A path is relative to the project's directory, written with `/`, as
//! `inka.toml` or `argument/root.inka`. No history is read: the records are
//! not checked against commits here, as they are not when the project is in
//! no git repository.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::counting::Reviewing;
use crate::identity::{Device, Issuers};
use crate::queue::QueueChoice;
use crate::record::Timestamp;
use crate::record::v2::Frontend;
use crate::review::{self, StartStep};
use crate::storage::{EntryKind, InMemory, ReadText};
use crate::wire::{self, DecisionRequest, DecisionResponse, Page, Preview, PreviewRequest};

/// The directory the files are placed under in the storage. It is never
/// shown: no page or record names the project's directory.
const ROOT: &str = "project";

/// The files of a project, by their path relative to its directory.
pub type Files = BTreeMap<String, Vec<u8>>;

/// A path of [`Files`] that does not name a file inside the project.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a path inside the project, written with `/`")]
pub struct OutsidePath(pub String);

/// What a decision on [`Files`] gave: the answer a page reads, and the files
/// it wrote, each with its whole new content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decided {
    pub response: DecisionResponse,
    /// Every file the decision created or changed, by its path relative to
    /// the project's directory; empty when nothing was written.
    pub writes: Files,
}

/// The page of the project made of `files`, for `reviewer` when one is
/// given — a session that records unsigned under a name, or one that signs
/// under a certificate — with the queue as `choice` arranges it: what
/// [`wire::page_chosen`] gives for the same files on the disk.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn page(
    files: &Files,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    choice: &QueueChoice,
) -> Result<Page, OutsidePath> {
    let storage = storage(files)?;
    Ok(wire::page_with(
        &storage,
        Path::new(ROOT),
        reviewer,
        issuers,
        choice,
    ))
}

/// A text written for a new block in the project made of `files`, as the
/// block would read: what [`wire::preview`] gives for the same files on the
/// disk.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn preview(files: &Files, request: &PreviewRequest) -> Result<Preview, OutsidePath> {
    let storage = storage(files)?;
    Ok(wire::preview_with(&storage, Path::new(ROOT), request))
}

/// The decision `request` asks of `approver` on the project made of
/// `files`, recorded at `timestamp`: what [`wire::decide`] writes for the
/// same files on the disk, with the files it wrote handed back instead.
///
/// With `device`, the decision is that of a session that signs under the
/// device's certificate. A device made by [`Device::certified`] holds no
/// key: its records are written with the key id and the certificate their
/// signature will carry and `sig` `-`, for the key to sign where it is
/// kept ([`Device::sign`]). Without one, they are written unsigned.
///
/// The key id is part of a record's id, and a decision that writes two
/// records, such as a release with the hold that replaces it, names the id of
/// one in the other: a record written unsigned and signed afterwards would
/// leave that name pointing at no record. So a session with a key gives its
/// device here, and only the signature is added afterwards.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn decide(
    files: &Files,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
) -> Result<Decided, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let response = wire::decide_with(
        &storage,
        Path::new(ROOT),
        approver,
        request,
        timestamp,
        issuers,
        device,
    );
    let writes = written_since(&storage, &before);
    Ok(Decided { response, writes })
}

/// A hold the start of a session placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StartedHold {
    /// Whether it covers a place a hold does not reach; the registration of
    /// a defeater of the source otherwise.
    pub covering: bool,
    /// The node it is on, as a record names it.
    pub target: String,
}

/// Why the start of a session could not finish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StartFailure {
    /// The step that failed.
    pub step: StartStep,
    /// What is to be said of it.
    pub message: String,
}

/// What the start of a session on [`Files`] gave: the holds it placed, in
/// order, why it stopped when it did, and the files it wrote. What it wrote
/// before a step failed stays written, and is in `writes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Started {
    pub holds: Vec<StartedHold>,
    pub failed: Option<StartFailure>,
    /// Whether the start stopped after the registrations, which are to be
    /// signed and written before it is made again for the rest: a session
    /// under a certificate alone writes records the store reads back only
    /// once the key has signed them.
    pub more: bool,
    /// Every file the start created or changed, by its path relative to the
    /// project's directory; empty when nothing was written.
    pub writes: Files,
}

/// What a session of `approver` does when it starts, on the project made of
/// `files`, at `timestamp`: the holds [`review::start_session`] places on
/// the defeaters that are not registered and the places a hold does not
/// reach, with the files it wrote handed back. With `device`, the records
/// are those of a session that signs, as [`decide`] writes them; when the
/// device holds its certificate alone, a start that registered something
/// stops there, says so in `more`, and is made again once those records are
/// signed and written.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn start(
    files: &Files,
    approver: &str,
    timestamp: &Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
) -> Result<Started, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let pause = device.is_some_and(|device| !device.signs());
    let result = review::start_session_until(
        &storage,
        Path::new(ROOT),
        approver,
        device,
        Frontend::Serve,
        timestamp,
        issuers,
        pause,
    );
    Ok(started_of(result, pause, written_since(&storage, &before)))
}

/// What a start gave, as [`Started`] says it: the holds of what was written,
/// those a failed step left written among them, why it stopped, and whether
/// it is to be made again — only when it paused after registrations and did
/// not fail.
fn started_of(
    result: Result<Vec<review::StartRecord>, review::StartFailed<review::StartRecord>>,
    pause: bool,
    writes: Files,
) -> Started {
    let held = |written: &[review::StartRecord]| -> Vec<StartedHold> {
        written
            .iter()
            .map(|started| StartedHold {
                covering: started.covering,
                target: started.record.target().to_string(),
            })
            .collect()
    };
    let (holds, failed) = match result {
        Ok(written) => (held(&written), None),
        Err(failed) => (
            held(&failed.done),
            Some(StartFailure {
                step: failed.step,
                message: failed.message,
            }),
        ),
    };
    let more = pause && failed.is_none() && holds.iter().any(|hold: &StartedHold| !hold.covering);
    Started {
        holds,
        failed,
        more,
        writes,
    }
}

/// The files `storage` holds that differ from `before`, by their path
/// relative to the project's directory.
fn written_since(
    storage: &InMemory,
    before: &std::collections::BTreeMap<PathBuf, Vec<u8>>,
) -> Files {
    storage
        .all()
        .into_iter()
        .filter(|(path, content)| before.get(path) != Some(content))
        .filter_map(|(path, content)| Some((relative(&path)?, content)))
        .collect()
}

/// The files of the project at `project_dir` the core reads to present it
/// and decide on it, read through `reader`: what a page that computes is
/// handed. A storage that notes what is read through it — a working tree —
/// holds, after this, the state a write of what the page computed is
/// conditional on.
///
/// They are the files `inka.toml` names, and those in the places the layout
/// of a project fixes:
///
/// - `inka.toml`, and every `*.inkapolicy` directly in the project's
///   directory, which is listed;
/// - every `*.inka` under `argument/`;
/// - the values files and the evidence files the manifest names, when they
///   are inside the project;
/// - every `*.jsonl` directly in the store of records and every `*.json` in
///   its `views/`.
///
/// What cannot be read is left out, as what is not there is: the page then
/// says what is missing, as it does for the project on the disk. No other
/// file of the project is handed over.
#[must_use]
pub fn snapshot(reader: &dyn ReadText, project_dir: &Path) -> Files {
    let mut files = Files::new();
    let mut take = |path: &Path| {
        if let (Ok(content), Some(name)) = (reader.read(path), named(project_dir, path)) {
            files.insert(name, content);
        }
    };
    let manifest = project_dir.join("inka.toml");
    take(&manifest);
    for entry in reader.list(project_dir).unwrap_or_default() {
        if entry.kind == EntryKind::File
            && entry
                .path
                .extension()
                .is_some_and(|extension| extension == "inkapolicy")
        {
            take(&entry.path);
        }
    }
    walk(
        reader,
        &project_dir.join("argument"),
        "inka",
        true,
        &mut take,
    );
    let store = crate::records::store_dir(project_dir, crate::manifest::Format::V2);
    walk(reader, &store, "jsonl", false, &mut take);
    walk(
        reader,
        &store.join(crate::records::VIEWS_DIR),
        "json",
        false,
        &mut take,
    );
    let named_files = reader
        .read_text(&manifest)
        .ok()
        .and_then(|text| crate::manifest::parse_manifest(&text).ok())
        .map(|manifest| {
            let evidence = manifest.evidence.map(|section| section.files);
            manifest
                .values
                .files
                .into_iter()
                .chain(evidence.into_iter().flatten())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for file in named_files {
        let path = project_dir.join(file);
        if named(project_dir, &path).is_some() {
            take(&path);
        }
    }
    files
}

/// Reads every file named `*.<extension>` in `dir`, and under it when
/// `deep`, with `take`. A directory is entered once by the name it is
/// listed under; a link is followed as the core follows it.
fn walk(
    reader: &dyn ReadText,
    dir: &Path,
    extension: &str,
    deep: bool,
    take: &mut dyn FnMut(&Path),
) {
    let Ok(mut entries) = reader.list(dir) else {
        return;
    };
    entries.sort();
    for entry in entries {
        match entry.kind {
            EntryKind::File
                if entry
                    .path
                    .extension()
                    .is_some_and(|found| found == extension) =>
            {
                take(&entry.path);
            }
            EntryKind::Directory if deep => walk(reader, &entry.path, extension, deep, take),
            _ => {}
        }
    }
}

/// The path of `path` relative to `project_dir`, written with `/`, when it
/// names a file inside the project by plain names.
fn named(project_dir: &Path, path: &Path) -> Option<String> {
    let below = path.strip_prefix(project_dir).ok()?;
    let names: Option<Vec<&str>> = below
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let names = names?;
    (!names.is_empty()).then(|| names.join("/"))
}

/// An [`InMemory`] storage holding `files` under [`ROOT`].
fn storage(files: &Files) -> Result<InMemory, OutsidePath> {
    let storage = InMemory::new();
    for (path, content) in files {
        storage.put(placed(path)?, content.clone());
    }
    Ok(storage)
}

/// Where the file at `path` is placed in the storage: under [`ROOT`], one
/// component for each `/`-separated name, whatever the separator of the
/// platform.
fn placed(path: &str) -> Result<PathBuf, OutsidePath> {
    let outside = || OutsidePath(path.to_owned());
    let mut placed = PathBuf::from(ROOT);
    for name in path.split('/') {
        let mut components = Path::new(name).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(part)), None) if part == name => placed.push(part),
            _ => return Err(outside()),
        }
    }
    Ok(placed)
}

/// The path relative to the project's directory, written with `/`, of the
/// file the storage holds at `path`; `None` for one outside [`ROOT`], which
/// no write makes.
fn relative(path: &Path) -> Option<String> {
    let below = path.strip_prefix(ROOT).ok()?;
    let names: Option<Vec<&str>> = below
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    Some(names?.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_inside_the_project_is_placed_under_the_root_and_named_back() {
        let placed = placed("argument/root.inka").expect("inside");
        assert_eq!(placed, Path::new(ROOT).join("argument").join("root.inka"));
        assert_eq!(relative(&placed).as_deref(), Some("argument/root.inka"));
    }

    #[test]
    fn a_path_that_leaves_the_project_or_is_not_relative_is_refused() {
        for path in [
            "",
            "/inka.toml",
            "../inka.toml",
            "argument/../../x",
            "./inka.toml",
            "argument//root.inka",
            "argument/",
        ] {
            assert_eq!(placed(path), Err(OutsidePath(path.to_owned())), "{path}");
        }
    }

    /// A registration hold, as a start writes one.
    fn registration() -> review::StartRecord {
        let line = r#"{"v":2,"target":"fiat:attitude_rule","view_hash":"sha256:616a184ea5006c3bf952c8620be0246b15d38627b5ea55c2214975721a552590","side":"pro","label":"hold","comment":"registered from source","re":null,"ancestors":[["shading","attitude_rule"],["power","shading"],["mission","power"]],"tags":[],"approver":"alice","timestamp":"2026-12-11T16:43:24Z","phase":"M1","until":null,"policy_hash":null,"frontend":"review","key_id":null,"sig":null,"cert":null}"#;
        review::StartRecord {
            covering: false,
            record: crate::record::v2::Record::from_line(line).expect("a record"),
            file: "records/alice.jsonl".to_owned(),
        }
    }

    fn writes() -> Files {
        Files::from([("records/alice.jsonl".to_owned(), b"written\n".to_vec())])
    }

    #[test]
    fn a_start_that_fails_before_registering_holds_and_writes_nothing() {
        let started = started_of(
            Err(review::StartFailed {
                done: Vec::new(),
                step: review::StartStep::Registering,
                message: "the project does not check".to_owned(),
            }),
            true,
            Files::new(),
        );

        assert_eq!(started.holds, []);
        assert_eq!(started.writes, Files::new());
        assert!(!started.more);
        let failed = started.failed.expect("a failure");
        assert_eq!(failed.step, review::StartStep::Registering);
        assert_eq!(failed.message, "the project does not check");
    }

    #[test]
    fn a_start_that_fails_covering_keeps_the_registrations_it_wrote() {
        for pause in [false, true] {
            let started = started_of(
                Err(review::StartFailed {
                    done: vec![registration()],
                    step: review::StartStep::Covering,
                    message: "the records do not read".to_owned(),
                }),
                pause,
                writes(),
            );

            assert_eq!(
                started.holds,
                [StartedHold {
                    covering: false,
                    target: "fiat:attitude_rule".to_owned(),
                }],
                "pause {pause}"
            );
            assert_eq!(started.writes, writes(), "pause {pause}");
            assert!(
                !started.more,
                "a failed start is not to be made again as such"
            );
            let failed = started.failed.expect("a failure");
            assert_eq!(failed.step, review::StartStep::Covering);
            assert_eq!(failed.message, "the records do not read");
        }
    }

    #[test]
    fn a_start_that_paused_after_registering_is_to_be_made_again() {
        let started = started_of(Ok(vec![registration()]), true, writes());
        assert!(started.more);
        assert_eq!(started.failed, None);
        let finished = started_of(Ok(vec![registration()]), false, writes());
        assert!(!finished.more);
    }
}

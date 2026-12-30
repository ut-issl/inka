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
use crate::policy::review::Choice;
use crate::queue::QueueChoice;
use crate::record::Timestamp;
use crate::record::node::Frontend;
use crate::review::{self, StartStep};
use crate::storage::{EntryKind, InMemory, ReadText};
use crate::wire::{
    self, DecisionRequest, DecisionResponse, Page, PartDecisionRequest, PolicyPage, Preview,
    PreviewRequest,
};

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
    decide_in(
        files,
        approver,
        request,
        timestamp,
        issuers,
        device,
        Frontend::Serve,
    )
}

/// [`decide`], for a decision made in `frontend`: the records the decision
/// writes name it. The Web UI opened directly in a browser gives
/// [`Frontend::Browser`]; [`decide`] is the Web UI of `inka serve`.
///
/// # Errors
///
/// As [`decide`].
pub fn decide_in(
    files: &Files,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
    frontend: Frontend,
) -> Result<Decided, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let response = wire::decide_in(
        &storage,
        Path::new(ROOT),
        approver,
        request,
        timestamp,
        issuers,
        device,
        frontend,
    );
    let writes = written_since(&storage, &before);
    Ok(Decided { response, writes })
}

/// The review of the parts of the policy of the project made of `files`,
/// for `reviewer` when one is given, against the version `replaced` states
/// or the one the store puts forward: what [`wire::policy_page_with`] gives
/// for the same files on the disk.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn policy_page(
    files: &Files,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    replaced: Option<&Choice>,
) -> Result<PolicyPage, OutsidePath> {
    let storage = storage(files)?;
    Ok(wire::policy_page_with(
        &storage,
        Path::new(ROOT),
        reviewer,
        issuers,
        replaced,
    ))
}

/// The decision on a part of the policy `request` asks of `approver` on the
/// project made of `files`, recorded at `timestamp` in `frontend`: what
/// [`wire::decide_on_part_in`] writes for the same files on the disk — the
/// record appended to the reviewer's file and the version of the policy
/// stored under `records/policies/` — with the files it wrote handed back
/// instead.
///
/// With `device`, the record is that of a session that signs, as
/// [`decide`] writes one on a node: a device that holds its certificate
/// alone hands back the draft, with the `key_id` and the `cert` its
/// signature will carry and `-` in place of the signature, beside the
/// version. The caller has the key sign the draft where it is kept, and
/// writes the signed record and the version to the project in one write; the
/// draft itself is written nowhere.
///
/// A decision that is not recorded hands back no file. That includes the
/// one repair the core makes on the disk: a record on a part that a failed
/// write left without its stored version gets the version back when the
/// same decision is made again, which is answered as the record that is
/// there already ([`crate::recording::apply_on_part`]). Here the version
/// the core prepared is dropped with the refusal, so a page does not
/// perform that repair: `inka review --policy` with the same decision does.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path of `files` does not name a file
/// inside the project.
pub fn decide_on_part_in(
    files: &Files,
    approver: &str,
    request: PartDecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
    frontend: Frontend,
) -> Result<Decided, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let response = wire::decide_on_part_in(
        &storage,
        Path::new(ROOT),
        approver,
        request,
        timestamp,
        issuers,
        device,
        frontend,
    );
    // A refused decision writes nothing a page is to write: the version a
    // record that is there already lacks is stored by `inka review
    // --policy`, and not by an answer that says the record was refused.
    let writes = match response {
        DecisionResponse::Recorded { .. } => written_since(&storage, &before),
        _ => Files::new(),
    };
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
    start_in(files, approver, timestamp, issuers, device, Frontend::Serve)
}

/// [`start`], for a session in `frontend`: the holds it places name it.
///
/// # Errors
///
/// As [`start`].
pub fn start_in(
    files: &Files,
    approver: &str,
    timestamp: &Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
    frontend: Frontend,
) -> Result<Started, OutsidePath> {
    let storage = storage(files)?;
    let before = storage.all();
    let pause = device.is_some_and(|device| !device.signs());
    let result = review::start_session_until(
        &storage,
        Path::new(ROOT),
        approver,
        device,
        frontend,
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
/// - the image of every figure the argument files define
///   ([`figure_files`]), which the core checks and hashes;
/// - every `*.jsonl` directly in the store of records and every `*.json` in
///   its `views/`;
/// - in a project, every `*.inkapolicy` directly in the
///   `policies/` of the store, the stored versions of its policy.
///
/// What is not there is left out: the page then says what is missing, as
/// it does for the project on the disk. What is there and cannot be read
/// fails the snapshot ([`SnapshotError`]), so that a page never computes
/// from part of the project as if it were the whole. No other file of the
/// project is handed over.
///
/// What is handed over is inside the project on the disk: a file or a
/// directory that a link takes outside the project's directory, or into a
/// `.git` directory, is left out as if it were not there; a directory is
/// entered once, however many links lead to it; and a file that is there
/// but is not a regular one — a pipe, a device — is not opened, and fails
/// the snapshot. A name the manifest gives through `..` is read where it
/// leads inside the project, under the name it resolves to.
///
/// # Errors
///
/// Returns [`SnapshotError`] for a file or a directory that is there and
/// cannot be read.
pub fn snapshot(reader: &dyn ReadText, project_dir: &Path) -> Result<Files, SnapshotError> {
    let bounds = Bounds::of(project_dir)?;
    let mut files = Files::new();
    let manifest_path = project_dir.join("inka.toml");
    // The manifest is read once: what it names is what the page gets with it.
    let manifest = take(reader, &bounds, project_dir, &manifest_path, &mut files)?;
    for entry in listed(reader, project_dir)? {
        // A name that is there and is no regular file — a pipe — is taken
        // too, and fails the snapshot; one that leads nowhere is left out.
        if matches!(entry.kind, EntryKind::File | EntryKind::Other)
            && entry
                .path
                .extension()
                .is_some_and(|extension| extension == "inkapolicy")
        {
            take(reader, &bounds, project_dir, &entry.path, &mut files)?;
        }
    }
    // Each scan keeps its own directories entered: one scan entering a
    // directory looking for one kind of file says nothing of another's.
    let walk = |dir: &Path, extension: &str, deep: bool, files: &mut Files| {
        walk(
            reader,
            &bounds,
            project_dir,
            dir,
            extension,
            deep,
            &mut std::collections::HashSet::new(),
            files,
        )
    };
    walk(&project_dir.join("argument"), "inka", true, &mut files)?;
    // The images of the figures: the core reads each to check it and to
    // hash the nodes that reach it. One that is not there is left out, and
    // the page says so, as it does of the project on the disk.
    // No more of a file is handed over than tells the core that it is
    // too large for an image.
    for image in figure_files(&files) {
        take_up_to(
            reader,
            &bounds,
            project_dir,
            &project_dir.join(&image),
            Some(crate::items::MAX_IMAGE_BYTES + 1),
            &mut files,
        )?;
    }
    let store = crate::records::store_dir(project_dir);
    walk(&store, "jsonl", false, &mut files)?;
    walk(
        &store.join(crate::records::VIEWS_DIR),
        "json",
        false,
        &mut files,
    )?;
    // The stored versions of the policy: whether the policy in the file is
    // formal, and the roles a reviewer held, are read from them with the
    // records. Nothing is computed for a project whose manifest does not
    // read, and its versions are not looked at.
    if stores_versions(manifest.as_deref()) {
        walk(
            &store.join(crate::records::POLICIES_DIR),
            crate::records::POLICY_EXTENSION,
            false,
            &mut files,
        )?;
    }
    for file in named_files(manifest.as_deref()) {
        if let Some(by_name) = bound(&bounds, project_dir, &file)? {
            take(reader, &bounds, project_dir, &by_name, &mut files)?;
        }
    }
    Ok(files)
}

/// The image files the figures of the project made of `files` name, by
/// their path relative to the project, written with `/`, sorted, each once:
/// the `file:` of every `figure` of every `*.inka` under `argument/`,
/// resolved by name. A page that reads a project file by file fetches them
/// once it has the argument files ([`wanted`] tells those from a listing),
/// so that the core can check each image and hash the nodes that reach it.
///
/// A path that leads outside the project is left out, and so are the
/// figures of an argument file that is not UTF-8 or does not lex: loading
/// the project says what is wrong with them. Whether a file is there is not
/// looked at.
#[must_use]
pub fn figure_files(files: &Files) -> Vec<String> {
    crate::items::figure_files(
        files
            .iter()
            .filter(|(path, _)| {
                path.starts_with("argument/")
                    && Path::new(path)
                        .extension()
                        .is_some_and(|extension| extension == "inka")
            })
            .map(|(_, bytes)| bytes.as_slice()),
    )
}

/// The manifest `bytes` is, when it reads.
fn parsed(bytes: Option<&[u8]>) -> Option<crate::manifest::Manifest> {
    bytes
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|text| crate::manifest::parse_manifest(text).ok())
}

/// Whether the versions of the policy the project of the manifest `bytes`
/// stores are read: they are unless the manifest does not read, and then
/// nothing is computed for its project.
fn stores_versions(bytes: Option<&[u8]>) -> bool {
    parsed(bytes).is_some()
}

/// The values and evidence files the manifest `bytes` names, as written in
/// it; none when it does not read.
fn named_files(bytes: Option<&[u8]>) -> Vec<PathBuf> {
    parsed(bytes)
        .map(|manifest| {
            let evidence = manifest.evidence.map(|section| section.files);
            manifest
                .values
                .files
                .into_iter()
                .chain(evidence.into_iter().flatten())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
}

/// The path a page reads the file the manifest names as `file` at, when it
/// reads it at all: `None` for a name that leads outside the project.
///
/// # Errors
///
/// A name the page would read another file by than the core does on the
/// disk fails: an absolute path to a file inside the project, which the
/// page cannot name; and a name whose `..` follows a link, which the disk
/// resolves after the link and the page by name.
fn bound(
    bounds: &Bounds,
    project_dir: &Path,
    file: &Path,
) -> Result<Option<PathBuf>, SnapshotError> {
    let written = file;
    if written.is_absolute() {
        if let Placed::Inside(_) = bounds.place(written)? {
            return Err(SnapshotError::of(
                written,
                "is named by an absolute path, which a page cannot read the project's files by; \
                 name the file relative to the project",
            ));
        }
        return Ok(None);
    }
    let Some(resolved) = resolved(written) else {
        return Ok(None);
    };
    // The page resolves `..` by name; the disk resolves it after the links
    // before it. A name that leads to another file on the disk than by name
    // would hand the page a file the core does not read.
    let by_name = project_dir.join(&resolved);
    if let Placed::Inside(named) = bounds.place(&by_name)? {
        let same = matches!(
            bounds.place(&project_dir.join(file))?,
            Placed::Inside(on_disk) if on_disk == named
        );
        if !same {
            return Err(SnapshotError::of(
                &project_dir.join(file),
                format!(
                    "does not lead on the disk to the file a page reads it as, {}: a link comes \
                     before `..`; name the file without `..`",
                    resolved.display()
                ),
            ));
        }
    }
    Ok(Some(by_name))
}

/// Of the files at `paths` — every file of a project as a listing names
/// them, relative to the project and written with `/`, such as the tree of a
/// commit on GitHub — those [`snapshot`] hands a page, with `manifest` the
/// bytes of `inka.toml`: what a page that reads a project file by file
/// fetches, so that it computes with the files a page under `inka serve`
/// gets for the same project.
///
/// A name the manifest gives is resolved by name, `..` included, and kept
/// when it stays inside the project and is in `paths`; an absolute one names
/// a file on someone's disk and is left out. The listing holds no links: a
/// tree lists a link as what it is, and the caller leaves it out.
///
/// # Errors
///
/// Returns [`SnapshotError`] for a name whose `..` follows a name that is
/// no directory of the listing: by name it would lead to another file than
/// the disk of a checkout leads to.
pub fn wanted(manifest: Option<&[u8]>, paths: &[String]) -> Result<Vec<String>, SnapshotError> {
    let views = format!(
        "{}/{}/",
        crate::records::RECORDS_DIR,
        crate::records::VIEWS_DIR
    );
    let versions = format!(
        "{}/{}/",
        crate::records::RECORDS_DIR,
        crate::records::POLICIES_DIR
    );
    let store = format!("{}/", crate::records::RECORDS_DIR);
    let stores_versions = stores_versions(manifest);
    let mut kept: std::collections::BTreeSet<String> = paths
        .iter()
        .filter(|path| {
            let path = path.as_str();
            // As the snapshot compares an extension: by its exact spelling.
            let of = |name: &str, extension: &str| {
                Path::new(name)
                    .extension()
                    .is_some_and(|found| found == extension)
            };
            path == "inka.toml"
                || (!path.contains('/') && of(path, "inkapolicy"))
                || (path.starts_with("argument/") && of(path, "inka"))
                || path
                    .strip_prefix(&store)
                    .is_some_and(|name| !name.contains('/') && of(name, "jsonl"))
                || path
                    .strip_prefix(&views)
                    .is_some_and(|name| !name.contains('/') && of(name, "json"))
                || (stores_versions
                    && path.strip_prefix(&versions).is_some_and(|name| {
                        !name.contains('/') && of(name, crate::records::POLICY_EXTENSION)
                    }))
        })
        .cloned()
        .collect();
    let listed: std::collections::BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    // The directories of the listing: every directory a listed file is in.
    // A link is not listed, so a name a link holds is no directory here.
    let directories: std::collections::BTreeSet<&str> = paths
        .iter()
        .flat_map(|path| path.match_indices('/').map(move |(at, _)| &path[..at]))
        .collect();
    for file in named_files(manifest) {
        if file.is_absolute() {
            continue;
        }
        unwound_by_name(&file, &directories)?;
        let Some(resolved) = resolved(&file) else {
            continue;
        };
        let Some(name) = named(Path::new(""), &resolved) else {
            continue;
        };
        if listed.contains(name.as_str()) {
            kept.insert(name);
        }
    }
    Ok(kept.into_iter().collect())
}

/// Checks that each `..` of `file`, a name the manifest gives relative to
/// the project, follows a directory of the listing, so that resolving `..`
/// by name leads where the disk leads. What comes before a `..` and is not
/// such a directory — a link, which a listing leaves out, or a name that is
/// not there — is refused, as [`snapshot`] refuses a name that leads on the
/// disk to another file than by name.
fn unwound_by_name(
    file: &Path,
    directories: &std::collections::BTreeSet<&str>,
) -> Result<(), SnapshotError> {
    let mut names: Vec<&str> = Vec::new();
    for component in file.components() {
        match component {
            Component::Normal(name) => names.push(name.to_str().unwrap_or("\u{fffd}")),
            Component::ParentDir => {
                if !names.is_empty() && !directories.contains(names.join("/").as_str()) {
                    return Err(SnapshotError::of(
                        file,
                        format!(
                            "cannot be read by name: `{}` comes before `..` and is no directory of \
                             the branch, a link or a name that is not there; name the file \
                             without `..`",
                            names.join("/")
                        ),
                    ));
                }
                names.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    Ok(())
}

/// What one commit holds under the store of records, for
/// [`history_check`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    /// The files, by their path relative to the project.
    pub files: Files,
    /// The paths held as symbolic links.
    pub links: Vec<String>,
}

/// The record lines and stored views the parent commits of a commit hold
/// that the commit lacks, and those the commit holds that `files` — the
/// project as read, with what is held on top — lacks: the check of one step
/// `inka eval` makes of the records, for a project read from a commit, file
/// by file.
///
/// `head` and each parent are what that commit holds under the store of
/// records, each parent with its short id. Returns each thing missing as
/// `inka eval` says it, in its order; none when the check holds.
///
/// It is a check of the records and of nothing else
/// ([`crate::history::check_records`]): the record files and the stored
/// views, with a symbolic link a commit holds where one of them or one of
/// their directories goes. The versions of the policy of a project
/// are not held to the history here, and nothing is said of them:
/// that reads the manifest and the policy file of each commit, which a
/// page does not hand over. What a commit holds under the directory of the
/// stored versions is not looked at either, a symbolic link there
/// included: whether a commit keeps stored versions is what its own
/// manifest says, and the manifest of the project as read is not taken in
/// its place.
///
/// # Errors
///
/// Returns [`OutsidePath`] when a path does not name a file inside the
/// project.
pub fn history_check(
    files: &Files,
    head: &Committed,
    parents: &[(String, Committed)],
) -> Result<Vec<String>, OutsidePath> {
    let storage = storage(files)?;
    let parents = parents
        .iter()
        .map(|(id, parent)| {
            Ok(crate::storage::Parent {
                id: id.clone(),
                full_id: id.clone(),
                files: placed_files(&parent.files)?,
                links: placed_links(&parent.links)?,
                submodules: std::collections::BTreeSet::new(),
            })
        })
        .collect::<Result<Vec<_>, OutsidePath>>()?;
    storage.set_history(Ok(crate::storage::Committed {
        // One history, given once: every reading of it names this commit.
        id: "HEAD".to_owned(),
        full_id: "HEAD".to_owned(),
        head: placed_files(&head.files)?,
        links: placed_links(&head.links)?,
        submodules: std::collections::BTreeSet::new(),
        parents,
    }));
    match crate::history::check_records(Path::new(ROOT), &storage) {
        // A page names a file as the repository does: relative to the
        // project and with `/`, whatever the separator of the platform.
        Ok(missing) => Ok(missing
            .into_iter()
            .map(|mut line| {
                if let Some(path) = relative(&line.path) {
                    line.path = PathBuf::from(path);
                }
                line.to_string()
            })
            .collect()),
        // The history was given whole: nothing of it is left unread.
        Err(unread) => Ok(vec![unread.to_string()]),
    }
}

/// `files` under [`ROOT`], as a storage's history holds them.
fn placed_files(files: &Files) -> Result<BTreeMap<PathBuf, Vec<u8>>, OutsidePath> {
    files
        .iter()
        .map(|(path, content)| Ok((placed(path)?, content.clone())))
        .collect()
}

/// `links` under [`ROOT`].
fn placed_links(links: &[String]) -> Result<std::collections::BTreeSet<PathBuf>, OutsidePath> {
    links.iter().map(|path| placed(path)).collect()
}

/// Whether every file the manifest of the project names still leads on the
/// disk where a page reads it: what a snapshot checked when the page read
/// the project, checked again before a write made on that reading. The
/// read state holds the bytes of each file, not the way a name with `..`
/// leads to it; a link changed since could make the core read another file
/// than the one the page computed with.
///
/// # Errors
///
/// Returns [`SnapshotError`] for a name that no longer leads where a page
/// reads it, or a manifest or file that cannot be inspected.
pub fn names_still_bound(project_dir: &Path) -> Result<(), SnapshotError> {
    let bounds = Bounds::of(project_dir)?;
    let manifest = crate::storage::read_regular(&project_dir.join("inka.toml"), true).ok();
    for file in named_files(manifest.as_deref()) {
        bound(&bounds, project_dir, &file)?;
    }
    Ok(())
}

/// Why a snapshot of the project could not be taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{path} cannot be read: {message}")]
pub struct SnapshotError {
    /// The file or directory, as the project's directory joined with it.
    pub path: String,
    /// What reading it said.
    pub message: String,
}

impl SnapshotError {
    fn of(path: &Path, message: impl std::fmt::Display) -> Self {
        Self {
            path: path.display().to_string(),
            message: message.to_string(),
        }
    }
}

/// The project's directory as the disk resolves it, which everything a
/// snapshot hands over must lie under.
struct Bounds {
    root: PathBuf,
}

/// Where a path of a snapshot leads on the disk.
enum Placed {
    /// Inside the project, at this real path.
    Inside(PathBuf),
    /// Not there, or not inside the project: left out.
    Out,
}

impl Bounds {
    fn of(project_dir: &Path) -> Result<Self, SnapshotError> {
        let root = std::fs::canonicalize(project_dir)
            .map_err(|failure| SnapshotError::of(project_dir, failure))?;
        Ok(Self { root })
    }

    /// Where `path` leads: inside the project, once links are followed, and
    /// in no `.git` directory; or out.
    fn place(&self, path: &Path) -> Result<Placed, SnapshotError> {
        let real = match std::fs::canonicalize(path) {
            Ok(real) => real,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Placed::Out);
            }
            Err(failure) => return Err(SnapshotError::of(path, failure)),
        };
        let inside = real.strip_prefix(&self.root).is_ok_and(|below| {
            below.components().all(|component| match component {
                Component::Normal(name) => !name.eq_ignore_ascii_case(".git"),
                _ => false,
            })
        });
        Ok(if inside {
            Placed::Inside(real)
        } else {
            Placed::Out
        })
    }
}

/// Reads the file at `path` into `files` under its name, when it is there
/// and inside the project; its bytes, or `None` when it is left out.
fn take(
    reader: &dyn ReadText,
    bounds: &Bounds,
    project_dir: &Path,
    path: &Path,
    files: &mut Files,
) -> Result<Option<Vec<u8>>, SnapshotError> {
    take_up_to(reader, bounds, project_dir, path, None, files)
}

/// [`take`], reading no more than `limit` bytes of the file when one is
/// given ([`ReadText::read_up_to`]).
fn take_up_to(
    reader: &dyn ReadText,
    bounds: &Bounds,
    project_dir: &Path,
    path: &Path,
    limit: Option<usize>,
    files: &mut Files,
) -> Result<Option<Vec<u8>>, SnapshotError> {
    let Some(name) = named(project_dir, path) else {
        return Ok(None);
    };
    let Placed::Inside(real) = bounds.place(path)? else {
        return Ok(None);
    };
    let metadata = std::fs::metadata(&real).map_err(|failure| SnapshotError::of(path, failure))?;
    if !metadata.is_file() {
        return Err(SnapshotError::of(path, "not a regular file"));
    }
    let outcome = match limit {
        Some(limit) => reader.read_up_to(path, limit),
        None => reader.read(path),
    };
    match outcome {
        Ok(content) => {
            files.insert(name, content.clone());
            Ok(Some(content))
        }
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(failure) => Err(SnapshotError::of(path, failure)),
    }
}

/// The entries of `dir`; none when it is not there.
fn listed(reader: &dyn ReadText, dir: &Path) -> Result<Vec<crate::storage::Entry>, SnapshotError> {
    match reader.list(dir) {
        Ok(entries) => Ok(entries),
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(failure) => Err(SnapshotError::of(dir, failure)),
    }
}

/// Reads every file named `*.<extension>` in `dir`, and under it when
/// `deep`, into `files`. A directory is entered once, by the real path it
/// leads to, and only inside the project.
#[allow(clippy::too_many_arguments)]
fn walk(
    reader: &dyn ReadText,
    bounds: &Bounds,
    project_dir: &Path,
    dir: &Path,
    extension: &str,
    deep: bool,
    visited: &mut std::collections::HashSet<PathBuf>,
    files: &mut Files,
) -> Result<(), SnapshotError> {
    let Placed::Inside(real) = bounds.place(dir)? else {
        return Ok(());
    };
    if !visited.insert(real) {
        return Ok(());
    }
    let mut entries = listed(reader, dir)?;
    entries.sort();
    for entry in entries {
        match entry.kind {
            // A name that is there and is no regular file is taken, and
            // fails the snapshot; one that leads nowhere is left out.
            EntryKind::File | EntryKind::Other
                if entry
                    .path
                    .extension()
                    .is_some_and(|found| found == extension) =>
            {
                take(reader, bounds, project_dir, &entry.path, files)?;
            }
            // Not passed over: what it holds would go unread, and the page
            // would compute from part of the project.
            EntryKind::Uninspected(kind)
                if entry
                    .path
                    .extension()
                    .is_some_and(|found| found == extension) =>
            {
                return Err(SnapshotError::of(&entry.path, std::io::Error::from(kind)));
            }
            EntryKind::Directory if deep => walk(
                reader,
                bounds,
                project_dir,
                &entry.path,
                extension,
                deep,
                visited,
                files,
            )?,
            _ => {}
        }
    }
    Ok(())
}

/// `path`, relative to the project, with `.` and `..` resolved by name;
/// `None` when it is absolute or `..` leads above the project.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut names: Vec<&std::ffi::OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => names.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                names.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!names.is_empty()).then(|| names.iter().collect())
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
        let line = r#"{"v":3,"target":"fiat:attitude_rule","view_hash":"sha256:616a184ea5006c3bf952c8620be0246b15d38627b5ea55c2214975721a552590","side":"pro","label":"hold","comment":"registered from source","re":null,"ancestors":[["shading","attitude_rule"],["power","shading"],["mission","power"]],"tags":[],"reviewer":"alice","timestamp":"2026-12-11T16:43:24Z","phase":"M1","until":null,"policy_hash":null,"frontend":"review","key_id":null,"sig":null,"cert":null}"#;
        review::StartRecord {
            covering: false,
            record: serde_json::from_str(line).expect("a record"),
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

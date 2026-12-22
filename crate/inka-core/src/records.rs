//! The record store of a project.
//!
//! A project keeps its records under `records/` — one `<name>.jsonl` per
//! approver, append-only — and, beside them, the local view each record
//! refers to, under `records/views/`. A project of format 2 keeps records
//! v2; one of format 3 keeps records v3, on nodes and on parts of the
//! policy, and the versions of the policy those on parts were written under,
//! under `records/policies/`. Append-only is the storage-side shape
//! of accountability: a judgement, once written, is never edited in place;
//! a change of mind is a new record.
//!
//! The store is read and written through the storage interface
//! ([`crate::storage`]): a write is conditional on what was read, and
//! nothing here touches the file system itself.
//!
//! Loading is loud on purpose: a line that is not a well-formed record of the
//! version the project's format reads fails with the file and the line,
//! never a skip, since a silently dropped
//! record would change what the argument appears to have agreed without
//! anyone noticing. A v1 line is such a line, refused by its version, as is
//! a v2 line in a project of format 3, and so
//! is a signed record whose signature does not verify under the issuer keys
//! the caller trusts ([`Issuers`]): every signed record loaded is verified,
//! and carries who signed it ([`v2::Record::signer`]). Two
//! lines with the same identifier are one record, and are read as one. The
//! one quiet case is a missing `records/` directory, which is how a project
//! that has recorded nothing yet looks.
//!
//! # Which records count
//!
//! That is not decided here. [`load`] answers with the records of the store,
//! and [`crate::counting`] counts them.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::hash::{StoredView, ViewHash};
use crate::identity::{Issuers, SignatureError};
use crate::manifest::Format;
use crate::policy::canonical;
use crate::record::v2::{self, RecordId};
use crate::record::v3::{self, PartRecord, Recorded};
use crate::source::{Diagnostics, Error};
use crate::storage::{DiskText, EntryKind, FileWrite, ReadText, Storage, WriteError};

/// The directory records live under, relative to the project root.
pub const RECORDS_DIR: &str = "records";

/// The directory the stored local views live under, inside the records
/// directory.
pub const VIEWS_DIR: &str = "views";

/// The directory the stored versions of the policy live under, inside the
/// records directory of a project of format 3.
pub const POLICIES_DIR: &str = "policies";

/// The extension of a stored version of the policy.
pub const POLICY_EXTENSION: &str = "inkapolicy";

/// The name of the directory a project of `format` keeps its records in.
#[must_use]
pub const fn store_name(format: Format) -> &'static str {
    match format {
        Format::V2 | Format::V3 => RECORDS_DIR,
    }
}

/// The directory the project at `project_dir`, of `format`, keeps its
/// records in.
#[must_use]
pub fn store_dir(project_dir: &Path, format: Format) -> PathBuf {
    project_dir.join(store_name(format))
}

/// The records of a store, in the version its project's format reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Records {
    /// The v2 records of a project of format 2, each once.
    V2(Vec<v2::Record>),
    /// The v3 records of a project of format 3, each once: those on nodes,
    /// and apart from them those on parts of the policy, each in the order
    /// they were read.
    V3 {
        nodes: Vec<v2::Record>,
        parts: Vec<PartRecord>,
        /// The versions of the policy stored beside the records, each with
        /// its canonical text, in the order of their file names: what is
        /// read to say which versions are formal, and so which roles a
        /// reviewer held (`policy-language.md` → Reviewing the policy).
        versions: Vec<(ViewHash, String)>,
    },
}

impl Records {
    /// No records, in the version `format` reads.
    #[must_use]
    pub fn empty(format: Format) -> Self {
        Self::of(format, Vec::new())
    }

    /// The records on nodes `written` in a store of `format`, as they are
    /// handed back from a write: nothing on a part.
    #[must_use]
    pub fn on_nodes_of(format: Format, written: Vec<v2::Record>) -> Self {
        match format {
            Format::V2 => Records::V2(written),
            Format::V3 => Records::V3 {
                nodes: written,
                parts: Vec::new(),
                versions: Vec::new(),
            },
        }
    }

    /// The records `read` from a store of `format`, sorted into those on
    /// nodes and those on parts.
    fn of(format: Format, read: Vec<Recorded>) -> Self {
        let mut nodes = Vec::new();
        let mut parts = Vec::new();
        for record in read {
            match record {
                Recorded::Node(record) => nodes.push(record),
                Recorded::Part(record) => parts.push(record),
            }
        }
        match format {
            Format::V2 => Records::V2(nodes),
            Format::V3 => Records::V3 {
                nodes,
                parts,
                versions: Vec::new(),
            },
        }
    }

    /// The records on nodes, whatever the version: what an evaluation of
    /// the argument and a review read.
    #[must_use]
    pub fn on_nodes(&self) -> &[v2::Record] {
        match self {
            Records::V2(records) | Records::V3 { nodes: records, .. } => records,
        }
    }

    /// As [`Records::on_nodes`], taken.
    #[must_use]
    pub fn into_nodes(self) -> Vec<v2::Record> {
        match self {
            Records::V2(records) | Records::V3 { nodes: records, .. } => records,
        }
    }

    /// The records on parts of the policy: none in a project of format 2.
    #[must_use]
    pub fn on_parts(&self) -> &[PartRecord] {
        match self {
            Records::V2(_) => &[],
            Records::V3 { parts, .. } => parts,
        }
    }

    /// The versions of the policy stored beside the records, each with its
    /// canonical text: none in a project of format 2.
    #[must_use]
    pub fn versions(&self) -> &[(ViewHash, String)] {
        match self {
            Records::V2(_) => &[],
            Records::V3 { versions, .. } => versions,
        }
    }
}

/// Loads the records in `store`, the record directory of a project of
/// `format`, from the working tree, verifying signed records under
/// `issuers`.
///
/// # Errors
///
/// As [`load_with`].
pub fn load(store: &Path, format: Format, issuers: &Issuers) -> Result<Records, StoreError> {
    load_with(store, format, &DiskText, issuers)
}

/// Loads the records in `store`, the record directory of a project of
/// `format`, read through `reader`, verifying signed records under
/// `issuers`.
///
/// In a project of format 3 the versions of the policy stored beside the
/// records are read with them ([`Records::versions`]).
///
/// # Errors
///
/// Returns the [`StoreError`] reading the store reports: see
/// [`load_dir_with`], and [`StoreError::BrokenVersion`] for a stored
/// version that is not the one its name says.
pub fn load_with(
    store: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Records, StoreError> {
    let read = load_lines_with(store, format, reader, issuers)?
        .into_iter()
        .map(|placed| placed.record)
        .collect();
    let mut records = Records::of(format, read);
    // The stored versions are read with the records: whether the policy in
    // the file is formal, and the roles a reviewer held, are read from the
    // store alone.
    if let Records::V3 { versions, .. } = &mut records {
        *versions = load_versions_with(store, reader)?;
    }
    Ok(records)
}

/// Reads every version of the policy stored under `records_dir`, through
/// `reader`: each with its hash and its canonical text, in the order of the
/// file names. None when the directory is not there.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the directory or a file cannot be
/// read, and [`StoreError::BrokenVersion`] when a file is not text, or its
/// text does not hash to its name: a stored version is never edited.
fn load_versions_with(
    records_dir: &Path,
    reader: &dyn ReadText,
) -> Result<Vec<(ViewHash, String)>, StoreError> {
    let directory = records_dir.join(POLICIES_DIR);
    files_with_extension(&directory, POLICY_EXTENSION, reader)?
        .into_iter()
        .map(|path| {
            let content = reader.read(&path).map_err(|source| StoreError::Read {
                path: path.clone(),
                source,
            })?;
            let text = String::from_utf8(content).map_err(|error| StoreError::BrokenVersion {
                path: path.clone(),
                message: format!("it is not text: {error}"),
            })?;
            let hash = canonical::version_hash(&text);
            if version_file(records_dir, hash) != path {
                return Err(StoreError::BrokenVersion {
                    path,
                    message: format!("its text hashes to {hash}"),
                });
            }
            Ok((hash, text))
        })
        .collect()
}

/// As [`load_with`], for a caller that goes on to record through `reader`:
/// under format 2 the stored views must be there to list
/// ([`load_dir_to_record_with`]).
///
/// # Errors
///
/// As [`load_with`], and [`StoreError::Read`] when the directory of the
/// stored views cannot be listed.
pub fn load_to_record_with(
    store: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Records, StoreError> {
    let records = load_with(store, format, reader, issuers)?;
    list_views(store, reader)?;
    Ok(records)
}

/// Appends one v2 record to its approver's file under `records_dir`,
/// through `storage`: [`record`] with that one record and no view.
///
/// # Errors
///
/// As [`record`].
///
/// # Panics
///
/// As [`record`].
pub fn append<S: Storage>(
    storage: &S,
    records_dir: &Path,
    record: &v2::Record,
) -> Result<(), StoreError> {
    self::record(storage, records_dir, &[], std::slice::from_ref(record))
}

/// Stores the local view `hash` names under `records_dir`, through
/// `storage`, unless it is stored already: [`record`] with that one view and
/// no record.
///
/// # Errors
///
/// As [`record`].
///
/// # Panics
///
/// As [`record`].
pub fn store_view<S: Storage>(
    storage: &S,
    records_dir: &Path,
    hash: ViewHash,
    view: &StoredView,
) -> Result<(), StoreError> {
    record(storage, records_dir, &[(hash, view)], &[])
}

/// Writes what one operation records under `records_dir`, through
/// `storage`, in one conditional write: the local views in `views` that are
/// not stored yet, and `records`, all by one approver, appended to that
/// approver's file in the order given. Either all of it is in the store or
/// none of it is, and a record never names a view that is not stored.
///
/// # The condition
///
/// The write is conditional on everything read through `storage` so far, to
/// which this adds the listing of the records directory, the content of the
/// approver's file and the file of each view. If any of it has changed by
/// the time of the write — a record appended by anyone, an approver's file
/// or a view added — nothing is written, and the caller is told what
/// changed. A caller that decides from the records — whether a comment is
/// required, whether a hold is in force — reads them through the same
/// storage first, so that what it decided from is what its write is
/// conditional on.
///
/// # The approver's file
///
/// An approver has one file, whatever the case their name is entered in
/// (see [`v2::same_name`]): the records go to the file that already has
/// their name as its stem, the case of letters apart, and only when there is
/// none is `<name as entered>.jsonl` created. A record keeps the name as
/// entered. The file is chosen from the listing the write is conditional
/// on, under the lock the write takes: two writers making an approver's
/// first record under two spellings cannot each find no file and each make
/// their own — the second finds the listing changed and writes nothing.
///
/// inka itself never makes a second file for an approver. Should two be
/// there all the same — which only a file system that tells case apart
/// allows, and only when something else put them there — the records go to
/// the last of them in the order [`load_dir`] reads them, so that they are
/// the last records read for their approver, as records just written must
/// be.
///
/// That is said of a record that is new to the store. A record whose
/// identifier is already in it is the same record, and is not moved by
/// being written again: its line is appended like any other — it may differ
/// from the first in its signature and certificate, which the identifier
/// does not cover — and the reader keeps the record once, where it first
/// stood.
///
/// # The views
///
/// A stored view is published once and never rewritten, so what is
/// published must be right: each view handed over is recomputed first, and
/// one that does not hash to the name it would be stored under, or that is
/// no local view at all, is refused before anything is read or written.
///
/// A view whose file is not there is written with the records. One whose
/// file is there is read and held against its name: when it recomputes to
/// it, it is this view, and it is left as it is; when it does not, that is
/// an error, the file is left as it is, and nothing is recorded. The read
/// is part of the condition, so a file that appears under the name between
/// the read and the write stops the write.
///
/// # A write that fails part way
///
/// The files are written one after another, the views first. In a working
/// tree a failure in between — the records directory cannot be written,
/// say — can therefore leave a view stored and no record that names it,
/// never the other way round. Such a view is valid, is what a later write
/// of the same view finds and leaves as it is, and is harmless: nothing
/// counts a view. The storage the write went through has then read a
/// project that is no longer the one on disk, and is not written through
/// again: the next operation reads the project anew.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the records directory cannot be listed
/// or a file cannot be read, [`StoreError::MismatchedView`] when a view
/// handed over does not hash to its name, [`StoreError::BrokenView`] when
/// the file under the name of a view does not hold that view,
/// [`StoreError::Changed`] when
/// what was read has changed since, [`StoreError::Locked`] when another
/// writer keeps the storage locked, and [`StoreError::Write`] when a
/// directory or file cannot be created or written.
///
/// # Panics
///
/// Panics if the records are not all by one approver, which is the caller's
/// to ensure, or if a record or a view fails to serialize to JSON, which a
/// validated one cannot do.
pub fn record<S: Storage>(
    storage: &S,
    records_dir: &Path,
    views: &[(ViewHash, &StoredView)],
    records: &[v2::Record],
) -> Result<(), StoreError> {
    record_beside(storage, records_dir, views, records, &[])
}

/// As [`record`], with the files of `beside` — each a path and its new
/// content — handed to the storage in the same conditional write, before
/// the views: the source a review writes a defeater into goes with the
/// records that belong to it.
///
/// The condition is one for all of them: when anything that was read has
/// changed, none of the files is written. Past that check, what "together"
/// means is the storage's. A working tree replaces the files one after
/// another, each atomically, in the order given, and when one of them
/// fails it puts back those before it: the files of `beside` and the
/// records are then both there, or neither is.
///
/// Three things that does not cover. A crash between two replacements
/// leaves the earlier ones written. So does a putting back that fails
/// itself. And a file that something else changed after it was replaced is
/// not put back over that change. The error names what was left in the
/// last two, and how: as the write made it, changed by something else, or
/// not readable ([`StoreError::WriteLeft`]).
///
/// For a defeater, the file of `beside` left as it was written is a block
/// in the source with no hold on it, and, for one written from a hold,
/// that hold unreleased. `inka check` fails on a defeater that is not
/// registered and the next session registers it — unless a hold of its
/// kind and view hash already names the node that lists it, in which case
/// neither happens. So the hold it was written from is to be released only
/// once a hold is seen to be in force on the defeater, placed by hand if
/// need be. When only files of the store were left, the source was put
/// back: there is no defeater, and the hold stands.
///
/// A path of `beside` under `records_dir` is refused: the files of the
/// store are written by this function alone.
///
/// # Errors
///
/// As [`record`].
///
/// # Panics
///
/// As [`record`].
pub fn record_beside<S: Storage>(
    storage: &S,
    records_dir: &Path,
    views: &[(ViewHash, &StoredView)],
    records: &[v2::Record],
    beside: &[(PathBuf, Vec<u8>)],
) -> Result<(), StoreError> {
    let lines: Vec<Line<'_>> = records
        .iter()
        .map(|record| Line {
            reviewer: record.approver(),
            json: serde_json::to_vec(record).expect("a record serializes to JSON"),
        })
        .collect();
    write(storage, records_dir, views, None, &lines, beside)
}

/// Writes records on parts of the policy under `records_dir`, through
/// `storage`, in one conditional write, as [`record`] writes records on
/// nodes: the version of the policy `version` names, its hash and its
/// canonical text, stored under `records/policies/` unless it is there
/// already, and `records`, all by one reviewer, appended to that reviewer's
/// file in the order given.
///
/// A stored version is held as a stored view is: the text handed over is
/// hashed first, and one that does not hash to its name is refused before
/// anything is read or written; a file already under the name is read and
/// held against it, left as it is when it holds that version, and an error
/// when it does not.
///
/// # Errors
///
/// As [`record`], with [`StoreError::MismatchedVersion`] and
/// [`StoreError::BrokenVersion`] for a version as [`record`] has them for a
/// view.
///
/// # Panics
///
/// As [`record`].
pub fn record_on_parts<S: Storage>(
    storage: &S,
    records_dir: &Path,
    version: (ViewHash, &str),
    records: &[PartRecord],
) -> Result<(), StoreError> {
    let lines: Vec<Line<'_>> = records
        .iter()
        .map(|record| Line {
            reviewer: record.reviewer(),
            json: serde_json::to_vec(record).expect("a record serializes to JSON"),
        })
        .collect();
    write(storage, records_dir, &[], Some(version), &lines, &[])
}

/// One record as it is appended: whose file it goes in, and its JSON.
struct Line<'a> {
    reviewer: &'a str,
    json: Vec<u8>,
}

/// What [`record_beside`] and [`record_on_parts`] write: the files of
/// `beside`, the views, the version, and the lines, in one conditional
/// write.
fn write<S: Storage>(
    storage: &S,
    records_dir: &Path,
    views: &[(ViewHash, &StoredView)],
    version: Option<(ViewHash, &str)>,
    records: &[Line<'_>],
    beside: &[(PathBuf, Vec<u8>)],
) -> Result<(), StoreError> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    // Held from the reads to the write, as in `acceptances::append`: a storage
    // keeps one state for everything read through it, and two writes
    // through one storage at once could each take the other's for part of
    // what it had read.
    let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);

    // Before anything else: what is written beside the records is not of
    // the store. A file of the store handed over here would stand in for
    // what this function writes there — a view it then does not check, a
    // record file it then does not append to.
    if let Some((path, _)) = beside
        .iter()
        .find(|(path, _)| path.starts_with(records_dir))
    {
        return Err(StoreError::InTheStore { path: path.clone() });
    }
    // A view is stored under the hash it has.
    for (hash, view) in views {
        let mismatched = |message: String| StoreError::MismatchedView {
            path: view_file(records_dir, *hash),
            message,
        };
        match view.view_hash() {
            Ok(found) if found == *hash => {}
            Ok(found) => return Err(mismatched(format!("its content hashes to {found}"))),
            Err(error) => return Err(mismatched(format!("it is not a local view: {error}"))),
        }
    }
    // A version is stored under the hash it has.
    if let Some((hash, text)) = version {
        let found = canonical::version_hash(text);
        if found != hash {
            return Err(StoreError::MismatchedVersion {
                path: version_file(records_dir, hash),
                message: format!("its text hashes to {found}"),
            });
        }
    }

    // (path, content) of every file the write creates or replaces: the
    // views first, then the approver's file.
    let mut files: Vec<(PathBuf, Vec<u8>)> = beside.to_vec();
    for (hash, view) in views {
        let path = view_file(records_dir, *hash);
        if files.iter().any(|(written, _)| *written == path) {
            continue;
        }
        match storage.read(&path) {
            Ok(content) => existing_view(&path, &content, *hash)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut text =
                    serde_json::to_string_pretty(view).expect("a stored view serializes to JSON");
                text.push('\n');
                files.push((path, text.into_bytes()));
            }
            Err(source) => return Err(StoreError::Read { path, source }),
        }
    }
    if let Some(version) = version {
        files.extend(version_to_write(storage, records_dir, version)?);
    }

    if let Some((first, rest)) = records.split_first() {
        assert!(
            rest.iter()
                .all(|record| v2::same_name(record.reviewer, first.reviewer)),
            "the records of one operation are by one approver"
        );
        let owner = file_owner(records_dir, first.reviewer, storage)?;
        let path = records_dir.join(format!("{owner}.jsonl"));
        let mut content = match storage.read(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(StoreError::Read { path, source }),
        };
        if content.last().is_some_and(|&last| last != b'\n') {
            content.push(b'\n');
        }
        for record in records {
            content.extend_from_slice(&record.json);
            content.push(b'\n');
        }
        files.push((path, content));
    }

    if files.is_empty() {
        return Ok(());
    }
    let writes: Vec<FileWrite<'_>> = files
        .iter()
        .map(|(path, content)| FileWrite { path, content })
        .collect();
    storage
        .write(&storage.state(), &writes)
        .map_err(|error| match error {
            WriteError::Changed { path } => StoreError::Changed { path },
            WriteError::Locked { path } => StoreError::Locked { path },
            WriteError::Io { path, source } => StoreError::Write { path, source },
            WriteError::Left {
                path,
                source,
                left,
                changed,
                unread,
            } => StoreError::WriteLeft {
                path,
                source,
                left,
                changed,
                unread,
            },
        })
}

/// The stem of the file under `store`, the record directory of a project of
/// `format`, that a record of `approver` written now goes in, as the working
/// tree has it: what follows `<store>/` and precedes `.jsonl`. That is the
/// name as the approver's file has it, which may differ from `approver` in
/// the case of its letters (see [`record`]). A store that cannot be listed gives the
/// name as entered: this is for saying where a record went or will go, and
/// the write itself reports what is wrong with the store.
#[must_use]
pub fn file_stem(store: &Path, format: Format, approver: &str) -> String {
    file_stem_with(store, format, approver, &DiskText)
}

/// [`file_stem`], with the store listed through `reader`: the storage a
/// record is written through, so that the file named is the one written.
#[must_use]
pub fn file_stem_with(
    store: &Path,
    format: Format,
    approver: &str,
    reader: &dyn ReadText,
) -> String {
    match format {
        Format::V2 | Format::V3 => {
            file_owner(store, approver, reader).unwrap_or_else(|_| approver.to_owned())
        }
    }
}

/// The stem of the file the records of `approver` go in: that of the last
/// record file, in the order they are read, whose stem is the approver's
/// name; the name as it is given when there is none. The last, so that what
/// is appended is read after every record the approver already has.
///
/// The directory is listed through `reader`. When that is the storage a
/// record is then written through ([`record`]), the listing is part of what
/// the write is conditional on, and the write checks it again under its
/// lock: the file chosen here is still the right one when the record lands,
/// or nothing is written. Two writers making an approver's first record at
/// the same time, under two spellings of the name, therefore do not each
/// make a file: the one that writes second finds the directory changed.
fn file_owner(
    records_dir: &Path,
    approver: &str,
    reader: &dyn ReadText,
) -> Result<String, StoreError> {
    let existing = files_with_extension(records_dir, "jsonl", reader)?
        .into_iter()
        .filter_map(|file| Some(file.file_stem()?.to_str()?.to_owned()))
        .rfind(|stem| v2::same_name(stem, approver));
    Ok(existing.unwrap_or_else(|| approver.to_owned()))
}

/// Loads every v2 record under a records directory, file by file in sorted
/// path order, each record once.
///
/// The order of the records is the order everything that asks for "the last
/// record" goes by: files in the byte order of their paths, and the lines of
/// a file in the order they stand. An approver has one file, so their
/// records are in the order they were written. Where two files have the same
/// name but for the case of its letters, they are one approver's (see
/// [`v2::same_name`]), and that is no error. inka itself never makes the
/// second, and [`record`] writes to the one read last, so a record written
/// through the store is the approver's last. Otherwise the order across two
/// such files is the byte order of their names and nothing else: all the
/// records of the file that sorts first — capitals before small letters —
/// come before all those of the other, whenever each was written.
///
/// A missing directory is an empty record set. Only the `*.jsonl` entries of
/// the directory itself are read, so the stored views beside them are not.
/// Lines with the same identifier are one record: the first is kept.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the directory or a file in it cannot be
/// read, [`StoreError::MalformedLine`] when a line is not a well-formed v2
/// record — a blank line, an unknown or missing field, a v1 record, a release
/// without `re` — [`StoreError::ApproverMismatch`] when a record names an
/// approver other than the one whose file it sits in, and
/// [`StoreError::Unverified`] when a signed record does not verify under
/// `issuers`.
pub fn load_dir(records_dir: &Path, issuers: &Issuers) -> Result<Vec<v2::Record>, StoreError> {
    load_dir_with(records_dir, &DiskText, issuers)
}

/// As [`load_dir`], read through `reader`.
///
/// The records do not depend on the stored views, and neither does a read
/// of them: an evaluation, a page and the language server read the records
/// whatever is wrong with the directory of the views, which `inka check`
/// reports ([`check`]). A caller that goes on to record reads through
/// [`load_dir_to_record_with`] instead.
///
/// # Errors
///
/// As [`load_dir`].
pub fn load_dir_with(
    records_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<v2::Record>, StoreError> {
    Ok(load_placed_with(records_dir, reader, issuers)?
        .into_iter()
        .map(|placed| placed.record)
        .collect())
}

/// One record as it was read, with where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub record: v2::Record,
    /// Its file, by the path the core forms for it.
    pub path: PathBuf,
    /// Its line in the file, from 1.
    pub line: usize,
    /// The line as it was read and verified, without the line feed that
    /// ends it: what is compared with the history, so that it is the line
    /// the record was read from and not what the file holds by then.
    pub source: Vec<u8>,
}

/// As [`load_dir_with`], each record with its file and its line: the first
/// line of the record, when it stands on several.
///
/// # Errors
///
/// As [`load_dir`].
pub fn load_placed_with(
    records_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<Placed>, StoreError> {
    Ok(load_lines_with(records_dir, Format::V2, reader, issuers)?
        .into_iter()
        .filter_map(|placed| match placed.record {
            Recorded::Node(record) => Some(Placed {
                record,
                path: placed.path,
                line: placed.line,
                source: placed.source,
            }),
            Recorded::Part(_) => None,
        })
        .collect())
}

/// One record of either kind as it was read, with where it stands: as
/// [`Placed`], for a store of any format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedLine {
    /// The record: on a node, of the version the format reads, or, in
    /// format 3, on a part.
    pub record: Recorded,
    /// Its file, by the path the core forms for it.
    pub path: PathBuf,
    /// Its line in the file, from 1.
    pub line: usize,
    /// The line as it was read and verified, without its line feed.
    pub source: Vec<u8>,
}

/// Loads every record under `records_dir`, the record directory of a
/// project of `format`, in the order of [`load_dir`], each once, with where
/// it stands.
///
/// # Errors
///
/// As [`load_dir`]; in a project of format 3, a line that is not a record
/// v3 — a record v2 among them — is a [`StoreError::MalformedLine`] that
/// names its version.
pub fn load_lines_with(
    records_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<PlacedLine>, StoreError> {
    let mut seen: HashSet<RecordId> = HashSet::new();
    let mut records = Vec::new();
    for file in files_with_extension(records_dir, "jsonl", reader)? {
        // Every line is a record: a blank one is an error.
        for (index, (record, source)) in load_file(&file, format, reader, issuers)?
            .into_iter()
            .enumerate()
        {
            if seen.insert(record.id()) {
                records.push(PlacedLine {
                    record,
                    path: file.clone(),
                    line: index + 1,
                    source,
                });
            }
        }
    }
    Ok(records)
}

/// The records that [`load_lines_with`] would keep from the record store
/// of a project of `format` that held `files`, each by the path the core
/// forms for it: the files
/// directly under `records_dir` named `*.jsonl`, in sorted path order, each
/// record's first line kept and every later one of the same identifier left
/// out. A file that would not load is passed over, so that what it holds
/// counts as not kept; nothing here is an error.
#[must_use]
pub fn placed_in(
    records_dir: &Path,
    format: Format,
    files: &BTreeMap<PathBuf, Vec<u8>>,
    issuers: &Issuers,
) -> Vec<PlacedLine> {
    let mut seen: HashSet<RecordId> = HashSet::new();
    let mut records = Vec::new();
    for (file, content) in files {
        if file.parent() != Some(records_dir)
            || file
                .extension()
                .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        let Ok(parsed) = parse_file(file, format, content, issuers) else {
            continue;
        };
        for (index, (record, source)) in parsed.into_iter().enumerate() {
            if seen.insert(record.id()) {
                records.push(PlacedLine {
                    record,
                    path: file.clone(),
                    line: index + 1,
                    source,
                });
            }
        }
    }
    records
}

/// As [`load_dir_with`], for a caller that goes on to record through
/// `reader`: the directory of the stored views is listed too, for the state
/// alone. The write is then conditional on which views are stored, so one
/// that appears afterwards stops it; and a store whose views cannot be
/// listed is not written to.
///
/// # Errors
///
/// As [`load_dir`], and [`StoreError::Read`] when the directory of the
/// stored views is there and cannot be listed.
pub fn load_dir_to_record_with(
    records_dir: &Path,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<v2::Record>, StoreError> {
    let records = load_dir_with(records_dir, reader, issuers)?;
    list_views(records_dir, reader)?;
    Ok(records)
}

/// Lists the directory of the stored views through `reader`, for the state
/// alone: see [`load_dir_to_record_with`].
fn list_views(records_dir: &Path, reader: &dyn ReadText) -> Result<(), StoreError> {
    // Not read: only what is there, and that it may not be.
    let views = records_dir.join(VIEWS_DIR);
    match reader.list(&views) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(StoreError::Read {
            path: views,
            source,
        }),
    }
}

/// Loads every line of one approver's file, in stored order, duplicates
/// included, each signed one verified under `issuers`, each with the line it
/// was read from.
fn load_file(
    path: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<Vec<(Recorded, Vec<u8>)>, StoreError> {
    let content = reader.read(path).map_err(|source| StoreError::Read {
        path: path.to_owned(),
        source,
    })?;
    parse_file(path, format, &content, issuers)
}

/// As [`load_file`], for the file at `path` holding `content`.
fn parse_file(
    path: &Path,
    format: Format,
    content: &[u8],
    issuers: &Issuers,
) -> Result<Vec<(Recorded, Vec<u8>)>, StoreError> {
    let owner = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();

    if content.is_empty() {
        return Ok(Vec::new());
    }
    // A final newline ends the last line; it does not start an empty one.
    content
        .strip_suffix(b"\n")
        .unwrap_or(content)
        .split(|&byte| byte == b'\n')
        .enumerate()
        .map(|(index, bytes)| {
            let line_number = index + 1;
            let malformed = |message: String| StoreError::MalformedLine {
                path: path.to_owned(),
                line: line_number,
                message,
            };
            let line = std::str::from_utf8(bytes).map_err(|error| malformed(error.to_string()))?;
            if line.trim().is_empty() {
                return Err(malformed(
                    "blank line; a records file is one record per line".to_owned(),
                ));
            }
            let record = match format {
                Format::V2 => v2::Record::from_line(line).map(Recorded::Node),
                Format::V3 => v3::Recorded::from_line(line),
            }
            .map_err(|error| malformed(error.to_string()))?;
            // The file is the approver's whatever the case either is in.
            if !v2::same_name(record.reviewer(), &owner) {
                return Err(StoreError::ApproverMismatch {
                    path: path.to_owned(),
                    line: line_number,
                    found: record.reviewer().to_owned(),
                    expected: owner.clone(),
                });
            }
            record
                .verified(issuers)
                .map(|record| (record, bytes.to_vec()))
                .map_err(|reason| StoreError::Unverified {
                    path: path.to_owned(),
                    line: line_number,
                    reason,
                })
        })
        .collect()
}

/// The files directly under `directory` with `extension`, listed through
/// `reader`, in sorted path order; none when the directory is not there.
fn files_with_extension(
    directory: &Path,
    extension: &str,
    reader: &dyn ReadText,
) -> Result<Vec<PathBuf>, StoreError> {
    let entries = match reader.list(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(StoreError::Read {
                path: directory.to_owned(),
                source,
            });
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        if entry.path.extension().is_none_or(|ext| ext != extension) {
            continue;
        }
        match entry.kind {
            EntryKind::File => files.push(entry.path),
            // Not passed over: what it holds would go unread.
            EntryKind::Uninspected(kind) => return Err(uninspected(entry.path, kind)),
            EntryKind::Directory | EntryKind::Other => {}
        }
    }
    files.sort();
    Ok(files)
}

/// The error for an entry at `path` that a listing could not tell the kind
/// of, for the reason `kind`.
fn uninspected(path: PathBuf, kind: io::ErrorKind) -> StoreError {
    StoreError::Read {
        path,
        source: io::Error::from(kind),
    }
}

/// A file of the record store that has a carriage return before a line
/// feed, as git's conversion of line endings writes it on checkout, and
/// what it holds without them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithCrlf {
    /// The file, by the path the core forms for it.
    pub path: PathBuf,
    /// Its content with each carriage return that a line feed follows taken
    /// away, and nothing else changed.
    pub with_lf: Vec<u8>,
}

/// The files of the record store of the project at `project_dir`, of
/// `format`, that have CRLF line endings, read through `reader`, in sorted
/// path order: the files the check against the history compares byte for
/// byte ([`crate::history`]), each with the LF line endings `inka fmt` gives
/// it back.
///
/// Those are the `*.jsonl` files directly in `records/` and every file under
/// `records/views/`, at any depth, and in a project of format 3 every file
/// under `records/policies/` too: what the lines of `.gitattributes` a new
/// project has keep git from converting.
///
/// Only regular files are read, and none is written. Each file is given
/// once, by the first of its paths in sorted order, however many paths lead
/// to it through symbolic links; and each directory under `records/views/`
/// is listed once.
///
/// A file that `HEAD` holds with a carriage return before a line feed is
/// not given: CRLF is what was committed, and the check against the history
/// holds the working tree to it. `HEAD` is read through
/// [`ReadText::committed`], and nothing else of the history; when it cannot
/// be read, no file is kept back for it.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when one of the directories or files is
/// there and cannot be read, when what an entry of them is cannot be found
/// out, and when the links of a path cannot be followed.
pub fn with_crlf(
    project_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
) -> Result<Vec<WithCrlf>, StoreError> {
    let records_dir = store_dir(project_dir, format);
    let mut files = files_with_extension(&records_dir, "jsonl", reader)?;
    let mut visited = HashSet::new();
    files_below(
        &records_dir.join(VIEWS_DIR),
        reader,
        &mut visited,
        &mut files,
    )?;
    if format == Format::V3 {
        files_below(
            &records_dir.join(POLICIES_DIR),
            reader,
            &mut visited,
            &mut files,
        )?;
    }
    files.sort();
    let committed = committed_with_crlf(project_dir, reader);
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for path in files {
        let real = real_path(&path, reader)?;
        if committed.contains(&real) || !seen.insert(real) {
            continue;
        }
        let content = reader.read(&path).map_err(|source| StoreError::Read {
            path: path.clone(),
            source,
        })?;
        let with_lf = without_carriage_returns(&content);
        if with_lf.len() != content.len() {
            found.push(WithCrlf { path, with_lf });
        }
    }
    Ok(found)
}

/// Adds to `files` every regular file under `directory`, at any depth,
/// listed through `reader`; nothing when the directory is not there.
///
/// A directory is listed only the first time it is reached, by its real
/// path: `visited` holds those listed so far. A directory that two links
/// lead to is listed once, and a link back up does not go on for ever.
fn files_below(
    directory: &Path,
    reader: &dyn ReadText,
    visited: &mut HashSet<PathBuf>,
    files: &mut Vec<PathBuf>,
) -> Result<(), StoreError> {
    if !visited.insert(real_path(directory, reader)?) {
        return Ok(());
    }
    let mut entries = match reader.list(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(StoreError::Read {
                path: directory.to_owned(),
                source,
            });
        }
    };
    // Sorted, so that which of two paths to one directory is listed does
    // not depend on the order the storage lists in.
    entries.sort();
    for entry in entries {
        match entry.kind {
            EntryKind::File => files.push(entry.path),
            EntryKind::Directory => files_below(&entry.path, reader, visited, files)?,
            EntryKind::Other => {}
            EntryKind::Uninspected(kind) => return Err(uninspected(entry.path, kind)),
        }
    }
    Ok(())
}

/// The real paths of the files under the records directory of the project
/// at `project_dir` that `HEAD` holds with a carriage return before a line
/// feed; none when the history cannot be read.
fn committed_with_crlf(project_dir: &Path, reader: &dyn ReadText) -> HashSet<PathBuf> {
    let Ok(committed) = reader.committed(project_dir, &[Path::new(RECORDS_DIR)]) else {
        return HashSet::new();
    };
    committed
        .head
        .iter()
        .filter(|(_, content)| content.windows(2).any(|pair| pair == b"\r\n"))
        // A path the working tree does not lead anywhere real is compared
        // as it is.
        .map(|(path, _)| reader.real_path(path).unwrap_or_else(|_| path.clone()))
        .collect()
}

/// The real path of `path` ([`ReadText::real_path`]), or the error that
/// names it.
fn real_path(path: &Path, reader: &dyn ReadText) -> Result<PathBuf, StoreError> {
    reader.real_path(path).map_err(|source| StoreError::Read {
        path: path.to_owned(),
        source,
    })
}

/// `content` with each CRLF as the LF git would store for it: a carriage
/// return that a line feed follows is taken away, and one that no line feed
/// follows is kept.
#[must_use]
pub fn without_carriage_returns(content: &[u8]) -> Vec<u8> {
    let mut without = Vec::with_capacity(content.len());
    for (index, &byte) in content.iter().enumerate() {
        if byte != b'\r' || content.get(index + 1) != Some(&b'\n') {
            without.push(byte);
        }
    }
    without
}

/// The file the stored view with `hash` belongs in.
fn view_file(records_dir: &Path, hash: ViewHash) -> PathBuf {
    // The hash as it is written everywhere, without the name of the
    // algorithm in front.
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().unwrap_or(&spelled);
    records_dir.join(VIEWS_DIR).join(format!("{hex}.json"))
}

/// Where the version of the policy `hash` names is stored under
/// `records_dir`: `policies/<hex>.inkapolicy`.
pub(crate) fn version_file(records_dir: &Path, hash: ViewHash) -> PathBuf {
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().unwrap_or(&spelled);
    records_dir
        .join(POLICIES_DIR)
        .join(format!("{hex}.{POLICY_EXTENSION}"))
}

/// The file to write for the version `hash` and `text` under
/// `records_dir`: none when it is stored already, which is read through
/// `storage` and held against its name.
fn version_to_write<S: Storage>(
    storage: &S,
    records_dir: &Path,
    (hash, text): (ViewHash, &str),
) -> Result<Option<(PathBuf, Vec<u8>)>, StoreError> {
    let path = version_file(records_dir, hash);
    match stored_version(&path, storage)? {
        Some(content) => existing_version(&path, &content, hash).map(|()| None),
        None => Ok(Some((path, text.as_bytes().to_vec()))),
    }
}

/// What the file of a stored version at `path` holds, read through
/// `reader`: `None` when nothing is there.
///
/// The path is formed from a hash, and not given by a listing, so what is
/// there is asked for before it is opened ([`ReadText::is_file`]): a pipe
/// nobody writes to would be waited on for ever, with the writes of the
/// process held behind it. What is no regular file is either nothing or
/// something else, which the listing of the directory tells apart: nothing
/// is a version still to store, and anything else is an error.
fn stored_version(path: &Path, reader: &dyn ReadText) -> Result<Option<Vec<u8>>, StoreError> {
    if !reader.is_file(path) {
        match entry_at(path, reader)? {
            // Nothing there, or a file that has appeared since: the read
            // says which.
            None | Some(EntryKind::File) => {}
            Some(EntryKind::Uninspected(kind)) => return Err(uninspected(path.to_owned(), kind)),
            Some(EntryKind::Directory | EntryKind::Other) => {
                return Err(StoreError::Read {
                    path: path.to_owned(),
                    source: io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
                });
            }
        }
    }
    match reader.read(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Read {
            path: path.to_owned(),
            source,
        }),
    }
}

/// What the directory above `path` lists at `path`, through `reader`:
/// `None` when it lists nothing there, or is not there itself.
fn entry_at(path: &Path, reader: &dyn ReadText) -> Result<Option<EntryKind>, StoreError> {
    let Some(directory) = path.parent() else {
        return Ok(None);
    };
    match reader.list(directory) {
        Ok(entries) => Ok(entries
            .into_iter()
            .find(|entry| entry.path == path)
            .map(|entry| entry.kind)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Read {
            path: directory.to_owned(),
            source,
        }),
    }
}

/// Checks that `content` is the stored version of the policy the file at
/// `path` is named after: a file of `policies/` whose name is the hash its
/// text has, spelled as the core spells it. What a page asks to store as a
/// version is held to this, as what the core stores is.
///
/// # Errors
///
/// Returns [`StoreError::BrokenVersion`] when the name is not a hash as the
/// core writes it, or the content is not text hashing to it.
pub fn check_version_file(path: &Path, content: &[u8]) -> Result<(), StoreError> {
    let broken = |message: String| StoreError::BrokenVersion {
        path: path.to_owned(),
        message,
    };
    let stem = path
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| broken("its name is not the hash of a version".to_owned()))?;
    let hash: ViewHash = format!("sha256:{stem}")
        .parse()
        .map_err(|error| broken(format!("its name is not the hash of a version: {error}")))?;
    let spelled = path
        .parent()
        .and_then(Path::parent)
        .map(|records_dir| version_file(records_dir, hash));
    if spelled.as_deref() != Some(path) {
        return Err(broken(
            "its name is not the hash of a version as the core spells it".to_owned(),
        ));
    }
    existing_version(path, content, hash)
}

/// Holds the file at `path`, read as `content`, to the version `hash`: it
/// must be text whose version hash is `hash`.
fn existing_version(path: &Path, content: &[u8], hash: ViewHash) -> Result<(), StoreError> {
    let found = std::str::from_utf8(content)
        .map(canonical::version_hash)
        .map_err(|error| StoreError::BrokenVersion {
            path: path.to_owned(),
            message: format!("it is not text: {error}"),
        })?;
    if found == hash {
        Ok(())
    } else {
        Err(StoreError::BrokenVersion {
            path: path.to_owned(),
            message: format!("its text hashes to {found}"),
        })
    }
}

/// Reads the stored version of the policy `hash` names under `records_dir`,
/// through `reader`: its canonical text, or `None` when it is not stored.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the file is there and cannot be read,
/// or what is there is no regular file, which is not opened, and
/// [`StoreError::BrokenVersion`] when it does not hold that version.
pub fn load_version_with(
    records_dir: &Path,
    hash: ViewHash,
    reader: &dyn ReadText,
) -> Result<Option<String>, StoreError> {
    let path = version_file(records_dir, hash);
    let Some(content) = stored_version(&path, reader)? else {
        return Ok(None);
    };
    existing_version(&path, &content, hash)?;
    String::from_utf8(content)
        .map(Some)
        .map_err(|error| StoreError::BrokenVersion {
            path,
            message: format!("it is not text: {error}"),
        })
}

/// Checks that `content` is the stored view the file at `path` is named
/// after: a file of `views/` whose name is the hash its content has, spelled
/// as the core spells it. What a page asks to store as a view is held to
/// this, as what the core stores is.
///
/// # Errors
///
/// Returns [`StoreError::BrokenView`] when the name is not a view hash as
/// the core writes it, or the content is not a stored view hashing to it.
pub fn check_view_file(path: &Path, content: &[u8]) -> Result<(), StoreError> {
    let broken = |message: String| StoreError::BrokenView {
        path: path.to_owned(),
        message,
    };
    let stem = path
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| broken("its name is not a view hash".to_owned()))?;
    let hash: ViewHash = format!("sha256:{stem}")
        .parse()
        .map_err(|error| broken(format!("its name is not a view hash: {error}")))?;
    let spelled = path
        .parent()
        .and_then(Path::parent)
        .map(|records_dir| view_file(records_dir, hash));
    if spelled.as_deref() != Some(path) {
        return Err(broken(
            "its name is not the view hash as the core spells it".to_owned(),
        ));
    }
    existing_view(path, content, hash)
}

/// Checks that `content`, what the file at `path` holds, is the view `hash`
/// names.
fn existing_view(path: &Path, content: &[u8], hash: ViewHash) -> Result<(), StoreError> {
    let broken = |message: String| StoreError::BrokenView {
        path: path.to_owned(),
        message,
    };
    let stored: StoredView = serde_json::from_slice(content)
        .map_err(|error| broken(format!("it is not a stored local view: {error}")))?;
    let found = stored
        .view_hash()
        .map_err(|error| broken(format!("it is not a stored local view: {error}")))?;
    if found == hash {
        Ok(())
    } else {
        Err(broken(format!("its content hashes to {found}")))
    }
}

/// Reads the stored view `hash` names, or `None` when none is stored. The
/// view returned is one whose content hashes to `hash`.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the file is there and cannot be read,
/// [`StoreError::MalformedView`] when it does not hold a stored view, and
/// [`StoreError::BrokenView`] when the view it holds does not hash to its
/// name.
pub fn load_view(records_dir: &Path, hash: ViewHash) -> Result<Option<StoredView>, StoreError> {
    load_view_with(records_dir, hash, &DiskText)
}

/// As [`load_view`], read through `reader`.
///
/// # Errors
///
/// As [`load_view`].
pub fn load_view_with(
    records_dir: &Path,
    hash: ViewHash,
    reader: &dyn ReadText,
) -> Result<Option<StoredView>, StoreError> {
    let path = view_file(records_dir, hash);
    let view = match reader.read_text(&path) {
        Ok(text) => parse_view(&path, &text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(StoreError::Read { path, source }),
    };
    // A view is what its name says only while its content hashes to the
    // name: one stored under another hash is not the text that was judged,
    // and is not handed out as if it were.
    let broken = |message: String| StoreError::BrokenView {
        path: path.clone(),
        message,
    };
    match view.view_hash() {
        Ok(found) if found == hash => Ok(Some(view)),
        Ok(found) => Err(broken(format!("its content hashes to {found}"))),
        Err(error) => Err(broken(format!("it is not a stored local view: {error}"))),
    }
}

fn parse_view(path: &Path, text: &str) -> Result<StoredView, StoreError> {
    serde_json::from_str(text).map_err(|error| StoreError::MalformedView {
        path: path.to_owned(),
        message: error.to_string(),
    })
}

/// What `inka check` says about the record store of the project at
/// `project_dir`, of `format`, without reading any record.
///
/// A stored view whose content does not hash to its name, or that is not a
/// stored view at all, is an error naming the file; in a project of format
/// 3, so is a stored version of the policy whose text does not hash to its
/// name. For one that does with LF line endings, `HEAD` is read, to say
/// whether `inka fmt` repairs it.
#[must_use]
pub fn check(project_dir: &Path, format: Format) -> Diagnostics {
    let mut diagnostics = Diagnostics::new();
    let records_dir = store_dir(project_dir, format);
    let views = match files_with_extension(&records_dir.join(VIEWS_DIR), "json", &DiskText) {
        Ok(views) => views,
        Err(error) => {
            diagnostics
                .errors
                .push(Error::unanchored(error.to_string()));
            return diagnostics;
        }
    };
    for path in views {
        if let Err(message) = check_view(&path) {
            diagnostics
                .errors
                .push(Error::unanchored(format!("{}: {message}", path.display())));
        }
    }
    if format == Format::V3 {
        let versions = match files_with_extension(
            &records_dir.join(POLICIES_DIR),
            POLICY_EXTENSION,
            &DiskText,
        ) {
            Ok(versions) => versions,
            Err(error) => {
                diagnostics
                    .errors
                    .push(Error::unanchored(error.to_string()));
                return diagnostics;
            }
        };
        // Read from the history when a version has CRLF, and once.
        let committed = std::cell::OnceCell::new();
        let committed_with_crlf = |path: &Path| {
            committed
                .get_or_init(|| committed_with_crlf(project_dir, &DiskText))
                .contains(&DiskText.real_path(path).unwrap_or_else(|_| path.to_owned()))
        };
        for path in versions {
            if let Err(message) = check_version(&path, &committed_with_crlf) {
                diagnostics
                    .errors
                    .push(Error::unanchored(format!("{}: {message}", path.display())));
            }
        }
    }
    diagnostics
}

/// Recomputes the hash of one stored version of the policy and holds it
/// against its name.
///
/// A version that is its name once each carriage return before a line feed
/// is taken away was not edited: git's conversion of line endings wrote it
/// so on checkout. It is reported as that, with what brings the LF back and
/// what keeps git from converting it again.
///
/// `committed_with_crlf` says whether `HEAD` holds the file with CRLF, as
/// [`with_crlf`] finds it out. Such a version was committed so, and
/// `inka fmt` leaves it as it is: it is not said to repair it.
fn check_version(path: &Path, committed_with_crlf: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    let text = DiskText
        .read_text(path)
        .map_err(|error| format!("cannot be read: {error}"))?;
    let named = |hash: ViewHash| version_file(Path::new(""), hash).file_name() == path.file_name();
    let hash = canonical::version_hash(&text);
    if named(hash) {
        return Ok(());
    }
    let with_lf = String::from_utf8(without_carriage_returns(text.as_bytes()));
    if with_lf.is_ok_and(|with_lf| named(canonical::version_hash(&with_lf))) {
        if committed_with_crlf(path) {
            return Err(
                "the stored version of the policy has CRLF line endings and matches its name \
                 with LF: nothing else of it was edited; HEAD holds it with CRLF line endings \
                 too, so it was committed with them, and `inka fmt`, which leaves a file as \
                 HEAD holds it, does not repair it"
                    .to_owned(),
            );
        }
        return Err(
            "the stored version of the policy has CRLF line endings, which git's line-ending \
             conversion writes, and matches its name with LF: nothing of it was edited; run \
             `inka fmt` to give it LF line endings again, and add `records/policies/** -text` \
             to `.gitattributes` in the project directory, so that git does not convert it again"
                .to_owned(),
        );
    }
    Err(format!(
        "the stored version of the policy does not match its name: its text hashes to \
         {hash}; a stored version is never edited"
    ))
}

/// Recomputes the hash of one stored view and holds it against its name.
fn check_view(path: &Path) -> Result<(), String> {
    let text = DiskText
        .read_text(path)
        .map_err(|error| format!("cannot be read: {error}"))?;
    let view: StoredView = serde_json::from_str(&text)
        .map_err(|error| format!("is not a stored local view: {error}"))?;
    if view.tags.is_none() {
        // A view of the hash v2: no record v3 names it.
        return Err(crate::manifest::VIEW_V2_MOVED.to_owned());
    }
    let hash = view
        .view_hash()
        .map_err(|error| format!("is not a stored local view: {error}"))?;
    if view_file(Path::new(""), hash).file_name() == path.file_name() {
        Ok(())
    } else {
        Err(format!(
            "the stored local view does not match its name: its content hashes to {hash}; a \
             stored view is never edited"
        ))
    }
}

/// A reason the record store could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("failed to read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    /// Nothing of the write remains.
    #[error("failed to write {}: {source}; nothing was written", path.display())]
    Write { path: PathBuf, source: io::Error },
    /// The write failed, and not everything written before the failure
    /// was put back: the files of `left` hold what it gave them, which was
    /// read and compared; those of `changed` hold what something else gave
    /// them after it did; those of `unread` could not be read, and what
    /// they hold is not known.
    #[error(
        "failed to write {}: {source}; {}",
        path.display(),
        crate::storage::not_put_back(left, changed, unread)
    )]
    WriteLeft {
        path: PathBuf,
        source: io::Error,
        left: Vec<PathBuf>,
        changed: Vec<PathBuf>,
        unread: Vec<PathBuf>,
    },
    /// A file handed over to be written beside the records is one of the
    /// record store, which the records alone write. Nothing was written.
    #[error(
        "{} is a file of the record store, which only the records write; nothing was written",
        path.display()
    )]
    InTheStore { path: PathBuf },
    /// What the record was computed from is no longer what the storage
    /// holds. Nothing was written.
    #[error(
        "{} changed after it was read; nothing was recorded", path.display()
    )]
    Changed { path: PathBuf },
    /// Another writer kept the storage locked. Nothing was written.
    #[error(
        "another inka process has kept {} locked; nothing was recorded",
        path.display()
    )]
    Locked { path: PathBuf },
    #[error("{}:{line}: malformed record: {message}", path.display())]
    MalformedLine {
        path: PathBuf,
        line: usize,
        message: String,
    },
    /// A signed record whose signature does not verify under the issuer
    /// keys trusted: as loud as a malformed line.
    #[error("{}:{line}: the signature of the record does not verify: {reason}", path.display())]
    Unverified {
        path: PathBuf,
        line: usize,
        reason: SignatureError,
    },
    #[error("{}: not a stored local view: {message}", path.display())]
    MalformedView { path: PathBuf, message: String },
    /// The file under the name of a view to store does not hold that view.
    /// It is left as it is: a stored view is never rewritten.
    #[error(
        "{}: the stored local view does not match its name: {message}; nothing was recorded, \
         and a stored view is never rewritten",
        path.display()
    )]
    BrokenView { path: PathBuf, message: String },
    /// A view handed over to be stored is not the one its hash names: it
    /// does not hash to it, or is no local view at all. Nothing was written.
    #[error(
        "{}: the local view to store there does not hash to that name: {message}; nothing \
         was recorded",
        path.display()
    )]
    MismatchedView { path: PathBuf, message: String },
    /// The file under the name of a version of the policy to store does
    /// not hold that version. It is left as it is: a stored version is
    /// never rewritten.
    #[error(
        "{}: the stored version of the policy does not match its name: {message}; nothing was \
         recorded, and a stored version is never rewritten",
        path.display()
    )]
    BrokenVersion { path: PathBuf, message: String },
    /// A version handed over to be stored does not hash to its name.
    /// Nothing was written.
    #[error(
        "{}: the version of the policy to store there does not hash to that name: {message}; \
         nothing was recorded",
        path.display()
    )]
    MismatchedVersion { path: PathBuf, message: String },
    #[error(
        "{}:{line}: record names reviewer `{found}` but the file belongs to `{expected}`",
        path.display()
    )]
    ApproverMismatch {
        path: PathBuf,
        line: usize,
        found: String,
        expected: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::storage::InMemory;

    #[test]
    fn the_record_files_and_the_views_with_crlf_are_given_with_lf_and_nothing_else() {
        // Arrange: record files and views with CRLF, one without, and files
        // beside them that the check against the history does not cover.
        let storage = InMemory::new();
        let put = |path: &str, content: &str| storage.put(format!("project/{path}"), content);
        put("records/alice.jsonl", "one\r\ntwo\r\r\nthree\r");
        put("records/bob.jsonl", "one\ntwo\n");
        put("records/views/ab.json", "{\r\n  \"a\": 1\r\n}\r\n");
        put("records/views/old/cd.json", "{\r\n}\r\n");
        put("records/notes.txt", "notes\r\n");
        put("records/drafts/carol.jsonl", "one\r\n");
        put("approvals/dave.jsonl", "one\r\n");

        // Act
        let found = with_crlf(Path::new("project"), Format::V2, &storage).expect("it reads");

        // Assert: a carriage return that no line feed follows is kept.
        let found: Vec<(String, String)> = found
            .into_iter()
            .map(|file| {
                (
                    file.path.to_string_lossy().replace('\\', "/"),
                    String::from_utf8(file.with_lf).expect("UTF-8"),
                )
            })
            .collect();
        let expected = [
            ("project/records/alice.jsonl", "one\ntwo\r\nthree\r"),
            ("project/records/views/ab.json", "{\n  \"a\": 1\n}\n"),
            ("project/records/views/old/cd.json", "{\n}\n"),
        ];
        assert_eq!(
            found,
            expected.map(|(path, content)| (path.to_owned(), content.to_owned()))
        );
    }

    /// The paths [`with_crlf`] gives for the project in `storage`, of
    /// `format`, each with the content it gives back.
    fn given(storage: &InMemory, format: Format) -> Vec<(String, String)> {
        with_crlf(Path::new("project"), format, storage)
            .expect("it reads")
            .into_iter()
            .map(|file| {
                (
                    file.path.to_string_lossy().replace('\\', "/"),
                    String::from_utf8(file.with_lf).expect("UTF-8"),
                )
            })
            .collect()
    }

    #[test]
    fn the_stored_versions_with_crlf_are_given_with_lf_in_a_project_of_format_3_alone() {
        // Arrange: a record file and stored versions of the policy with
        // CRLF, and one version without.
        let storage = InMemory::new();
        let put = |path: &str, content: &str| storage.put(format!("project/{path}"), content);
        put("records/alice.jsonl", "one\r\n");
        put(
            "records/policies/ab.inkapolicy",
            "role chief { iwata }\r\n\r\ncurrent pdr\r\n",
        );
        put("records/policies/old/cd.inkapolicy", "phases { pdr }\r\n");
        put("records/policies/ef.inkapolicy", "current cdr\n");

        // Act
        let of_format_3 = given(&storage, Format::V3);
        let of_format_2 = given(&storage, Format::V2);

        // Assert: format 2 has no stored versions, and looks at none.
        let record_file = ("project/records/alice.jsonl", "one\n");
        let versions = [
            (
                "project/records/policies/ab.inkapolicy",
                "role chief { iwata }\n\ncurrent pdr\n",
            ),
            (
                "project/records/policies/old/cd.inkapolicy",
                "phases { pdr }\n",
            ),
        ];
        let owned = |(path, content): (&str, &str)| (path.to_owned(), content.to_owned());
        assert_eq!(
            of_format_3,
            [record_file, versions[0], versions[1]].map(owned)
        );
        assert_eq!(of_format_2, [record_file].map(owned));
    }

    #[test]
    fn a_stored_version_head_holds_with_crlf_is_left_as_it_is() {
        // Arrange: two stored versions with CRLF in the working tree; HEAD
        // holds one of them with CRLF and the other with LF.
        let storage = InMemory::new();
        let committed = "project/records/policies/ab.inkapolicy";
        let converted = "project/records/policies/cd.inkapolicy";
        storage.put(committed, "current pdr\r\n");
        storage.put(converted, "current cdr\r\n");
        storage.set_history(Ok(crate::storage::Committed {
            head: [
                (PathBuf::from(committed), b"current pdr\r\n".to_vec()),
                (PathBuf::from(converted), b"current cdr\n".to_vec()),
            ]
            .into(),
            ..crate::storage::Committed::default()
        }));

        // Act
        let found = given(&storage, Format::V3);

        // Assert
        assert_eq!(found, [(converted.to_owned(), "current cdr\n".to_owned())]);
    }

    #[test]
    fn a_file_head_holds_with_crlf_is_left_as_it_is_and_the_others_are_not() {
        // Arrange: HEAD holds the records of bob and a view with CRLF, and
        // those of alice with LF; the working tree has all three with CRLF.
        let storage = InMemory::new();
        let held = [
            ("project/records/alice.jsonl", "one\n"),
            ("project/records/bob.jsonl", "one\r\n"),
            ("project/records/views/ab.json", "{\r\n}\r\n"),
        ];
        for (path, _) in held {
            storage.put(path, "one\r\n");
        }
        storage.put("project/records/views/ab.json", "{\r\n}\r\n");
        storage.set_history(Ok(crate::storage::Committed {
            head: held
                .iter()
                .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
                .collect(),
            ..crate::storage::Committed::default()
        }));

        // Act
        let found = with_crlf(Path::new("project"), Format::V2, &storage).expect("it reads");

        // Assert
        let paths: Vec<String> = found
            .iter()
            .map(|file| file.path.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(paths, ["project/records/alice.jsonl"]);
    }
}

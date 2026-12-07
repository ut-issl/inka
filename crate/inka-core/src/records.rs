//! The record store of a project, in whichever format the project is of.
//!
//! A project of format 1 keeps v1 records under `approvals/`; that store is
//! [`crate::approvals`], unchanged, and this module only names it. A project
//! of format 2 keeps v2 records under `records/` — one `<name>.jsonl` per
//! approver, append-only — and, beside them, the local view each record
//! refers to, under `records/views/`.
//!
//! Loading is as loud as it is for v1: a line that is not a well-formed v2
//! record fails with the file and the line, never a skip. A v1 line is such a
//! line, refused by its version. Two lines with the same identifier are one
//! record, and are read as one.
//!
//! # What counts, for now
//!
//! Evaluation and the review queue still judge by the rule they had for v1
//! records: an approval counts while its hash is current, and a decline on
//! the current hash is a veto. [`load`] therefore answers for a project of
//! format 2 with its records as that rule reads them — an accept or a
//! resolved as an approval, a hold as a decline — and, apart, the records the
//! rule has no reading for: an abstain and a release. Nothing is dropped
//! without being named. How approvals are matched, how long a hold stays in
//! force and what a release ends are not decided here.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use crate::approvals::{self, APPROVALS_DIR, StoreError};
use crate::hash::{StoredView, ViewHash};
use crate::manifest::Format;
use crate::record::v2::{self, Label, RecordId};
use crate::record::{Record as RecordV1, RecordFields as FieldsV1};
use crate::source::{Diagnostics, Error, Warning};
use crate::storage::{DiskText, ReadText};

/// The directory v2 records live under, relative to the project root.
pub const RECORDS_DIR: &str = "records";

/// The directory the stored local views live under, inside the records
/// directory.
pub const VIEWS_DIR: &str = "views";

/// The name of the directory a project of `format` keeps its records in.
#[must_use]
pub const fn store_name(format: Format) -> &'static str {
    match format {
        Format::V1 => APPROVALS_DIR,
        Format::V2 => RECORDS_DIR,
    }
}

/// The directory the project at `project_dir`, of `format`, keeps its
/// records in.
#[must_use]
pub fn store_dir(project_dir: &Path, format: Format) -> PathBuf {
    project_dir.join(store_name(format))
}

/// The records of a store, as the counting rule of this stage reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// What evaluation and the review queue judge by. For a project of
    /// format 1, its records. For one of format 2, each accept or resolved as
    /// an approval and each hold as a decline, in stored order.
    pub counted: Vec<RecordV1>,
    /// The v2 records the rule has no reading for: every abstain and every
    /// release, in stored order. Always empty for a project of format 1.
    pub uncounted: Vec<v2::Record>,
}

/// Loads the records in `store`, the record directory of a project of
/// `format`, from the working tree.
///
/// # Errors
///
/// As [`load_with`].
pub fn load(store: &Path, format: Format) -> Result<Loaded, StoreError> {
    load_with(store, format, &DiskText)
}

/// Loads the records in `store`, the record directory of a project of
/// `format`, read through `reader`.
///
/// # Errors
///
/// Returns the [`StoreError`] reading the store reports: see
/// [`approvals::load_dir_with`] for format 1 and [`load_dir`] for format 2.
pub fn load_with(
    store: &Path,
    format: Format,
    reader: &dyn ReadText,
) -> Result<Loaded, StoreError> {
    match format {
        Format::V1 => Ok(Loaded {
            counted: approvals::load_dir_with(store, reader)?,
            uncounted: Vec::new(),
        }),
        Format::V2 => {
            let mut loaded = Loaded::default();
            for record in load_dir(store)? {
                match as_counted(&record) {
                    Some(counted) => loaded.counted.push(counted),
                    None => loaded.uncounted.push(record),
                }
            }
            Ok(loaded)
        }
    }
}

/// A v2 record as the v1 counting rule reads it: an accept or a resolved as
/// an approval, a hold as a decline; `None` for an abstain and a release,
/// which that rule has no reading for.
///
/// The result is never written anywhere. Its key id is the record's, or the
/// approver's name for an unsigned record, as a v1 record written without
/// one has it.
///
/// # Panics
///
/// Never in practice: every invariant of a v1 record this builds is one the
/// v2 record already holds.
#[must_use]
pub fn as_counted(record: &v2::Record) -> Option<RecordV1> {
    let fields = FieldsV1 {
        target: record.target().clone(),
        view_hash: record.view_hash(),
        approver: record.approver().to_owned(),
        key_id: record.signature().map_or_else(
            || record.approver().to_owned(),
            |signature| signature.key_id,
        ),
        timestamp: record.timestamp().clone(),
        phase: record.phase().to_owned(),
        until: record.until().map(str::to_owned),
        policy_hash: record.policy_hash().map(str::to_owned),
    };
    let comment = record.comment().map(str::to_owned);
    // The approver's name is one a v2 record takes, which may be more than
    // a v1 record does: an email address.
    let label = match record.label() {
        Label::Accept | Label::Resolved => crate::record::Label::Approve,
        Label::Hold => crate::record::Label::Decline,
        Label::Abstain | Label::Release => return None,
    };
    let counted = RecordV1::of_a_v2_judgement(label, comment, fields);
    Some(counted.expect("a valid v2 record reads as a valid v1 one"))
}

/// Appends one v2 record to its approver's file under `records_dir`,
/// creating directory and file as needed. Nothing existing is rewritten.
///
/// An approver has one file, whatever the case their name is entered in
/// (see [`v2::same_name`]): the record goes to the file that already has
/// their name as its stem, the case of letters apart, and only when there is
/// none is `<name as entered>.jsonl` created. The record itself keeps the
/// name as entered.
///
/// inka itself never makes a second file for an approver. Should two be
/// there all the same — which only a file system that tells case apart
/// allows, and only when something else put them there — the record goes
/// to the last of them in the order [`load_dir`] reads them, so that it is
/// the last record read for its approver, as a record just written must be.
///
/// That is said of a record that is new to the store. A record whose
/// identifier is already in it is the same record, and is not moved by
/// being written again: its line is appended like any other — it may differ
/// from the first in its signature and certificate, which the identifier
/// does not cover — and the reader keeps the record once, where it first
/// stood.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the directory cannot be listed, and
/// [`StoreError::Write`] when the directory or file cannot be created,
/// locked, inspected, or written.
///
/// # Panics
///
/// Panics if the record fails to serialize to JSON, which a validated record
/// cannot do.
pub fn append(records_dir: &Path, record: &v2::Record) -> Result<(), StoreError> {
    let line = serde_json::to_string(record).expect("a record serializes to JSON");
    let owner = file_owner(records_dir, record.approver())?;
    approvals::append_line(records_dir, &owner, line)
}

/// The stem of the file under `store`, the record directory of a project of
/// `format`, that a record of `approver` written now goes in: what follows
/// `<store>/` and precedes `.jsonl`. Under format 1 that is the approver's
/// name. Under format 2 it is the name as the approver's file has it, which
/// may differ from `approver` in the case of its letters (see [`append`]).
/// A store that cannot be listed gives the name as entered: this is for
/// saying where a record went or will go, and the write itself reports what
/// is wrong with the store.
#[must_use]
pub fn file_stem(store: &Path, format: Format, approver: &str) -> String {
    match format {
        Format::V1 => approver.to_owned(),
        Format::V2 => file_owner(store, approver).unwrap_or_else(|_| approver.to_owned()),
    }
}

/// The stem of the file the records of `approver` go in: that of the last
/// record file, in the order they are read, whose stem is the approver's
/// name; the name as it is given when there is none. The last, so that what
/// is appended is read after every record the approver already has.
///
/// Nothing is held between this choice and the append that follows it: the
/// lock [`approvals::append_line`] takes is on the file, once chosen. So
/// when no file is there yet, two processes that write an approver's first
/// record at the same time under two spellings each find none and each
/// make their own, and on a file system that tells case apart the approver
/// then has two — which are read as one approver's, in the byte order of
/// their names, so the later of the two records may be read first. That
/// window is not closed here, on purpose: it is closed by the lock of the
/// project that the storage interface holds across a read and the write
/// that follows from it, under which [`append`] as a whole — this choice
/// and the append — is to run.
fn file_owner(records_dir: &Path, approver: &str) -> Result<String, StoreError> {
    let existing = files_with_extension(records_dir, "jsonl")?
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
/// second, and [`append`] writes to the one read last, so a record written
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
/// without `re` — and [`StoreError::ApproverMismatch`] when a record names an
/// approver other than the one whose file it sits in.
pub fn load_dir(records_dir: &Path) -> Result<Vec<v2::Record>, StoreError> {
    let mut seen: HashSet<RecordId> = HashSet::new();
    let mut records = Vec::new();
    for file in files_with_extension(records_dir, "jsonl")? {
        for record in load_file(&file)? {
            if seen.insert(record.id()) {
                records.push(record);
            }
        }
    }
    Ok(records)
}

/// Loads every line of one approver's file, in stored order, duplicates
/// included.
fn load_file(path: &Path) -> Result<Vec<v2::Record>, StoreError> {
    let read_error = |source| StoreError::Read {
        path: path.to_owned(),
        source,
    };
    let file = File::open(path).map_err(read_error)?;
    let owner = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();

    BufReader::new(file)
        .split(b'\n')
        .enumerate()
        .map(|(index, bytes)| {
            let line_number = index + 1;
            let malformed = |message: String| StoreError::MalformedLine {
                path: path.to_owned(),
                line: line_number,
                message,
            };
            let bytes = bytes.map_err(read_error)?;
            let line = std::str::from_utf8(&bytes).map_err(|error| malformed(error.to_string()))?;
            if line.trim().is_empty() {
                return Err(malformed(
                    "blank line; a records file is one record per line".to_owned(),
                ));
            }
            let record =
                v2::Record::from_line(line).map_err(|error| malformed(error.to_string()))?;
            // The file is the approver's whatever the case either is in.
            if !v2::same_name(record.approver(), &owner) {
                return Err(StoreError::ApproverMismatch {
                    path: path.to_owned(),
                    line: line_number,
                    found: record.approver().to_owned(),
                    expected: owner.clone(),
                });
            }
            Ok(record)
        })
        .collect()
}

/// The files directly under `directory` with `extension`, in sorted path
/// order; none when the directory is not there.
fn files_with_extension(directory: &Path, extension: &str) -> Result<Vec<PathBuf>, StoreError> {
    let read_error = |source| StoreError::Read {
        path: directory.to_owned(),
        source,
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(read_error(source)),
    };
    let mut files: Vec<PathBuf> = entries
        .map(|entry| entry.map(|entry| entry.path()).map_err(read_error))
        .collect::<Result<_, _>>()?;
    files.retain(|path| path.is_file() && path.extension().is_some_and(|ext| ext == extension));
    files.sort();
    Ok(files)
}

/// The file the stored view with `hash` belongs in.
fn view_file(records_dir: &Path, hash: ViewHash) -> PathBuf {
    // The hash as it is written everywhere, without the name of the
    // algorithm in front.
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().unwrap_or(&spelled);
    records_dir.join(VIEWS_DIR).join(format!("{hex}.json"))
}

/// Stores the local view `hash` names under `records_dir`, unless it is
/// stored already, so the directory only ever gains files.
///
/// The view is written to a file of another name beside its place and given
/// its name only once it is whole, without taking the place of a file that
/// is there: a write that fails leaves nothing under the view's name, and
/// trying again stores it. A file that is already under that name is read
/// and held against the name. When it recomputes to it, it is this view, and
/// nothing is written. When it does not, it is left as it is and that is an
/// error: a stored view is never rewritten, and a caller that is about to
/// record a judgement on the view must not go on.
///
/// # Errors
///
/// Returns [`StoreError::Write`] when the directory or the file cannot be
/// created or written, and [`StoreError::BrokenView`] when the file under
/// the view's name does not hold that view.
///
/// # Panics
///
/// Panics if the view fails to serialize to JSON, which it cannot do.
pub fn store_view(records_dir: &Path, hash: ViewHash, view: &StoredView) -> Result<(), StoreError> {
    let path = view_file(records_dir, hash);
    let write_error = |path: &Path| {
        let path = path.to_owned();
        move |source| StoreError::Write { path, source }
    };
    let directory = records_dir.join(VIEWS_DIR);
    fs::create_dir_all(&directory).map_err(write_error(&directory))?;

    let mut text = serde_json::to_string_pretty(view).expect("a stored view serializes to JSON");
    text.push('\n');
    match publish_new(&path, text.as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => existing_view(&path, hash),
        Err(source) => Err(write_error(&path)(source)),
    }
}

/// Checks that the file already at `path` holds the view `hash` names.
fn existing_view(path: &Path, hash: ViewHash) -> Result<(), StoreError> {
    let broken = |message: String| StoreError::BrokenView {
        path: path.to_owned(),
        message,
    };
    let text = fs::read_to_string(path).map_err(|source| StoreError::Read {
        path: path.to_owned(),
        source,
    })?;
    let stored: StoredView = serde_json::from_str(&text)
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

/// Counts the files staged by this process, so no two share a name.
static STAGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many names are tried for a staging file before giving up.
const STAGING_ATTEMPTS: usize = 16;

/// Creates the file `path` with `bytes` as its whole content, or fails with
/// [`io::ErrorKind::AlreadyExists`] and changes nothing when a file is there.
///
/// The bytes are written to a staging file in the same directory, whose name
/// starts with `.` and does not end in the extension of `path`, so nothing
/// that lists the directory takes it for one of its files. See
/// [`publish_staged`] for the rest.
fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("a file to publish has a name"))?
        .to_string_lossy();
    let process = std::process::id();
    let candidates = std::iter::repeat_with(|| {
        path.with_file_name(format!(
            ".{name}.staged-{process}-{}",
            STAGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    })
    .take(STAGING_ATTEMPTS);
    publish_staged(path, bytes, candidates)
}

/// Publishes `bytes` under `path` through a staging file of the first of
/// `candidates` that is free.
///
/// The staging file is given the name `path` by a hard link, which unlike a
/// rename never takes the place of an existing file, and is then removed, as
/// it is when anything fails. A file is therefore under `path` only when it
/// is whole. Only the staging file this call created is removed: a candidate
/// that is taken is another writer's, or was left by one, and is not touched.
///
/// An error of the kind [`io::ErrorKind::AlreadyExists`] is about `path`
/// alone. Finding every candidate taken is an error of another kind.
fn publish_staged(
    path: &Path,
    bytes: &[u8],
    candidates: impl IntoIterator<Item = PathBuf>,
) -> io::Result<()> {
    let (staged, mut file) = create_staging(candidates)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::hard_link(&staged, path));
    drop(file);
    // Whatever happened, the staging file has served: the bytes are under
    // `path` by the link, or they are not published.
    let removed = fs::remove_file(&staged);
    written.and(removed)
}

/// Creates the staging file under the first of `candidates` no file has, and
/// returns it with its path. A name that is taken is passed over, unread and
/// unchanged.
fn create_staging(candidates: impl IntoIterator<Item = PathBuf>) -> io::Result<(PathBuf, File)> {
    for candidate in candidates {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    // Not `AlreadyExists`: that kind says the published file is there.
    Err(io::Error::other(
        "every name tried for a staging file is taken",
    ))
}

/// Reads the stored view `hash` names, or `None` when none is stored.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the file is there and cannot be read,
/// and [`StoreError::MalformedView`] when it does not hold a stored view.
pub fn load_view(records_dir: &Path, hash: ViewHash) -> Result<Option<StoredView>, StoreError> {
    let path = view_file(records_dir, hash);
    match fs::read_to_string(&path) {
        Ok(text) => parse_view(&path, &text).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(StoreError::Read { path, source }),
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
/// For a project of format 2:
///
/// - an `approvals/` directory is a warning naming `records/`: nothing reads
///   it under this format;
/// - a stored view whose content does not hash to its name, or that is not a
///   stored view at all, is an error naming the file.
///
/// A project of format 1 has nothing to report here.
#[must_use]
pub fn check(project_dir: &Path, format: Format) -> Diagnostics {
    let mut diagnostics = Diagnostics::new();
    if format != Format::V2 {
        return diagnostics;
    }
    diagnostics
        .warnings
        .extend(leftover_approvals(project_dir, format));
    let records_dir = store_dir(project_dir, format);
    let views = match files_with_extension(&records_dir.join(VIEWS_DIR), "json") {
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
    diagnostics
}

/// The warning for a project of format 2 that still has an `approvals/`
/// directory, which this format does not read.
#[must_use]
pub fn leftover_approvals(project_dir: &Path, format: Format) -> Option<Warning> {
    (format == Format::V2 && project_dir.join(APPROVALS_DIR).is_dir()).then(|| {
        Warning::unanchored(format!(
            "`{APPROVALS_DIR}/` is not read in a project of format 2: its records live under \
             `{RECORDS_DIR}/`, and are v2 records, which v1 records are not converted to"
        ))
    })
}

/// Recomputes the hash of one stored view and holds it against its name.
fn check_view(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|error| format!("cannot be read: {error}"))?;
    let view: StoredView = serde_json::from_str(&text)
        .map_err(|error| format!("is not a stored local view: {error}"))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The files of `dir` by name, with their content.
    fn files(dir: &Path) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = fs::read_dir(dir)
            .expect("lists")
            .map(|entry| {
                let entry = entry.expect("an entry");
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read_to_string(entry.path()).expect("reads"),
                )
            })
            .collect();
        found.sort();
        found
    }

    fn pair(name: &str, content: &str) -> (String, String) {
        (name.to_owned(), content.to_owned())
    }

    #[test]
    fn a_staging_name_that_is_taken_is_passed_over_and_its_file_is_left_as_it_is() {
        // Arrange: the first candidate is another writer's staging file.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("view.json");
        let taken = dir.path().join(".view.json.staged-1-0");
        let free = dir.path().join(".view.json.staged-1-1");
        fs::write(&taken, "half of another view").expect("the file writes");

        // Act
        publish_staged(&path, b"whole", [taken, free]).expect("the second name is free");

        // Assert: published through the second, which is gone; the first
        // was neither written nor removed.
        assert_eq!(
            files(dir.path()),
            [
                pair(".view.json.staged-1-0", "half of another view"),
                pair("view.json", "whole"),
            ]
        );
    }

    #[test]
    fn finding_every_staging_name_taken_is_an_error_that_is_not_about_the_published_file() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("view.json");
        let taken = dir.path().join(".view.json.staged-1-0");
        fs::write(&taken, "another writer's").expect("the file writes");

        let error =
            publish_staged(&path, b"whole", [taken]).expect_err("no name is left to stage under");

        // `AlreadyExists` would be read as "the view is stored already".
        assert_ne!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert_eq!(
            files(dir.path()),
            [pair(".view.json.staged-1-0", "another writer's")]
        );
    }

    #[test]
    fn a_published_file_that_is_there_is_not_replaced_and_the_staging_file_is_removed() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("view.json");
        fs::write(&path, "there first").expect("the file writes");

        let error = publish_new(&path, b"whole").expect_err("the name is taken");

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert_eq!(files(dir.path()), [pair("view.json", "there first")]);
    }
}

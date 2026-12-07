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
/// # Errors
///
/// Returns [`StoreError::Write`] when the directory or file cannot be
/// created, locked, inspected, or written.
///
/// # Panics
///
/// Panics if the record fails to serialize to JSON, which a validated record
/// cannot do.
pub fn append(records_dir: &Path, record: &v2::Record) -> Result<(), StoreError> {
    let line = serde_json::to_string(record).expect("a record serializes to JSON");
    approvals::append_line(records_dir, record.approver(), line)
}

/// Loads every v2 record under a records directory, file by file in sorted
/// path order, each record once.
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
/// approver other than the file it sits in.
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
            if record.approver() != owner {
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

/// Creates the file `path` with `bytes` as its whole content, or fails with
/// [`io::ErrorKind::AlreadyExists`] and changes nothing when a file is there.
///
/// The bytes are written to a staging file in the same directory, whose name
/// starts with `.` and does not end in the extension of `path`, so nothing
/// that lists the directory takes it for one of its files. The staging file
/// is given the name `path` by a hard link, which unlike a rename never
/// takes the place of an existing file, and is then removed, as it is when
/// anything fails. A file is therefore under `path` only when it is whole.
fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("a file to publish has a name"))?
        .to_string_lossy();
    let staged = path.with_file_name(format!(
        ".{name}.staged-{}-{}",
        std::process::id(),
        STAGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::hard_link(&staged, path));
    // Whatever happened, the staging file has served: the view is under its
    // name by the link, or it is not stored.
    let removed = fs::remove_file(&staged);
    written.and(removed.or_else(|error| {
        // A staging file that could not even be created is not there.
        if error.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    }))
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

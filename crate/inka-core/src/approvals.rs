//! Append-only jsonl storage for approval records, read and written through
//! the storage interface ([`crate::storage`]).
//!
//! One file per approver — `approvals/<name>.jsonl`, where `<name>` is the
//! approver the records inside name — and one record per line. Append-only is
//! the storage-side shape of accountability: a judgement, once written, is
//! never edited in place; a change of mind is a new record.
//!
//! Loading is loud on purpose. A line that does not parse, carries a field
//! this version does not know, breaks a record invariant, or names an approver
//! other than its file fails with the file and line number, never a skip: a
//! silently dropped record would change what the argument appears to have
//! agreed without anyone noticing. The one quiet case is a missing
//! `approvals/` directory, which is how a project that has recorded nothing
//! yet looks.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::record::Record;
use crate::storage::{DiskText, EntryKind, FileWrite, ReadText, Storage, WriteError};

/// The directory approval records live under, relative to the project root.
pub const APPROVALS_DIR: &str = "approvals";

/// The file an approver's records belong in.
///
/// Private on purpose: the only route to a path is through a validated
/// [`Record`], whose approver is held to a filename-safe allow-list, so no
/// raw caller string can ever reach this join and traverse out of the
/// approvals directory.
fn record_file(approvals_dir: &Path, approver: &str) -> PathBuf {
    approvals_dir.join(format!("{approver}.jsonl"))
}

/// Appends one record to its approver's file through `storage`, creating
/// directory and file as needed.
/// A missing final newline is appended before the new record.
///
/// The write is conditional on everything read through `storage` so far, to
/// which this adds the listing of the approvals directory and the content of
/// the approver's file. If any of it has changed by the time of the write —
/// another record appended to the file, an approver's file added — nothing
/// is written.
///
/// Appends run one at a time within a process. A storage keeps one state
/// for everything read through it, so two appends through the same storage
/// at once could each take the other's write for part of what it had read,
/// and the later one would replace the file without the earlier record.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the approvals directory cannot be
/// listed or the approver's file cannot be read,
/// [`StoreError::Changed`] when what was read has changed since,
/// [`StoreError::Locked`] when another writer keeps the storage locked, and
/// [`StoreError::Write`] when the directory or file cannot be created or
/// written.
///
/// # Panics
///
/// Panics if the record fails to serialize to JSON, which a validated record
/// cannot do.
pub fn append<S: Storage>(
    storage: &S,
    approvals_dir: &Path,
    record: &Record,
) -> Result<(), StoreError> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    // Held from the read to the write. Nothing under it can leave the lock
    // in a state that matters, so a poisoned one is taken all the same.
    let _one_at_a_time = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);

    let path = record_file(approvals_dir, record.approver());
    // Listed for the state alone: the write must not survive a file added to
    // or removed from the directory. A directory that is not there yet is
    // part of the state as well; one that cannot be listed is not, so the
    // write could not be conditional on it and does not happen.
    match storage.list(approvals_dir) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(StoreError::Read {
                path: approvals_dir.to_owned(),
                source,
            });
        }
    }
    let mut content = match storage.read(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(source) => return Err(StoreError::Read { path, source }),
    };
    if content.last().is_some_and(|&last| last != b'\n') {
        content.push(b'\n');
    }
    serde_json::to_writer(&mut content, record).expect("a record serializes to JSON");
    content.push(b'\n');

    let write = FileWrite {
        path: &path,
        content: &content,
    };
    storage
        .write(&storage.state(), &[write])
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

/// Loads every record in one approver's file on disk, in stored order.
///
/// # Errors
///
/// As [`load_file_with`].
pub fn load_file(path: &Path) -> Result<Vec<Record>, StoreError> {
    load_file_with(path, &DiskText)
}

/// Loads every record in one approver's file, read through `reader`, in
/// stored order.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the file cannot be read,
/// [`StoreError::MalformedLine`] when a line is not a well-formed v1 record —
/// including blank lines and unknown fields — and
/// [`StoreError::ApproverMismatch`] when a record names an approver other
/// than the file it sits in.
pub fn load_file_with(path: &Path, reader: &dyn ReadText) -> Result<Vec<Record>, StoreError> {
    let content = reader.read(path).map_err(|source| StoreError::Read {
        path: path.to_owned(),
        source,
    })?;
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
        .unwrap_or(&content)
        .split(|&byte| byte == b'\n')
        .enumerate()
        .map(|(index, bytes)| {
            let line = std::str::from_utf8(bytes).map_err(|error| StoreError::MalformedLine {
                path: path.to_owned(),
                line: index + 1,
                message: error.to_string(),
            })?;
            parse_line(path, index + 1, line, &owner)
        })
        .collect()
}

/// Loads every record under an approvals directory on disk, file by file in
/// sorted path order.
///
/// # Errors
///
/// As [`load_dir_with`].
pub fn load_dir(approvals_dir: &Path) -> Result<Vec<Record>, StoreError> {
    load_dir_with(approvals_dir, &DiskText)
}

/// Loads every record under an approvals directory, read through `reader`,
/// file by file in sorted path order.
///
/// A missing directory is an empty record set — that is what a project that
/// has recorded nothing yet looks like. Only `*.jsonl` entries are read, so a
/// stray README does not break loading.
///
/// # Errors
///
/// Returns [`StoreError::Read`] when the directory or a file in it cannot be
/// read, and everything [`load_file_with`] returns for the files themselves.
pub fn load_dir_with(
    approvals_dir: &Path,
    reader: &dyn ReadText,
) -> Result<Vec<Record>, StoreError> {
    let entries = match reader.list(approvals_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(StoreError::Read {
                path: approvals_dir.to_owned(),
                source,
            });
        }
    };

    let mut files: Vec<PathBuf> = entries
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::File)
        .map(|entry| entry.path)
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();

    let mut records = Vec::new();
    for file in &files {
        records.extend(load_file_with(file, reader)?);
    }
    Ok(records)
}

fn parse_line(
    path: &Path,
    line_number: usize,
    line: &str,
    owner: &str,
) -> Result<Record, StoreError> {
    let malformed = |message: String| StoreError::MalformedLine {
        path: path.to_owned(),
        line: line_number,
        message,
    };

    if line.trim().is_empty() {
        return Err(malformed(
            "blank line; an approvals file is one record per line".to_owned(),
        ));
    }
    let record: Record =
        serde_json::from_str(line).map_err(|error| malformed(error.to_string()))?;
    if record.approver() != owner {
        return Err(StoreError::ApproverMismatch {
            path: path.to_owned(),
            line: line_number,
            found: record.approver().to_owned(),
            expected: owner.to_owned(),
        });
    }
    Ok(record)
}

/// A reason the approvals store could not be read or written.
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
    #[error("{}:{line}: malformed approval record: {message}", path.display())]
    MalformedLine {
        path: PathBuf,
        line: usize,
        message: String,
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
    #[error(
        "{}:{line}: record names approver `{found}` but the file belongs to `{expected}`",
        path.display()
    )]
    ApproverMismatch {
        path: PathBuf,
        line: usize,
        found: String,
        expected: String,
    },
}

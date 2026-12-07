//! The storage interface: how the core reads and writes a project's files,
//! whatever the project is stored in.
//!
//! The interface has two halves. [`ReadText`] is the reading half: the
//! content of a file and the entries of a directory. [`Storage`] adds the one
//! write operation, which is conditional on what was read: it takes the
//! state the core computed from, and writes only if that state still holds.
//! No code in the core touches the file system except through an
//! implementation of these traits.
//!
//! Three implementations live here:
//!
//! - [`DiskText`] reads the working tree and records nothing. It is what the
//!   read-only operations load through, and what an editor's overlay of open
//!   buffers falls back to.
//! - [`WorkingTree`] reads the working tree, remembers what it read, and
//!   writes it. See its documentation for how a write is made atomic and
//!   where that stops.
//! - [`InMemory`] holds the files in memory, for tests.
//!
//! What "the state" is belongs to the implementation ([`Storage::State`]).
//! For the two here it is a [`ReadState`]: the entries of every directory
//! that was listed and the digest of the content of every file that was
//! read. An implementation over a remote branch would use the commit at the
//! tip of the branch instead. An implementation compares bytes and never
//! computes the hash of a view: the core stays the one place that computes.
//!
//! The git history is not read by the core yet. When it is, the operation
//! belongs on [`ReadText`], next to the reads of the files, so that every
//! caller that already holds a reader can reach it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

/// The reading half of the storage interface.
///
/// Paths are the ones the core forms: the project directory joined with the
/// path of the file or directory inside it.
pub trait ReadText {
    /// Reads the full content of the file at `path`.
    ///
    /// # Errors
    ///
    /// Returns an [`std::io::Error`] when the content cannot be produced,
    /// shaped exactly like a filesystem read failure so callers classify the
    /// errors of every implementation identically. A file that does not
    /// exist is [`io::ErrorKind::NotFound`].
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;

    /// Reads the full text of the file at `path`.
    ///
    /// # Errors
    ///
    /// Returns what [`ReadText::read`] returns, and an
    /// [`io::ErrorKind::InvalidData`] error when the content is not UTF-8.
    fn read_text(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| {
            // The message `std::fs::read_to_string` reports.
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            )
        })
    }

    /// Lists the entries directly inside the directory at `dir`, in no
    /// particular order.
    ///
    /// # Errors
    ///
    /// Returns an [`std::io::Error`] when the directory cannot be listed. A
    /// directory that does not exist is [`io::ErrorKind::NotFound`].
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>>;
}

/// One entry of a listed directory.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    /// The listed directory joined with the entry's name.
    pub path: PathBuf,
    /// What the entry is.
    pub kind: EntryKind,
}

/// What a directory entry is, after following symbolic links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    File,
    Directory,
    /// Neither: a broken link, a device, an entry that cannot be inspected.
    Other,
}

/// The whole storage interface: the reads, and the conditional write.
pub trait Storage: ReadText {
    /// What the implementation compares to decide that nothing the core
    /// computed from has changed.
    type State;

    /// The state of everything read through this value so far. After a
    /// successful [`Storage::write`], it includes what that write wrote, so
    /// the same value can write again.
    fn state(&self) -> Self::State;

    /// Replaces the whole content of each of `files`, creating the files and
    /// their directories as needed, if `state` still holds.
    ///
    /// The check and the write are one step: no other write through the same
    /// implementation comes between them. A path that `state` does not cover
    /// is written whatever it holds.
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Changed`] when the storage no longer matches
    /// `state`; nothing is written then. Returns the other variants when the
    /// storage cannot be locked, checked or written.
    fn write(&self, state: &Self::State, files: &[FileWrite<'_>]) -> Result<(), WriteError>;
}

/// One file to write: its path and its whole new content.
#[derive(Debug, Clone, Copy)]
pub struct FileWrite<'a> {
    pub path: &'a Path,
    pub content: &'a [u8],
}

/// A reason a conditional write did not happen, or did not finish.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The storage is not in the state the core computed from, or that
    /// state is not one state: something was read twice and differed.
    /// Nothing was written.
    #[error(
        "{} changed after it was read; nothing was written", path.display()
    )]
    Changed {
        /// The first file or directory found to differ.
        path: PathBuf,
    },
    /// Another writer held the lock for as long as this one was willing to
    /// wait. Nothing was written.
    #[error(
        "another inka process has kept {} locked; nothing was written",
        path.display()
    )]
    Locked {
        /// The lock file.
        path: PathBuf,
    },
    /// The storage could not be locked, checked or written.
    #[error("failed to write {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The SHA-256 digest of a file's content.
type ContentDigest = [u8; 32];

/// What was read from a file tree: the entries of every directory that was
/// listed, and the digest of the content of every file that was read. A file
/// or directory that was looked for and not found is part of it too, so its
/// appearing later is a change.
///
/// What counts is the first reading of each path. The core may have computed
/// from it, so a later reading that finds something else does not replace
/// it. It makes the state inconsistent instead — the core has then read two
/// versions of the project — and no write on an inconsistent state
/// succeeds, even if the storage has gone back to what was read first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadState {
    files: BTreeMap<PathBuf, Seen<ContentDigest>>,
    directories: BTreeMap<PathBuf, Seen<BTreeSet<Entry>>>,
    /// The first path that was read twice with different results, or that a
    /// write of this storage found changed by someone else.
    inconsistent: Option<PathBuf>,
}

/// What one read found at a path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen<T> {
    Present(T),
    /// Nothing was there.
    Absent,
}

impl<T> Seen<T> {
    /// What a read outcome says about the state: what was there, that
    /// nothing was, or — for any other failure — nothing at all.
    fn of<R>(outcome: &io::Result<R>, present: impl FnOnce(&R) -> T) -> Option<Self> {
        match outcome {
            Ok(read) => Some(Self::Present(present(read))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Self::Absent),
            Err(_) => None,
        }
    }
}

fn file_seen(outcome: &io::Result<Vec<u8>>) -> Option<Seen<ContentDigest>> {
    Seen::of(outcome, |content| Sha256::digest(content).into())
}

fn directory_seen(outcome: &io::Result<Vec<Entry>>) -> Option<Seen<BTreeSet<Entry>>> {
    Seen::of(outcome, |entries| entries.iter().cloned().collect())
}

impl ReadState {
    /// Whether nothing has been read.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.directories.is_empty()
    }

    /// Notes the outcome of reading the file at `path`: the first reading
    /// is kept, and a later one that differs makes the state inconsistent.
    /// A failure other than "not found" says nothing about the content and
    /// is not noted.
    fn saw_file(&mut self, path: &Path, outcome: &io::Result<Vec<u8>>) {
        let Some(seen) = file_seen(outcome) else {
            return;
        };
        if *self.files.entry(path.to_owned()).or_insert(seen.clone()) != seen {
            self.inconsistent.get_or_insert_with(|| path.to_owned());
        }
    }

    /// Notes the outcome of listing the directory at `dir`, as
    /// [`ReadState::saw_file`] does for a file.
    fn saw_directory(&mut self, dir: &Path, outcome: &io::Result<Vec<Entry>>) {
        let Some(seen) = directory_seen(outcome) else {
            return;
        };
        if *self
            .directories
            .entry(dir.to_owned())
            .or_insert(seen.clone())
            != seen
        {
            self.inconsistent.get_or_insert_with(|| dir.to_owned());
        }
    }

    /// The first file or directory that `current` no longer reads as this
    /// state saw it, or `None` when everything still matches. One that can
    /// no longer be read at all has changed too, and an inconsistent state
    /// matches nothing.
    fn first_change(&self, current: &dyn ReadText) -> Option<PathBuf> {
        if let Some(path) = &self.inconsistent {
            return Some(path.clone());
        }
        let files = self
            .files
            .iter()
            .filter(|(path, seen)| file_seen(&current.read(path)).as_ref() != Some(seen));
        let directories = self
            .directories
            .iter()
            .filter(|(dir, seen)| directory_seen(&current.list(dir)).as_ref() != Some(seen));
        files
            .map(|(path, _)| path)
            .chain(directories.map(|(dir, _)| dir))
            .next()
            .cloned()
    }

    /// Brings the state up to date with a write of `files` that just
    /// succeeded on `current`, so that the same storage can write again.
    ///
    /// Only what the write itself did is taken in: the content of the files
    /// it wrote, and their entries in the listings of the directories
    /// already seen above them. A listing that now shows anything else was
    /// changed by another writer; that is not something the core has read,
    /// so it makes the state inconsistent rather than part of it.
    fn wrote(&mut self, files: &[FileWrite<'_>], current: &dyn ReadText) {
        for file in files {
            let digest = Sha256::digest(file.content).into();
            self.files
                .insert(file.path.to_owned(), Seen::Present(digest));
        }
        for (dir, seen) in &mut self.directories {
            let created: Vec<Entry> = files
                .iter()
                .filter_map(|file| entry_towards(dir, file.path))
                .collect();
            if created.is_empty() {
                continue;
            }
            let mut entries = match std::mem::replace(seen, Seen::Absent) {
                Seen::Present(entries) => entries,
                Seen::Absent => BTreeSet::new(),
            };
            for entry in created {
                entries.retain(|existing| existing.path != entry.path);
                entries.insert(entry);
            }
            *seen = Seen::Present(entries);
            if directory_seen(&current.list(dir)).as_ref() != Some(&*seen) {
                self.inconsistent.get_or_insert_with(|| dir.clone());
            }
        }
    }
}

/// The entry that writing the file at `path` puts, or keeps, directly inside
/// `dir`: the file itself, or the directory on the way down to it. `None`
/// when the file is not under `dir`.
fn entry_towards(dir: &Path, path: &Path) -> Option<Entry> {
    let mut below = path.strip_prefix(dir).ok()?.components();
    let first = below.next()?;
    let kind = match below.next() {
        Some(_) => EntryKind::Directory,
        None => EntryKind::File,
    };
    Some(Entry {
        path: dir.join(first),
        kind,
    })
}

/// The working tree, read as it is and never written: what
/// [`crate::project::load_project`] and the other read-only operations read
/// through.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskText;

impl ReadText for DiskText {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            // A working tree's own lock is not one of the project's files.
            if path.file_name().is_some_and(|name| name == LOCK_FILE) {
                continue;
            }
            // `fs::metadata` follows links, as `Path::is_dir` does.
            let kind = match fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => EntryKind::Directory,
                Ok(metadata) if metadata.is_file() => EntryKind::File,
                _ => EntryKind::Other,
            };
            entries.push(Entry { path, kind });
        }
        Ok(entries)
    }
}

/// The name of the lock file a [`WorkingTree`] keeps in its root.
///
/// The file is empty, is created by the first write and is never removed:
/// what excludes another writer is the lock the operating system holds on
/// it, not its presence. It is not a project file — a listing leaves it
/// out — and it carries nothing worth sharing, so a project under version
/// control may ignore it.
pub const LOCK_FILE: &str = ".inka.lock";

/// How long a write waits for another writer's lock before giving up. A
/// writer holds the lock for the time it takes to read the files again and
/// rename a few, so one that outlasts this is stuck.
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

/// The working tree of one project: the first implementation of the storage
/// interface.
///
/// A value is one reading of the project. It remembers what it found the
/// first time it read each file and listed each directory, and
/// [`Storage::state`] hands that out, so make a new one for each operation
/// that reads and then writes. A project that changes under a value that is
/// kept makes every later write through it fail, and so does a project that
/// the value has read in two different versions.
///
/// # How a write is made atomic, and where that stops
///
/// A write takes a lock, reads again everything the state covers, and
/// writes only if all of it is unchanged.
///
/// - The lock is an exclusive advisory lock of the operating system
///   ([`std::fs::File::try_lock`]) on the file [`LOCK_FILE`] in the project
///   root, which is created if absent and stays there. A writer that finds
///   the lock held tries again for up to five seconds and then gives up
///   with [`WriteError::Locked`]. The lock goes when the file handle
///   closes, so a writer that is killed leaves nothing that stops the next
///   one. Every write of inka to a working tree goes through here, so two
///   inka processes, or two threads of one, never check and write at the
///   same time.
/// - Each file is written to a temporary file beside it and renamed over
///   it, so a reader, or a crash, sees the old content or the new and never
///   a part of either.
///
/// The limits:
///
/// - A program that is not inka — an editor, `git checkout` — does not take
///   the lock. A change it makes after the check and before the rename is
///   not noticed, and a change to a file being written is overwritten. The
///   window is the few system calls between the two.
/// - The lock is as good as the file system's: on one that does not
///   support advisory locks the write fails, and on a network file system
///   it excludes only as far as that file system honours such locks.
/// - A write of several files renames them one after another. Other inka
///   writers are excluded throughout, but a crash in between leaves some
///   written and some not.
/// - The lock is one project's. Two project roots that reach the same file
///   — through a symbolic link, say — take different locks and do not
///   exclude each other, so a record one of them appends to that file can
///   be lost to the other's write.
#[derive(Debug)]
pub struct WorkingTree {
    root: PathBuf,
    seen: Mutex<ReadState>,
    patience: Duration,
}

impl WorkingTree {
    /// The working tree of the project rooted at `root`, the directory
    /// holding `inka.toml`, with nothing read yet.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            seen: Mutex::new(ReadState::default()),
            patience: LOCK_PATIENCE,
        }
    }

    fn seen(&self) -> MutexGuard<'_, ReadState> {
        // The state is a plain record of reads: a panic elsewhere cannot
        // have left it half-updated in a way that matters.
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ReadText for WorkingTree {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let outcome = DiskText.read(path);
        self.seen().saw_file(path, &outcome);
        outcome
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let outcome = DiskText.list(dir);
        self.seen().saw_directory(dir, &outcome);
        outcome
    }
}

impl Storage for WorkingTree {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.seen().clone()
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        let _lock = Lock::acquire(self.root.join(LOCK_FILE), self.patience)?;
        if let Some(path) = state.first_change(&DiskText) {
            return Err(WriteError::Changed { path });
        }
        for file in files {
            replace(file)?;
        }
        self.seen().wrote(files, &DiskText);
        Ok(())
    }
}

/// The exclusive lock of a working tree, held until the value is dropped.
struct Lock {
    /// The open lock file. The operating system releases the lock when the
    /// handle closes, which it also does when the process dies.
    _file: fs::File,
}

impl Lock {
    fn acquire(path: PathBuf, patience: Duration) -> Result<Self, WriteError> {
        let opened = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path);
        let file = match opened {
            Ok(file) => file,
            Err(source) => return Err(WriteError::Io { path, source }),
        };
        // Tried in a loop rather than waited for, so that a writer that
        // hangs with the lock costs the others a bounded time.
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(fs::TryLockError::WouldBlock) => {
                    if started.elapsed() >= patience {
                        return Err(WriteError::Locked { path });
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(fs::TryLockError::Error(source)) => {
                    return Err(WriteError::Io { path, source });
                }
            }
        }
    }
}

/// Replaces the content of one file through a temporary file and a rename.
fn replace(file: &FileWrite<'_>) -> Result<(), WriteError> {
    let failed = |path: &Path| {
        let path = path.to_owned();
        move |source| WriteError::Io { path, source }
    };
    // A link is written through, as opening the file to append did.
    let target = match fs::symlink_metadata(file.path) {
        Ok(metadata) if metadata.is_symlink() => {
            fs::canonicalize(file.path).map_err(failed(file.path))?
        }
        _ => file.path.to_owned(),
    };
    let dir = target.parent().unwrap_or(Path::new(""));
    fs::create_dir_all(dir).map_err(failed(dir))?;

    let (temporary, mut out) = create_beside(&target).map_err(failed(file.path))?;
    let written = (|| {
        out.write_all(file.content)?;
        if let Ok(metadata) = fs::metadata(&target) {
            fs::set_permissions(&temporary, metadata.permissions())?;
        }
        out.sync_all()?;
        drop(out);
        fs::rename(&temporary, &target)
    })();
    if written.is_err() {
        // Created by this call, so nobody else's file is removed here.
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(failed(file.path))
}

/// Creates a new, empty file in the directory of `target` to write its next
/// content into, and returns it with its path.
///
/// The file is created only if nothing has its name, so a file that was
/// already there — whatever it is called — is never opened, truncated or
/// renamed away. The name carries neither `.inka` nor `.jsonl` as its
/// extension, so a reader that lists the directory meanwhile does not take
/// it for a project file.
fn create_beside(target: &Path) -> io::Result<(PathBuf, fs::File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let mut name = std::ffi::OsString::from(".");
        name.push(target.file_name().unwrap_or_default());
        name.push(format!(
            ".{}-{}.inka-tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let path = target.with_file_name(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            // Left by an earlier process with the same id: try the next.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// A project held in memory: the implementation of the storage interface
/// that tests run the core against.
///
/// It keeps files only; a directory exists while a file sits under it. Its
/// state is the same [`ReadState`] a [`WorkingTree`] keeps. [`InMemory::put`]
/// and [`InMemory::remove`] change the files without going through the
/// interface, which is how a test plays another writer.
#[derive(Debug, Default)]
pub struct InMemory {
    files: Mutex<Files>,
    seen: Mutex<ReadState>,
}

#[derive(Debug, Default)]
struct Files(BTreeMap<PathBuf, Vec<u8>>);

impl InMemory {
    /// An empty project.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates or replaces the file at `path`, as a writer other than the
    /// core would.
    pub fn put(&self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        self.files().0.insert(path.into(), content.into());
    }

    /// Removes the file at `path`, as a writer other than the core would.
    pub fn remove(&self, path: &Path) {
        self.files().0.remove(path);
    }

    /// The content of the file at `path` right now, read without becoming
    /// part of the state.
    #[must_use]
    pub fn get(&self, path: &Path) -> Option<Vec<u8>> {
        self.files().0.get(path).cloned()
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn seen(&self) -> MutexGuard<'_, ReadState> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ReadText for Files {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such file"))
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let entries: BTreeSet<Entry> = self
            .0
            .keys()
            .filter_map(|path| {
                let below = path.strip_prefix(dir).ok()?;
                let mut names = below.components();
                let path = dir.join(names.next()?);
                let kind = match names.next() {
                    Some(_) => EntryKind::Directory,
                    None => EntryKind::File,
                };
                Some(Entry { path, kind })
            })
            .collect();
        if entries.is_empty() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such directory"));
        }
        Ok(entries.into_iter().collect())
    }
}

impl ReadText for InMemory {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let outcome = self.files().read(path);
        self.seen().saw_file(path, &outcome);
        outcome
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let outcome = self.files().list(dir);
        self.seen().saw_directory(dir, &outcome);
        outcome
    }
}

impl Storage for InMemory {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.seen().clone()
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        // Holding the files from the check to the last write is what makes
        // the two one step here.
        let mut current = self.files();
        if let Some(path) = state.first_change(&*current) {
            return Err(WriteError::Changed { path });
        }
        for file in files {
            current
                .0
                .insert(file.path.to_owned(), file.content.to_owned());
        }
        self.seen().wrote(files, &*current);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &'static str) -> [FileWrite<'static>; 1] {
        // Leaked on purpose: a test path lives as long as the test binary.
        let path: &'static Path = Box::leak(path.to_owned().into_boxed_path());
        [FileWrite {
            path,
            content: content.as_bytes(),
        }]
    }

    /// A project directory with one argument file and one record file.
    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::create_dir(dir.path().join("argument")).expect("the directory is created");
        fs::write(dir.path().join("argument/a.inka"), "a").expect("the file is written");
        fs::create_dir(dir.path().join("approvals")).expect("the directory is created");
        fs::write(dir.path().join("approvals/iwata.jsonl"), "{}\n").expect("the file is written");
        dir
    }

    /// Everything in `dir`, by sorted path, with the content of the files.
    fn contents(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut found = Vec::new();
        let mut entries = DiskText.list(dir).expect("the directory lists");
        entries.sort();
        for entry in entries {
            if entry.kind == EntryKind::Directory {
                found.push((entry.path.clone(), None));
                found.extend(contents(&entry.path));
            } else {
                let content = fs::read(&entry.path).expect("the file reads");
                found.push((entry.path, Some(content)));
            }
        }
        found
    }

    #[test]
    fn disk_text_reads_an_existing_file_and_reports_a_missing_one() {
        // Arrange
        let dir = tree();

        // Act
        let read = DiskText.read_text(&dir.path().join("argument/a.inka"));
        let missing = DiskText.read_text(&dir.path().join("argument/missing.inka"));

        // Assert
        assert_eq!(read.expect("file exists"), "a");
        assert_eq!(
            missing.expect_err("file is missing").kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn text_that_is_not_utf8_fails_as_a_file_system_read_does() {
        // Arrange
        let dir = tree();
        let path = dir.path().join("argument/a.inka");
        fs::write(&path, b"\xff").expect("the file is written");

        // Act
        let through = DiskText.read_text(&path).expect_err("not UTF-8");
        let direct = fs::read_to_string(&path).expect_err("not UTF-8");

        // Assert
        assert_eq!(through.kind(), direct.kind());
        assert_eq!(through.to_string(), direct.to_string());
    }

    #[test]
    fn disk_text_lists_files_and_directories_with_their_kinds() {
        // Arrange
        let dir = tree();

        // Act
        let mut entries = DiskText.list(dir.path()).expect("the directory lists");
        entries.sort();
        let missing = DiskText.list(&dir.path().join("missing"));

        // Assert
        assert_eq!(
            entries,
            [
                Entry {
                    path: dir.path().join("approvals"),
                    kind: EntryKind::Directory,
                },
                Entry {
                    path: dir.path().join("argument"),
                    kind: EntryKind::Directory,
                },
            ]
        );
        assert_eq!(
            missing.expect_err("no such directory").kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_working_tree_writes_when_nothing_it_read_has_changed() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let record = dir.path().join("approvals/iwata.jsonl");
        storage.read(&record).expect("the file reads");
        storage
            .list(&dir.path().join("approvals"))
            .expect("the directory lists");

        // Act
        let result = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert
        result.expect("nothing changed");
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
        assert_eq!(
            DiskText
                .list(&dir.path().join("approvals"))
                .expect("the directory lists")
                .len(),
            1,
            "no temporary file is left"
        );
    }

    #[test]
    fn a_working_tree_creates_the_file_and_its_directories() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let stored = dir.path().join("views/deep/leaf.json");

        // Act
        let result = storage.write(&storage.state(), &write(&stored, "{}"));

        // Assert
        result.expect("nothing changed");
        assert_eq!(fs::read(&stored).expect("the file reads"), b"{}");
    }

    #[test]
    fn a_working_tree_can_write_again_after_its_own_write() {
        // Arrange: the directory is listed, then a write adds a file to it.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let approvals = dir.path().join("approvals");
        storage.list(&approvals).expect("the directory lists");
        let first = approvals.join("suzuki.jsonl");
        storage
            .write(&storage.state(), &write(&first, "{}\n"))
            .expect("nothing changed");

        // Act
        let again = storage.write(&storage.state(), &write(&first, "{}\n{}\n"));

        // Assert
        again.expect("the state follows the storage's own writes");
        assert_eq!(fs::read(&first).expect("the file reads"), b"{}\n{}\n");
    }

    #[test]
    fn a_file_edited_after_it_was_read_stops_the_write_and_nothing_is_written() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let argument = dir.path().join("argument/a.inka");
        let record = dir.path().join("approvals/iwata.jsonl");
        storage.read(&argument).expect("the file reads");
        storage.read(&record).expect("the file reads");
        let state = storage.state();
        fs::write(&argument, "b").expect("the file is edited");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&state, &write(&record, "{}\n{}\n"));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &argument),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_file_added_to_a_listed_directory_stops_the_write() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let approvals = dir.path().join("approvals");
        let record = approvals.join("iwata.jsonl");
        storage.list(&approvals).expect("the directory lists");
        storage.read(&record).expect("the file reads");
        let state = storage.state();
        fs::write(approvals.join("suzuki.jsonl"), "{}\n").expect("the file is added");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&state, &write(&record, "{}\n{}\n"));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &approvals),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_file_removed_from_a_listed_directory_stops_the_write() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let argument = dir.path().join("argument");
        storage.list(&argument).expect("the directory lists");
        let state = storage.state();
        fs::remove_file(argument.join("a.inka")).expect("the file is removed");
        let before = contents(dir.path());

        // Act
        let result = storage.write(
            &state,
            &write(&dir.path().join("approvals/iwata.jsonl"), ""),
        );

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &argument),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_file_or_directory_that_appears_where_none_was_found_stops_the_write() {
        // Arrange: neither the file nor the directory existed when read.
        let dir = tree();
        let record = dir.path().join("approvals/suzuki.jsonl");
        let views = dir.path().join("views");
        let file_storage = WorkingTree::new(dir.path());
        file_storage.read(&record).expect_err("no such file");
        let directory_storage = WorkingTree::new(dir.path());
        directory_storage
            .list(&views)
            .expect_err("no such directory");
        let file_state = file_storage.state();
        let directory_state = directory_storage.state();
        fs::write(&record, "{}\n").expect("the file appears");
        fs::create_dir(&views).expect("the directory appears");
        let target = dir.path().join("approvals/iwata.jsonl");

        // Act
        let file_result = file_storage.write(&file_state, &write(&target, ""));
        let directory_result = directory_storage.write(&directory_state, &write(&target, ""));

        // Assert
        assert!(
            matches!(&file_result, Err(WriteError::Changed { path }) if path == &record),
            "{file_result:?}"
        );
        assert!(
            matches!(&directory_result, Err(WriteError::Changed { path }) if path == &views),
            "{directory_result:?}"
        );
        assert_eq!(fs::read(&target).expect("the file reads"), b"{}\n");
    }

    #[test]
    fn a_file_read_twice_with_different_content_stops_the_write_even_when_restored() {
        // Arrange: read as `a`, read again as `b`, and back to `a` on disk.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let argument = dir.path().join("argument/a.inka");
        let record = dir.path().join("approvals/iwata.jsonl");
        storage.read(&argument).expect("the file reads");
        fs::write(&argument, "b").expect("the file is edited");
        storage.read(&argument).expect("the file reads");
        fs::write(&argument, "a").expect("the file is restored");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &argument),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_directory_listed_twice_with_different_entries_stops_the_write_even_when_restored() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let approvals = dir.path().join("approvals");
        let record = approvals.join("iwata.jsonl");
        let theirs = approvals.join("suzuki.jsonl");
        storage.list(&approvals).expect("the directory lists");
        fs::write(&theirs, "{}\n").expect("the file is added");
        storage.list(&approvals).expect("the directory lists");
        fs::remove_file(&theirs).expect("the file is removed");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &approvals),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_file_and_a_directory_read_twice_with_the_same_result_do_not_stop_the_write() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let approvals = dir.path().join("approvals");
        let record = approvals.join("iwata.jsonl");
        for _ in 0..2 {
            storage.read(&record).expect("the file reads");
            storage.list(&approvals).expect("the directory lists");
            storage
                .read(&approvals.join("suzuki.jsonl"))
                .expect_err("no such file");
        }

        // Act
        let result = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        result.expect("the two readings agree");
        assert_eq!(fs::read(&record).expect("the file reads"), b"");
    }

    #[test]
    fn a_file_another_writer_adds_during_a_write_is_not_taken_into_the_state() {
        // Arrange: the directory is listed; this storage then adds one file
        // to it, and another writer adds a second before the write is over.
        let storage = InMemory::new();
        let approvals = Path::new("p/approvals");
        storage.put("p/approvals/iwata.jsonl", "{}\n");
        storage.list(approvals).expect("the directory lists");
        let mut state = storage.state();
        let files = Files(BTreeMap::from([
            (PathBuf::from("p/approvals/iwata.jsonl"), b"{}\n".to_vec()),
            (PathBuf::from("p/approvals/sato.jsonl"), b"{}\n".to_vec()),
            (PathBuf::from("p/approvals/suzuki.jsonl"), b"{}\n".to_vec()),
        ]));

        // Act
        state.wrote(&write(Path::new("p/approvals/sato.jsonl"), "{}\n"), &files);

        // Assert: the state is of no further use.
        assert_eq!(state.first_change(&files), Some(approvals.to_owned()));
    }

    #[test]
    fn a_file_and_the_directories_a_write_creates_are_taken_into_the_state() {
        // Arrange: the root and a missing directory under it are listed.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let views = dir.path().join("views");
        storage.list(dir.path()).expect("the directory lists");
        storage.list(&views).expect_err("no such directory");
        let first = views.join("deep/leaf.json");
        storage
            .write(&storage.state(), &write(&first, "{}"))
            .expect("nothing changed");

        // Act
        let again = storage.write(&storage.state(), &write(&first, "[]"));

        // Assert
        again.expect("what the first write created is expected by the second");
        assert_eq!(fs::read(&first).expect("the file reads"), b"[]");
    }

    #[test]
    fn a_sibling_that_has_the_name_an_earlier_version_staged_under_is_left_alone() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let record = dir.path().join("approvals/iwata.jsonl");
        let sibling = dir.path().join("approvals/.iwata.jsonl.inka-tmp");
        fs::write(&sibling, "someone else's").expect("the sibling is written");

        // Act
        let result = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert: the sibling is as it was, and nothing else was left.
        result.expect("nothing changed");
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
        assert_eq!(
            fs::read(&sibling).expect("the file reads"),
            b"someone else's"
        );
        assert_eq!(
            DiskText
                .list(&dir.path().join("approvals"))
                .expect("the directory lists")
                .len(),
            2
        );
    }

    #[test]
    fn a_staging_file_is_created_under_a_name_nothing_has() {
        // Arrange: the names the next two calls would take are both taken.
        let dir = tree();
        let record = dir.path().join("approvals/iwata.jsonl");
        let (first, _) = create_beside(&record).expect("a staging file creates");
        let (second, _) = create_beside(&record).expect("a staging file creates");
        fs::write(&first, "kept").expect("the file is written");

        // Act
        let (third, _) = create_beside(&record).expect("a staging file creates");

        // Assert
        assert!(first != second && second != third && first != third);
        assert_eq!(fs::read(&first).expect("the file reads"), b"kept");
        assert_eq!(third.parent(), record.parent());
    }

    #[test]
    fn a_write_gives_up_on_a_lock_another_writer_keeps_and_writes_nothing() {
        // Arrange: another writer holds the lock and does not let go.
        let dir = tree();
        let mut storage = WorkingTree::new(dir.path());
        storage.patience = Duration::from_millis(50);
        let lock = dir.path().join(LOCK_FILE);
        let held = Lock::acquire(lock.clone(), Duration::ZERO).expect("the lock is free");
        let record = dir.path().join("approvals/iwata.jsonl");

        // Act
        let refused = storage.write(&storage.state(), &write(&record, ""));
        let after_refusal = fs::read(&record).expect("the file reads");
        drop(held);
        let written = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        assert!(
            matches!(&refused, Err(WriteError::Locked { path }) if path == &lock),
            "{refused:?}"
        );
        assert_eq!(after_refusal, b"{}\n", "the refused write wrote nothing");
        written.expect("the other writer let go");
        assert_eq!(fs::read(&record).expect("the file reads"), b"");
    }

    #[test]
    fn a_lock_file_left_by_a_writer_that_is_gone_stops_nobody() {
        // Arrange: the file is there, as after any write or a killed
        // writer, and nothing holds a lock on it.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let lock = dir.path().join(LOCK_FILE);
        fs::write(&lock, "").expect("the lock file is left");
        let record = dir.path().join("approvals/iwata.jsonl");

        // Act
        let result = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        result.expect("nobody holds the lock");
        assert_eq!(fs::read(&record).expect("the file reads"), b"");
        assert!(lock.exists(), "the lock file stays");
    }

    #[test]
    fn the_lock_file_is_not_listed_as_one_of_the_projects_files() {
        // Arrange: the root is listed, then a write leaves the lock in it.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        storage.list(dir.path()).expect("the directory lists");
        let record = dir.path().join("approvals/iwata.jsonl");
        storage
            .write(&storage.state(), &write(&record, ""))
            .expect("nothing changed");

        // Act
        let again = storage.write(&storage.state(), &write(&record, "{}\n"));

        // Assert
        again.expect("the lock file is no change to the project");
        assert!(dir.path().join(LOCK_FILE).exists());
    }

    #[test]
    fn concurrent_writers_that_read_the_same_state_do_not_both_write() {
        // Arrange: every writer reads the record file before any writes.
        let dir = tree();
        let record = dir.path().join("approvals/iwata.jsonl");
        let writers: Vec<WorkingTree> = (0..8)
            .map(|_| {
                let storage = WorkingTree::new(dir.path());
                storage.read(&record).expect("the file reads");
                storage
            })
            .collect();

        // Act: each tries to replace what it read with its own line.
        let outcomes: Vec<Result<(), WriteError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = writers
                .iter()
                .enumerate()
                .map(|(index, storage)| {
                    let record = &record;
                    scope.spawn(move || {
                        let content = format!("{index}\n");
                        storage.write(
                            &storage.state(),
                            &[FileWrite {
                                path: record,
                                content: content.as_bytes(),
                            }],
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("the writer does not panic"))
                .collect()
        });

        // Assert: one wrote; the others saw its write and wrote nothing.
        let written: Vec<usize> = outcomes
            .iter()
            .enumerate()
            .filter_map(|(index, outcome)| outcome.is_ok().then_some(index))
            .collect();
        assert_eq!(written.len(), 1, "{outcomes:?}");
        assert!(
            outcomes
                .iter()
                .all(|outcome| matches!(outcome, Ok(()) | Err(WriteError::Changed { .. }))),
            "{outcomes:?}"
        );
        assert_eq!(
            fs::read_to_string(&record).expect("the file reads"),
            format!("{}\n", written[0])
        );
    }

    #[test]
    fn the_in_memory_storage_lists_what_sits_directly_under_a_directory() {
        // Arrange
        let storage = InMemory::new();
        storage.put("p/argument/a.inka", "a");
        storage.put("p/argument/sub/b.inka", "b");

        // Act
        let entries = storage.list(Path::new("p/argument"));
        let missing = storage.list(Path::new("p/approvals"));

        // Assert
        assert_eq!(
            entries.expect("the directory lists"),
            [
                Entry {
                    path: PathBuf::from("p/argument/a.inka"),
                    kind: EntryKind::File,
                },
                Entry {
                    path: PathBuf::from("p/argument/sub"),
                    kind: EntryKind::Directory,
                },
            ]
        );
        assert_eq!(
            missing.expect_err("no such directory").kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn the_in_memory_storage_refuses_a_write_after_a_change_and_writes_nothing() {
        // Arrange
        let storage = InMemory::new();
        storage.put("p/approvals/iwata.jsonl", "{}\n");
        storage
            .list(Path::new("p/approvals"))
            .expect("the directory lists");
        let state = storage.state();
        storage.put("p/approvals/suzuki.jsonl", "{}\n");

        // Act
        let result = storage.write(&state, &write(Path::new("p/approvals/iwata.jsonl"), ""));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == Path::new("p/approvals")),
            "{result:?}"
        );
        assert_eq!(
            storage.get(Path::new("p/approvals/iwata.jsonl")),
            Some(b"{}\n".to_vec())
        );
    }
}

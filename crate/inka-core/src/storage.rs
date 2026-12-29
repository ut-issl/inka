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
//! The git history is read through the interface too:
//! [`ReadText::committed`] gives what `HEAD` and each of its parents hold
//! under a directory, next to the reads of the files, so that every caller
//! that already holds a reader can reach it. The two implementations over
//! the working tree answer it by running `git`; the one in memory answers
//! with the history a test gave it. [`ReadText::committed_since`] gives the
//! same for each commit of a range, in the same way, and
//! [`ReadText::added_lines`] the commit that added each line of a file. What
//! is done with the answers — the check of record lines against the history,
//! the list of the records a key signed — is the core's ([`crate::history`],
//! [`crate::signed`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

mod git;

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

    /// Reads the content of the file at `path` up to `limit` bytes: the
    /// whole content when it is shorter than `limit`, and otherwise its
    /// first `limit` bytes and nothing more. A caller that takes a file of
    /// at most `n` bytes asks for `n + 1` and tells a longer one by the
    /// length of the answer, without the file being held whole.
    ///
    /// A storage that notes what is read through it notes the file only
    /// when the answer is its whole content.
    ///
    /// The default reads the whole file and cuts it, which is right for a
    /// storage that holds its files in memory; one that reads a disk reads
    /// no more than `limit` bytes.
    ///
    /// # Errors
    ///
    /// Returns what [`ReadText::read`] returns.
    fn read_up_to(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let mut content = self.read(path)?;
        content.truncate(limit);
        Ok(content)
    }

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

    /// Whether what is at `path`, after following links, is a file whose
    /// content [`ReadText::read`] gives without waiting on anything: a
    /// regular file. A pipe or a device is not one, and neither is a
    /// directory or nothing at all.
    ///
    /// A caller that is handed a path by something other than a listing
    /// asks this before it reads, so that it never opens a pipe nobody
    /// writes to. The default is `true`: a storage that holds nothing but
    /// files lets the read answer.
    fn is_file(&self, path: &Path) -> bool {
        let _ = path;
        true
    }

    /// The one name of the file or directory at `path`: two paths that lead
    /// to one file or directory — through a symbolic link, through `..` —
    /// have the same one. It is the name a write lands in
    /// ([`Storage::write`]), so a caller that is about to write several files
    /// can tell which of them are one.
    ///
    /// The default is `path` itself: a storage without links has no other
    /// name for a file.
    ///
    /// # Errors
    ///
    /// Returns an [`std::io::Error`] when the links on the way cannot be
    /// followed.
    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_owned())
    }

    /// What the history of the project at `project` holds at each of
    /// `paths`, paths inside the project: the files of `HEAD`, and the files
    /// of each parent commit of `HEAD`. A path names a directory, with
    /// every file under it, or one file. Each file is given by the path the
    /// core forms for it, `project` joined with its path inside the
    /// project. With no path, nothing is held.
    ///
    /// The history is that of the project directory, whatever a path is in
    /// the working tree: a directory, a link to somewhere else, or gone.
    /// The index is not part of it, and neither is the working tree. A
    /// history without a commit holds nothing, and a `HEAD` without a parent
    /// has no parent to give: neither is an error.
    ///
    /// # Errors
    ///
    /// Returns the reason the history cannot be read ([`Unread`]). An
    /// implementation that keeps no history returns [`Unread::NotKept`],
    /// which is what this default does.
    fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
        let _ = (project, paths);
        Err(Unread::NotKept)
    }

    /// What the history of the project at `project` holds at each of
    /// `paths`, paths inside the project, in the commits after
    /// `since` up to `HEAD`: each commit of that range that changes
    /// something at one of the paths, oldest first, with its parents, as
    /// [`ReadText::committed`] gives `HEAD` with its own. `since` is a
    /// commit as the history names one, and is itself not part of the
    /// range.
    ///
    /// The commits are handed to `each` one at a time, as they are read, so
    /// that a caller that keeps nothing of a commit holds one at a time.
    /// What is returned is the two ends of the range. Every commit of the
    /// range must have its parents in the history, whether it changes
    /// something at the paths or not: a range with a commit whose
    /// parent is missing is not a range that can be read.
    ///
    /// # Errors
    ///
    /// Returns the reason the range cannot be read ([`RangeError`]). An
    /// implementation that keeps no history returns [`Unread::NotKept`] in
    /// it, which is what this default does.
    fn committed_since(
        &self,
        project: &Path,
        paths: &[&Path],
        since: &str,
        each: &mut dyn FnMut(Step),
    ) -> Result<Ends, RangeError> {
        let _ = (project, paths, since, each);
        Err(Unread::NotKept.into())
    }

    /// The lines of the file at `file`, a path inside the project at
    /// `project`, as `HEAD` holds it, in its order, each with the commit that
    /// added it: the commit `git blame` names for the line. The history is
    /// that of the project directory, as for [`ReadText::committed`].
    ///
    /// A history without a commit has no lines to give, and neither has a
    /// `HEAD` that does not hold the file as a file: neither is an error.
    ///
    /// # Errors
    ///
    /// Returns the reason the history cannot be read ([`Unread`]), among
    /// them [`Unread::Earlier`] when a commit the answer would come from is
    /// not in the repository. An implementation that keeps no history
    /// returns [`Unread::NotKept`], which is what this default does.
    fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
        let _ = (project, file);
        Err(Unread::NotKept)
    }

    /// The files the commit `commit` holds under `dir`, a directory named by
    /// its path inside the project at `project`: each by the path the core
    /// forms for it, with its content. `commit` is named as git names a
    /// commit. A commit that holds nothing under the directory holds no
    /// file, which is not an error; a symbolic link is not a file.
    ///
    /// # Errors
    ///
    /// Returns the reason the files cannot be read ([`Unread`]):
    /// [`Unread::Earlier`] when `commit` names no commit that can be read.
    /// An implementation that keeps no history returns [`Unread::NotKept`],
    /// which is what this default does.
    fn files_at(
        &self,
        project: &Path,
        dir: &Path,
        commit: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
        let _ = (project, dir, commit);
        Err(Unread::NotKept)
    }

    /// What the commit `commit` holds at each of `paths`, paths inside the
    /// project at `project`: its files, and the paths it holds as symbolic
    /// links and as submodules, as [`ReadText::committed`] gives them of
    /// `HEAD`. A path names a directory, with every file under it, or one
    /// file. `commit` is named as git names a commit: a caller that read
    /// the commit before names it by its full id, so that this reading is
    /// of the same commit. With no path, nothing is held.
    ///
    /// This is how the check against the history reads more of one commit
    /// than it reads of every commit: the argument of a commit that adds
    /// an acceptance held to `eval-clean` ([`crate::history`]).
    ///
    /// # Errors
    ///
    /// Returns the reason the commit cannot be read ([`Unread`]):
    /// [`Unread::Earlier`] when `commit` names no commit that can be read,
    /// or a file it holds there is not in the repository; [`Unread::Path`]
    /// for a path that is not inside the project. An implementation that
    /// keeps no history returns [`Unread::NotKept`], which is what this
    /// default does.
    fn tree_at(&self, project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
        let _ = (project, paths, commit);
        Err(Unread::NotKept)
    }

    /// What the commit `commit` holds at each of `paths` in `project`, each
    /// path taken as one file, with the content of no file longer than
    /// `limit` bytes read. A caller that takes single files of at most
    /// `limit` bytes — the image of a figure — reads a commit so: a commit
    /// that holds a huge file, or a directory, at such a path is told to,
    /// without the file or anything under the directory being held in
    /// memory.
    ///
    /// - A file within the limit is among [`Tree::files`], as
    ///   [`ReadText::tree_at`] gives it.
    /// - A longer one is named in [`Tree::too_long`], and is not among the
    ///   files.
    /// - A path the commit holds as a directory is named in
    ///   [`Tree::directories`], and nothing under it is given or read.
    /// - A path the commit holds nothing at is in none of them.
    ///
    /// The default reads the commit as [`ReadText::tree_at`] does and sets
    /// apart what is long or under a directory, which is right for a
    /// storage that holds its history in memory; one that reads a
    /// repository asks what is at each path, and for the size of a file,
    /// before any content.
    ///
    /// # Errors
    ///
    /// As [`ReadText::tree_at`].
    fn tree_at_within(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
        limit: usize,
    ) -> Result<Tree, Unread> {
        let mut tree = self.tree_at(project, paths, commit)?;
        let asked: BTreeSet<PathBuf> = paths.iter().map(|path| project.join(path)).collect();
        // What lies under a path that was asked for makes it a directory.
        let under = |held: &Path| {
            asked
                .iter()
                .find(|path| held != *path && held.starts_with(path))
        };
        let mut directories: BTreeSet<PathBuf> = BTreeSet::new();
        directories.extend(tree.files.keys().filter_map(|path| under(path)).cloned());
        directories.extend(tree.links.iter().filter_map(|path| under(path)).cloned());
        directories.extend(
            tree.submodules
                .iter()
                .filter_map(|path| under(path))
                .cloned(),
        );
        tree.files.retain(|path, _| asked.contains(path));
        tree.links.retain(|path| asked.contains(path));
        tree.submodules.retain(|path| asked.contains(path));
        let long: Vec<PathBuf> = (tree.files.iter())
            .filter(|(_, content)| content.len() > limit)
            .map(|(path, _)| path.clone())
            .collect();
        for path in long {
            tree.files.remove(&path);
            tree.too_long.insert(path);
        }
        tree.directories = directories;
        Ok(tree)
    }
}

/// What one commit holds at the paths asked for ([`ReadText::tree_at`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// The files, each by the path the core forms for it, with its
    /// content, as [`Committed::head`].
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    /// The paths the commit holds as symbolic links, as
    /// [`Committed::links`].
    pub links: BTreeSet<PathBuf>,
    /// The paths the commit holds as submodules, as
    /// [`Committed::submodules`].
    pub submodules: BTreeSet<PathBuf>,
    /// The files whose content was not read because it is longer than the
    /// limit the commit was read within ([`ReadText::tree_at_within`]);
    /// empty for a commit read without one.
    pub too_long: BTreeSet<PathBuf>,
    /// The paths asked for as single files that the commit holds as
    /// directories, of which nothing was read
    /// ([`ReadText::tree_at_within`]); empty for a commit read without a
    /// limit, where a directory is given as the files under it.
    pub directories: BTreeSet<PathBuf>,
}

/// One line of a file as `HEAD` holds it, with the commit that added it
/// ([`ReadText::added_lines`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedLine {
    /// The line, without the line feed that ends it.
    pub line: Vec<u8>,
    /// The short id of the commit that added it.
    pub commit: String,
}

/// The two ends of a range that was read ([`ReadText::committed_since`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ends {
    /// The short id of the commit the range starts after.
    pub since: String,
    /// The full id of that commit, as it was resolved once: a later
    /// reading of the history names it by this, not by the name it was
    /// given, which a moving branch may no longer resolve to.
    pub since_commit: String,
    /// The short id of the commit the range ends with: `HEAD`.
    pub head: String,
    /// The full id of that commit. Two readings are of one range when the
    /// full ids of their ends are the same: a short id is as long as the
    /// configuration of git has it at the time, and is for a person to
    /// read.
    pub head_commit: String,
}

/// A range as a test gives it to an [`InMemory`]: its ends, and the commits
/// of it that change something.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Range {
    /// The short id of the commit the range starts after.
    pub since: String,
    /// The short id of the commit the range ends with: `HEAD`.
    pub head: String,
    /// The commits of the range, oldest first, each with everything it
    /// holds. Those that change something at the paths asked for are
    /// handed on, as the history of a working tree hands them.
    pub steps: Vec<Step>,
}

/// One commit of a range, with its parents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The commit's short id.
    pub id: String,
    /// What the commit holds at the paths asked for, as [`Committed::head`],
    /// and what each of its parents holds.
    pub committed: Committed,
}

/// A reason a range of the history cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RangeError {
    /// The history cannot be read at all.
    #[error(transparent)]
    Unread(#[from] Unread),
    /// What was given to start from names no commit of the repository.
    #[error("it names no commit in the repository")]
    NoCommit,
    /// The commit to start from is not an ancestor of `HEAD`.
    #[error("it is not an ancestor of HEAD")]
    NotAnAncestor,
    /// A commit of the range, by its short id, or one of its parents is not
    /// in the repository — a shallow clone — or cannot be read.
    #[error("commit {0} or a parent of it cannot be read")]
    Commit(String),
}

/// What the history holds at the paths asked for ([`ReadText::committed`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Committed {
    /// The id of the commit `HEAD` names, as it is shown to a person: the
    /// short one. Empty when there is no commit.
    pub id: String,
    /// The full id of that commit. Empty when there is no commit. Two
    /// readings that give another full id are of two commits; the short
    /// id says nothing of that, since it is as long as the configuration
    /// of git has it at the time of the reading.
    pub full_id: String,
    /// The files `HEAD` holds under the directory, each by the path the core
    /// forms for it, with its content. Empty when there is no commit.
    pub head: BTreeMap<PathBuf, Vec<u8>>,
    /// The paths at the directory and under it that `HEAD` holds as
    /// symbolic links, the directory itself among them when it is one. A
    /// link is not among the files: a commit holds where it leads, and not
    /// the content read through it.
    pub links: BTreeSet<PathBuf>,
    /// The paths at the paths asked for and under them that `HEAD` holds
    /// as submodules: a commit holds the id of a commit of another
    /// repository there, and no file. Nothing of a submodule is read; it
    /// is given so that a path a commit holds as one is not taken for a
    /// path the commit does not hold.
    pub submodules: BTreeSet<PathBuf>,
    /// One entry for each parent of `HEAD`, in the order `HEAD` names them:
    /// two or more for a merge, none for a commit without parents.
    pub parents: Vec<Parent>,
}

/// One parent commit of `HEAD`, as far as one directory goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parent {
    /// The commit's id as it is shown to a person: the short one.
    pub id: String,
    /// The commit's full id, as [`Committed::full_id`].
    pub full_id: String,
    /// The files the commit holds under the directory, as
    /// [`Committed::head`].
    pub files: BTreeMap<PathBuf, Vec<u8>>,
    /// The paths the commit holds as symbolic links, as
    /// [`Committed::links`].
    pub links: BTreeSet<PathBuf>,
    /// The paths the commit holds as submodules, as
    /// [`Committed::submodules`].
    pub submodules: BTreeSet<PathBuf>,
}

/// A reason the history cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, thiserror::Error)]
pub enum Unread {
    /// The project directory is in no working tree of a git repository.
    #[error("the project is not in a git repository")]
    NoRepository,
    /// `HEAD` names a commit, and the commit or a file of it cannot be
    /// read: a `HEAD` that names nothing readable is not a branch without
    /// commits.
    #[error("the commit at HEAD cannot be read")]
    Head,
    /// `HEAD` names a parent, and the commit or a file of it is not in the
    /// repository — a shallow clone that ends at `HEAD` — or cannot be read.
    #[error("a parent commit of HEAD cannot be read")]
    Parent,
    /// `git` is not installed where it can be found, or cannot be started.
    #[error("`git` cannot be run")]
    NoGit,
    /// A path of the history cannot be held as a path on this system. It is
    /// not passed over: what is under it would go unchecked.
    #[error("a path in the history cannot be named on this system")]
    Path,
    /// A commit before `HEAD` that an answer would come from cannot be read:
    /// it, or a parent it names, is not in the repository — a shallow
    /// clone — or cannot be read.
    #[error("an earlier commit of the history cannot be read")]
    Earlier,
    /// The storage is one that keeps no history.
    #[error("this storage keeps no history")]
    NotKept,
    /// The history was read more than once, and `HEAD`, or the commit a
    /// range starts after, named another commit the second time: what was
    /// read is of two states of the history, and is not compared as one.
    #[error("the history moved while it was read")]
    Moved,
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
    /// Neither: a broken link, a device, a pipe.
    Other,
    /// What the entry is cannot be found out, for the reason given: in a
    /// directory that can be listed and not searched, say. A caller that
    /// would have read the entry fails, and does not pass over it.
    Uninspected(io::ErrorKind),
}

/// The whole storage interface: the reads, and the conditional write.
pub trait Storage: ReadText {
    /// What the implementation compares to decide that nothing the core
    /// computed from has changed.
    type State: Clone;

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
    /// The files are written together or not at all, as far as the
    /// implementation can make it so: a write that fails after some of them
    /// were written puts those back as they were. A file is put back only
    /// while it still holds what this write gave it: one that something
    /// else has changed since is left as it was found. What is not put
    /// back is named, with which of the two it is ([`WriteError::Left`]).
    ///
    /// # Errors
    ///
    /// Returns [`WriteError::Changed`] when the storage no longer matches
    /// `state`; nothing is written then. Returns [`WriteError::Locked`] or
    /// [`WriteError::Io`] when the storage cannot be locked, checked or
    /// written; nothing of the write remains then either. Returns
    /// [`WriteError::Left`] when it could not be written and what had been
    /// written before the failure could not all be put back. Returns
    /// [`WriteError::Refused`] when a file that must stay under a directory
    /// ([`FileWrite::within`]) would not; nothing of the write remains
    /// then.
    fn write(&self, state: &Self::State, files: &[FileWrite<'_>]) -> Result<(), WriteError>;

    /// Takes into `state` what `read`, made through this storage, found, as
    /// a read is taken into the state of the storage itself: the first
    /// reading of a path is kept, and a later one that differs makes the
    /// state one that matches nothing.
    ///
    /// This is how a state held apart from the storage — [`Pinned`] — keeps
    /// covering what an operation goes on reading through it.
    fn take_in(&self, state: &mut Self::State, read: Read<'_>);

    /// Brings `state` up to a write of `files` that just succeeded through
    /// this storage, as the storage brings its own state up to it after
    /// [`Storage::write`]: what the write itself did is taken in, and
    /// anything else found changed meanwhile makes the state one that
    /// matches nothing.
    ///
    /// This is how a state held apart from the storage — [`Pinned`] — can
    /// write again after its own write.
    fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]);
}

/// One read made through a storage, with what it found: what
/// [`Storage::take_in`] takes into a state.
#[derive(Debug, Clone, Copy)]
pub enum Read<'a> {
    /// The content of the file at `path`.
    File {
        path: &'a Path,
        outcome: &'a io::Result<Vec<u8>>,
    },
    /// The entries of the directory at `path`.
    Directory {
        path: &'a Path,
        outcome: &'a io::Result<Vec<Entry>>,
    },
}

/// One file to write: its path and its whole new content, and the
/// directory the write must stay under, when it must.
#[derive(Debug, Clone, Copy)]
pub struct FileWrite<'a> {
    pub path: &'a Path,
    pub content: &'a [u8],
    /// The directory the file is written under through no link, or `None`
    /// for a file that is written wherever its path leads, a symbolic link
    /// written through.
    ///
    /// With a directory, `path` is that directory followed by names alone,
    /// none of them `.git`, and the storage holds the file to it at the
    /// moment it replaces it, in the one step the write is: no name below
    /// the directory is a link then, the file itself included, and the
    /// file that is replaced is the one of that name under the directory.
    /// Each directory on the way must also be itself when it is resolved,
    /// and not another directory, of the project or outside it. A file that
    /// is not held so is not written, and the write fails with
    /// [`WriteError::Refused`]. It is for a write whose path comes from
    /// somewhere the writer does not trust: a link inside a project could
    /// take the write anywhere the process may write.
    ///
    /// What is held is the path, looked at by name, and not a directory
    /// kept open. Two things follow, which only operations relative to an
    /// open directory that follow no link would close, and the standard
    /// library has none:
    ///
    /// - The destination that is replaced: a directory on the way that is
    ///   swapped for a link between the last look at the path and the
    ///   rename that follows it at once takes the rename where the link
    ///   leads. A link put at the file's own name then is replaced, not
    ///   followed.
    /// - The staging file, which holds the new content before the rename:
    ///   it is created by its path too, after a look of its own, so a
    ///   directory swapped between that look and its creation has it
    ///   created, and written, where the link leads. The look before the
    ///   rename then refuses the write, and the staging file is removed
    ///   when its name still leads to it; when it does not, the write
    ///   fails with [`WriteError::Left`], naming it, and not as one that
    ///   left nothing.
    pub within: Option<&'a Path>,
}

/// A storage whose state is held at what had been read when the value was
/// made, and at what is read through it afterwards: every write through it
/// is conditional on that, whatever else is read or written through the
/// underlying storage meanwhile.
///
/// An operation that checks and then writes makes one after its checks and
/// writes through it. A storage keeps one state for everything read through
/// it, and takes in what any writer writes through it; without this, a
/// record another operation writes through the same storage between the
/// check and the write would become part of the state the write is
/// conditional on, and go unnoticed.
///
/// What the operation reads through it after that — a source it builds the
/// view of a new block from, the values files it renders it with, a stored
/// view it validates — is taken in too: a file that reads otherwise than it
/// did, even one that is put back before the write, makes the write answer
/// that the project changed, so a record never names a view of content the
/// write does not commit.
#[derive(Debug)]
pub struct Pinned<'a, S: Storage> {
    storage: &'a S,
    state: Mutex<S::State>,
}

impl<'a, S: Storage> Pinned<'a, S> {
    /// `storage`, with its state held at what has been read through it so
    /// far.
    #[must_use]
    pub fn new(storage: &'a S) -> Self {
        Self {
            storage,
            state: Mutex::new(storage.state()),
        }
    }

    fn held(&self) -> MutexGuard<'_, S::State> {
        // A plain record of reads, as the state of a storage is.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<S: Storage> ReadText for Pinned<'_, S> {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let outcome = self.storage.read(path);
        self.storage.take_in(
            &mut self.held(),
            Read::File {
                path,
                outcome: &outcome,
            },
        );
        outcome
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let outcome = self.storage.read_up_to(path, limit);
        // A file cut short is not what the file holds: it is not noted.
        if !outcome.as_ref().is_ok_and(|content| content.len() >= limit) {
            self.storage.take_in(
                &mut self.held(),
                Read::File {
                    path,
                    outcome: &outcome,
                },
            );
        }
        outcome
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let outcome = self.storage.list(dir);
        self.storage.take_in(
            &mut self.held(),
            Read::Directory {
                path: dir,
                outcome: &outcome,
            },
        );
        outcome
    }

    fn is_file(&self, path: &Path) -> bool {
        self.storage.is_file(path)
    }

    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        self.storage.real_path(path)
    }

    fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
        self.storage.committed(project, paths)
    }

    fn committed_since(
        &self,
        project: &Path,
        paths: &[&Path],
        since: &str,
        each: &mut dyn FnMut(Step),
    ) -> Result<Ends, RangeError> {
        self.storage.committed_since(project, paths, since, each)
    }

    fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
        self.storage.added_lines(project, file)
    }

    fn files_at(
        &self,
        project: &Path,
        dir: &Path,
        commit: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
        self.storage.files_at(project, dir, commit)
    }

    fn tree_at(&self, project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
        self.storage.tree_at(project, paths, commit)
    }

    fn tree_at_within(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
        limit: usize,
    ) -> Result<Tree, Unread> {
        self.storage.tree_at_within(project, paths, commit, limit)
    }
}

impl<S: Storage> Storage for Pinned<'_, S> {
    type State = S::State;

    fn state(&self) -> S::State {
        self.held().clone()
    }

    /// Writes through the underlying storage and, when that succeeds, takes
    /// the write into the held state, so that the same value can write
    /// again. Only this write is taken in: the state of the underlying
    /// storage, which may hold what another operation wrote meanwhile, is
    /// not.
    fn write(&self, state: &S::State, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.storage.write(state, files)?;
        self.storage.take_in_written(&mut self.held(), files);
        Ok(())
    }

    fn take_in(&self, state: &mut S::State, read: Read<'_>) {
        self.storage.take_in(state, read);
    }

    fn take_in_written(&self, state: &mut S::State, files: &[FileWrite<'_>]) {
        self.storage.take_in_written(state, files);
    }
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
    /// A file that is written under a directory through no link
    /// ([`FileWrite::within`]) is not there when it is to be replaced: its
    /// path leaves the directory, goes into `.git`, or goes through a link.
    /// Nothing of the write remains: what had been written before was put
    /// back.
    #[error("{reason}; nothing was written")]
    Refused {
        /// The file that was not written, by the path the write named.
        path: PathBuf,
        /// Why, naming what stands in the way.
        reason: String,
    },
    /// The storage could not be locked, checked or written. Nothing of the
    /// write remains: what had been written before the failure was put
    /// back.
    #[error("failed to write {}: {source}; nothing was written", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// The storage could not be written, and not everything that had been
    /// written before the failure was put back. The files of `left` hold
    /// what this write gave them, which was read and compared; those of
    /// `changed` hold what something else gave them after this write did;
    /// those of `unread` could not be read, so what they hold is not known.
    /// The others of the write are as they were before it.
    #[error(
        "failed to write {}: {source}; {}",
        path.display(),
        not_put_back(left, changed, unread)
    )]
    Left {
        /// The file that could not be written.
        path: PathBuf,
        #[source]
        source: io::Error,
        /// The files that hold what this write gave them and could not be
        /// put back, and a staging file of the write that could not be
        /// removed after it failed.
        left: Vec<PathBuf>,
        /// The files that were written, were then changed by something that
        /// is not this write, and were left as they were found.
        changed: Vec<PathBuf>,
        /// The files that were written and could not be read afterwards:
        /// they may hold what this write gave them, or something else.
        unread: Vec<PathBuf>,
    },
}

/// What a write that was not all put back says of the files it left: those
/// it could not put back, those something else had changed meanwhile, and
/// those it could not read to tell.
#[must_use]
pub fn not_put_back(left: &[PathBuf], changed: &[PathBuf], unread: &[PathBuf]) -> String {
    let named = |paths: &[PathBuf]| {
        paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut said = Vec::new();
    if !left.is_empty() {
        said.push(format!(
            "what was written before could not all be put back, and these are left as this \
             write made them: {}",
            named(left)
        ));
    }
    let start = |said: &[String]| {
        if said.is_empty() {
            "what was written before was not all put back: these"
        } else {
            "these"
        }
    };
    if !changed.is_empty() {
        said.push(format!(
            "{} were changed by something else meanwhile and are left as found: {}",
            start(&said),
            named(changed)
        ));
    }
    if !unread.is_empty() {
        said.push(format!(
            "{} could not be read, and may or may not be as this write made them: {}",
            start(&said),
            named(unread)
        ));
    }
    said.join("; ")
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

    /// The first path that was read twice with different results, or that a
    /// write found changed by someone else; none while every path read gave
    /// one result.
    #[must_use]
    pub fn changed(&self) -> Option<&Path> {
        self.inconsistent.as_deref()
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

    /// Notes what `read` found, as [`ReadState::saw_file`] and
    /// [`ReadState::saw_directory`] do.
    fn take_in(&mut self, read: Read<'_>) {
        match read {
            Read::File { path, outcome } => self.saw_file(path, outcome),
            Read::Directory { path, outcome } => self.saw_directory(path, outcome),
        }
    }

    /// Makes the state one that matches nothing, naming `path` as what
    /// differs: for a value whose own write left the disk in a state it
    /// does not remember.
    fn spoil(&mut self, path: &Path) {
        self.inconsistent.get_or_insert_with(|| path.to_owned());
    }

    /// Whether the file at `path` still holds what this state saw of it,
    /// `content` being what it holds now, or `None` when it is not there. A
    /// file the state does not cover holds whatever it holds.
    fn still(&self, path: &Path, content: Option<&[u8]>) -> bool {
        let now: Seen<ContentDigest> = match content {
            Some(content) => Seen::Present(Sha256::digest(content).into()),
            None => Seen::Absent,
        };
        self.files.get(path).is_none_or(|seen| *seen == now)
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

/// A [`ReadState`] as it travels to a page and back: what a page that
/// computes in a browser was handed, and what its write is conditional on.
///
/// Paths are relative to a root — the project's directory — and written with
/// `/`; the root itself is `""`. A file is the lowercase hexadecimal SHA-256
/// of what was read, or `null` when nothing was there; a directory is the
/// entries it listed, by name and kind, or `null` when it was not there.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireState {
    pub files: BTreeMap<String, Option<String>>,
    pub directories: BTreeMap<String, Option<Vec<WireEntry>>>,
    /// The first path read twice with different results, when there is one:
    /// a state that matches nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inconsistent: Option<String>,
    /// What of the reading cannot be written here — a path outside the
    /// root, a name that is not UTF-8 — when there is something: such a
    /// state makes no write, and says why ([`WireStateError::Unrepresentable`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unrepresentable: Option<String>,
}

/// One entry of a listed directory in a [`WireState`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireEntry {
    pub name: String,
    /// `file`, `directory`, `other`, or `uninspected` for an entry whose
    /// kind could not be found out.
    pub kind: String,
}

/// Why a [`WireState`] does not make a [`ReadState`] under a root.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireStateError {
    #[error("`{0}` is not a path inside the project, written with `/`")]
    Outside(String),
    #[error("`{0}` is not the SHA-256 of a file in lowercase hexadecimal")]
    Digest(String),
    #[error("`{0}` is not a kind of directory entry")]
    Kind(String),
    #[error("`{0}` is not the name of one directory entry")]
    Name(String),
    #[error("the reading cannot be told to a page: {0}; nothing can be written from it")]
    Unrepresentable(String),
}

/// `path` relative to `root`, written with `/`; `None` outside `root` or
/// when a name is not UTF-8.
fn wire_path(root: &Path, path: &Path) -> Option<String> {
    let below = path.strip_prefix(root).ok()?;
    let names: Option<Vec<&str>> = below
        .components()
        .map(|component| match component {
            std::path::Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    Some(names?.join("/"))
}

/// The path under `root` that `wire`, relative and written with `/`, names;
/// `""` is `root` itself.
///
/// # Errors
///
/// Returns [`WireStateError::Outside`] when `wire` is absolute, names `.`
/// or `..`, or has an empty name.
pub fn path_under(root: &Path, wire: &str) -> Result<PathBuf, WireStateError> {
    let mut path = root.to_path_buf();
    if wire.is_empty() {
        return Ok(path);
    }
    for name in wire.split('/') {
        let mut components = Path::new(name).components();
        match (components.next(), components.next()) {
            (Some(std::path::Component::Normal(part)), None) if part == name => path.push(part),
            _ => return Err(WireStateError::Outside(wire.to_owned())),
        }
    }
    Ok(path)
}

fn hex_of(digest: &ContentDigest) -> String {
    digest
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;
            // Writing to a `String` cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn digest_of(hex: &str) -> Option<ContentDigest> {
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, pair) in hex.as_bytes().chunks(2).enumerate() {
        let text = std::str::from_utf8(pair).ok()?;
        digest[index] = u8::from_str_radix(text, 16).ok()?;
    }
    Some(digest)
}

const fn kind_name(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::File => "file",
        EntryKind::Directory => "directory",
        EntryKind::Other => "other",
        EntryKind::Uninspected(_) => "uninspected",
    }
}

impl ReadState {
    /// This state as it travels to a page, with paths relative to `root`.
    /// What cannot travel — a path outside `root`, a name that is not
    /// UTF-8 — is not dropped: the state then says so in `unrepresentable`,
    /// and makes no write ([`ReadState::from_wire`]), since one that left it
    /// out would check less than was read.
    #[must_use]
    pub fn to_wire(&self, root: &Path) -> WireState {
        let mut unrepresentable: Option<String> = None;
        let mut note = |what: String| {
            unrepresentable.get_or_insert(what);
        };
        let mut files = BTreeMap::new();
        for (path, seen) in &self.files {
            let digest = match seen {
                Seen::Present(digest) => Some(hex_of(digest)),
                Seen::Absent => None,
            };
            match wire_path(root, path) {
                Some(name) => {
                    files.insert(name, digest);
                }
                None => note(format!(
                    "{} is not a UTF-8 path inside the project",
                    path.display()
                )),
            }
        }
        let mut directories = BTreeMap::new();
        for (dir, seen) in &self.directories {
            let entries = match seen {
                Seen::Present(entries) => {
                    let mut listed = Vec::new();
                    for entry in entries {
                        match entry.path.file_name().and_then(|name| name.to_str()) {
                            Some(name) => listed.push(WireEntry {
                                name: name.to_owned(),
                                kind: kind_name(entry.kind).to_owned(),
                            }),
                            None => {
                                note(format!("the name of {} is not UTF-8", entry.path.display()));
                            }
                        }
                    }
                    Some(listed)
                }
                Seen::Absent => None,
            };
            match wire_path(root, dir) {
                Some(name) => {
                    directories.insert(name, entries);
                }
                None => note(format!(
                    "{} is not a UTF-8 path inside the project",
                    dir.display()
                )),
            }
        }
        let inconsistent = self.inconsistent.as_ref().map(|path| {
            wire_path(root, path).unwrap_or_else(|| {
                note(format!(
                    "{} is not a UTF-8 path inside the project",
                    path.display()
                ));
                String::new()
            })
        });
        WireState {
            files,
            directories,
            inconsistent,
            unrepresentable,
        }
    }

    /// The state `wire` describes, with its paths under `root`.
    ///
    /// An entry whose kind could not be found out comes back as one whose
    /// kind is still not known, which no listing matches: a write on it
    /// answers that the project changed, as a write that cannot tell does.
    ///
    /// # Errors
    ///
    /// Returns the first [`WireStateError`] found.
    pub fn from_wire(wire: &WireState, root: &Path) -> Result<Self, WireStateError> {
        if let Some(what) = &wire.unrepresentable {
            return Err(WireStateError::Unrepresentable(what.clone()));
        }
        let mut state = Self::default();
        for (path, digest) in &wire.files {
            let seen = match digest {
                Some(hex) => Seen::Present(
                    digest_of(hex).ok_or_else(|| WireStateError::Digest(hex.clone()))?,
                ),
                None => Seen::Absent,
            };
            state.files.insert(path_under(root, path)?, seen);
        }
        for (dir, entries) in &wire.directories {
            let dir_path = path_under(root, dir)?;
            let seen = match entries {
                Some(entries) => {
                    let mut set = BTreeSet::new();
                    for entry in entries {
                        let kind = match entry.kind.as_str() {
                            "file" => EntryKind::File,
                            "directory" => EntryKind::Directory,
                            "other" => EntryKind::Other,
                            "uninspected" => EntryKind::Uninspected(io::ErrorKind::Other),
                            _ => return Err(WireStateError::Kind(entry.kind.clone())),
                        };
                        let named = path_under(&dir_path, &entry.name)?;
                        if named.parent() != Some(dir_path.as_path()) {
                            return Err(WireStateError::Name(entry.name.clone()));
                        }
                        set.insert(Entry { path: named, kind });
                    }
                    Seen::Present(set)
                }
                None => Seen::Absent,
            };
            state.directories.insert(dir_path, seen);
        }
        if let Some(path) = &wire.inconsistent {
            state.inconsistent = Some(path_under(root, path)?);
        }
        Ok(state)
    }

    /// Whether the file at `path` still holds what this state saw of it,
    /// `content` being what it holds now, or `None` when it is not there. A
    /// file the state does not cover holds whatever it holds.
    #[must_use]
    pub fn still_holds(&self, path: &Path, content: Option<&[u8]>) -> bool {
        self.still(path, content)
    }

    /// Whether this state saw the file at `path`, there or not.
    #[must_use]
    pub fn observed(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }

    /// Whether a write of the file at `path` is conditional on this state:
    /// the state says what the file held; or, for a file that was not read,
    /// a directory above it was listed and the file was not there — a file
    /// created there since makes that listing change. A file that was there
    /// and whose bytes were not read is not covered: a listing does not
    /// change when a file's bytes do, so a write would replace bytes the
    /// reading never saw.
    #[must_use]
    pub fn covers(&self, path: &Path) -> bool {
        if self.files.contains_key(path) {
            return true;
        }
        path.ancestors()
            .skip(1)
            .any(|dir| match self.directories.get(dir) {
                Some(Seen::Absent) => true,
                // By name, whatever the entry was: a name listed as a pipe
                // or as anything else is there, and the file is not absent.
                Some(Seen::Present(entries)) => entry_towards(dir, path)
                    .is_some_and(|towards| !entries.iter().any(|entry| entry.path == towards.path)),
                None => false,
            })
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

/// The bytes of the regular file at `path`, read from the file opened
/// there: a pipe or a device is opened without waiting for a writer, and is
/// refused as what it is, never read; a directory is refused as one. With
/// `follow_last` false, a link at the last name is refused too.
///
/// # Errors
///
/// Returns the failure to open or read the file, an
/// [`io::ErrorKind::IsADirectory`] error for a directory, and an
/// [`io::ErrorKind::InvalidInput`] error for anything else that is not a
/// regular file.
pub fn read_regular(path: &Path, follow_last: bool) -> io::Result<Vec<u8>> {
    read_regular_up_to(path, follow_last, None)
}

/// [`read_regular`], reading no more than `limit` bytes when one is given:
/// a file that grows while it is read is still not read past it.
///
/// # Errors
///
/// As [`read_regular`].
pub fn read_regular_up_to(
    path: &Path,
    follow_last: bool,
    limit: Option<usize>,
) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let nofollow = if follow_last { 0 } else { O_NOFOLLOW };
        options.custom_flags(O_NONBLOCK | nofollow);
    }
    #[cfg(not(unix))]
    let _ = follow_last;
    let mut file = options.open(path)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "Is a directory",
        ));
    }
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let size = usize::try_from(metadata.len()).unwrap_or(0);
    let mut bytes = Vec::with_capacity(limit.map_or(size, |limit| size.min(limit)));
    match limit {
        Some(limit) => {
            let limit = u64::try_from(limit).unwrap_or(u64::MAX);
            file.take(limit).read_to_end(&mut bytes)?;
        }
        None => {
            file.read_to_end(&mut bytes)?;
        }
    }
    Ok(bytes)
}

/// `O_NONBLOCK`, which the standard library does not name: opening a pipe
/// for reading with it returns at once, whether or not a writer is there.
#[cfg(unix)]
const O_NONBLOCK: i32 = if cfg!(any(target_os = "linux", target_os = "android")) {
    0o4000
} else {
    0x0004
};

/// `O_NOFOLLOW`, which the standard library does not name either.
#[cfg(unix)]
const O_NOFOLLOW: i32 = if cfg!(any(target_os = "linux", target_os = "android")) {
    0o400_000
} else {
    0x0100
};

/// The working tree, read as it is and never written: what
/// [`crate::project::load_project`] and the other read-only operations read
/// through.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskText;

impl ReadText for DiskText {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        read_regular(path, true)
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        read_regular_up_to(path, true, Some(limit))
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            // `fs::metadata` follows links, as `Path::is_dir` does.
            // A link that leads nowhere is not there to inspect; any other
            // failure leaves what the entry is unknown.
            let kind = match fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => EntryKind::Directory,
                Ok(metadata) if metadata.is_file() => EntryKind::File,
                Ok(_) => EntryKind::Other,
                Err(error) if error.kind() == io::ErrorKind::NotFound => EntryKind::Other,
                Err(error) => EntryKind::Uninspected(error.kind()),
            };
            // A working tree's own lock is not one of the project's files,
            // and neither is a file a write is being staged in: one that
            // comes and goes while another writer works is no change. A
            // directory is never either of them, whatever it is called, so
            // it stays in sight of whoever rejects directories.
            let internal = path
                .file_name()
                .is_some_and(|name| name == LOCK_FILE || is_staging_name(name));
            if internal && kind != EntryKind::Directory {
                continue;
            }
            entries.push(Entry { path, kind });
        }
        Ok(entries)
    }

    fn is_file(&self, path: &Path) -> bool {
        // The entry is looked at and not opened.
        fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
    }

    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        destination_of(path)
    }

    fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
        git::committed(project, paths)
    }

    fn committed_since(
        &self,
        project: &Path,
        paths: &[&Path],
        since: &str,
        each: &mut dyn FnMut(Step),
    ) -> Result<Ends, RangeError> {
        git::committed_since(project, paths, since, each)
    }

    fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
        git::added_lines(project, file)
    }

    fn files_at(
        &self,
        project: &Path,
        dir: &Path,
        commit: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
        git::files_at(project, dir, commit)
    }

    fn tree_at(&self, project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
        git::tree_at(project, paths, commit)
    }

    fn tree_at_within(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
        limit: usize,
    ) -> Result<Tree, Unread> {
        git::tree_at_within(project, paths, commit, limit)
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
/// # What a write guarantees, and where that stops
///
/// The same two lists as `docs/en/design/spec.md`, Project layout, Writes to
/// a working tree: what is said here is said there, and nowhere else.
///
/// Guarantees:
///
/// - One inka at a time writes to a project. Every write takes an exclusive
///   advisory lock of the operating system ([`std::fs::File::try_lock`]) on
///   the file [`LOCK_FILE`] in the project root, which is created if absent
///   and stays there. A writer that finds the lock held tries again for up
///   to five seconds and then gives up with [`WriteError::Locked`]. The lock
///   goes when the file handle closes, so a writer that is killed leaves
///   nothing that stops the next one.
/// - A write is conditional on what was read. Under the lock, everything
///   the state covers is read again, and nothing is written when any of it
///   differs ([`WriteError::Changed`]).
/// - Each file is replaced whole: it is written to a staging file beside it
///   and renamed over it, so a reader, or a crash, sees the old content or
///   the new and never a part of either. The staging file is created under
///   a short name nothing has, with the permissions of the file it replaces
///   before any content is in it, and a listing leaves it out as it does
///   the lock file. A file that exists and cannot be written is not
///   replaced. On Unix the staging file is given the group of the file it
///   replaces; when it cannot be, nothing is replaced and the write fails
///   with why ([`WriteError::Io`]).
/// - A file about to be replaced is held once more to what was read, just
///   before it is replaced.
/// - A write of several files that fails is put back, under the same lock:
///   the files replaced so far get their content back, last first, and one
///   that did not exist is removed. The write then fails with nothing of it
///   remaining ([`WriteError::Io`]). What could not be put back is named
///   ([`WriteError::Left`]), each file as one of three: left as this write
///   made it, which was read and compared; changed by something else
///   meanwhile and left as found; or unreadable, so that what it holds is
///   not known.
/// - A destination is resolved once, when its file is about to be replaced:
///   a symbolic link is written through, and what it leads to is named by
///   its real path. The write reads, compares, replaces and puts back that
///   destination and follows no link again. Two paths to one file are one
///   destination.
/// - A file a write names the directory of ([`FileWrite::within`]) stays
///   under that directory, through no link. Under the lock, when the file
///   is about to be replaced, its path is held to that: it is the
///   directory followed by names alone, none of them `.git`, and none of
///   them — the file's own included — is a symbolic link. Each directory
///   on the way, when it is resolved, is itself and no other directory,
///   inside the root or outside it. Its destination is that name under the
///   real path of the directory, and no link is resolved for it. This is
///   looked at before the content of the file is compared, before a
///   directory is made or a staging file created for it, and again as the
///   last thing before the rename, and in the same way before the file is
///   put back. A file that is not so is not written, and the write fails
///   ([`WriteError::Refused`]) with nothing of it remaining.
/// - The directories a write created are removed when it is put back, while
///   they are empty: the tree then reads as it did, and the same write can
///   be tried again through the same value.
/// - A write that has answered that it succeeded is durable: the content of
///   each file is synced before it is renamed into place, and each
///   directory in which the write changed an entry is synced, once, before
///   the write answers. Nothing is promised of a write that has not
///   answered yet. A directory that cannot be synced fails the write, which
///   is put back.
///   Windows offers no sync of a directory; there a rename is as durable as
///   the file system's journal makes it.
///
/// Limits:
///
/// - A program that takes no lock — an editor, `git checkout` — can change
///   a file between the last comparison of it and the rename that follows,
///   when the file is replaced and when it is put back. That change is
///   lost.
/// - Files a write only depends on — values files, other argument files,
///   the listings of directories — are compared when the write starts, and
///   not again.
/// - After [`WriteError::Left`] the value is spent: the disk is not what it
///   remembers, and every later write through it is refused as
///   [`WriteError::Changed`], whatever state the caller hands over — one
///   taken before the failure too. The project is read again with a new
///   value.
/// - A crash or a loss of power in the middle of a write, or of the putting
///   back, can leave the write partly applied or partly put back. Which
///   replacements survive is not promised: the directories are synced after
///   the last replacement, so one that was already visible may be gone
///   afterwards. Staging files may
///   remain: they are named `.inka-<process>-<number>.inka-tmp`, readers
///   ignore them, and they can be deleted while no inka is running.
/// - Two names for one file through a hard link are two destinations.
///   Replacing one gives that name a file of its own and leaves the other
///   name with the old content; a write of both replaces each, and they are
///   two files from then on.
/// - A file that is put back is a new file with the old content and mode,
///   and on Unix the old group. Its owner, extended attributes and times are
///   not restored.
/// - A directory on the way to a file that is replaced by a link while a
///   write runs leads the write elsewhere: a destination is a path, not an
///   open file. For a file that stays under a directory
///   ([`FileWrite::within`]) two things are left of that, both between a
///   look at its path and the step that follows it at once. The file that
///   is replaced: a directory swapped after the last look takes the rename
///   where the link leads, while a link put in the place of the file
///   itself then is replaced by the file, and not followed. The staging
///   file: a directory swapped after the look before it is created has
///   the new content written where the link leads; the write is then
///   refused before the rename, and a staging file its name no longer
///   leads to is named as left ([`WriteError::Left`]). Only operations
///   relative to a directory that is held open, following no link, would
///   close the two, and the standard library does not offer them.
/// - A link through a path that does not exist and has `..` in it may not
///   be recognised as the same destination as another spelling of it.
/// - A file read under one path and written under another is not held to
///   what was read.
/// - The lock is as good as the file system's: where advisory locks are not
///   supported the write fails, and a network file system excludes only as
///   far as it honours them. The lock is one project's: two project roots
///   that reach the same file — through a symbolic link, say — take
///   different locks and do not exclude each other, so a record one of them
///   appends to that file can be lost to the other's write.
/// - On Windows a file that another program holds open in a way that
///   forbids replacing it is not replaced: the write fails with that file
///   as it was.
#[derive(Debug)]
pub struct WorkingTree {
    root: PathBuf,
    seen: Mutex<ReadState>,
    patience: Duration,
    /// Set when a write through this value left files behind, to the first
    /// of them: the value is spent, and writes no more.
    spent: Mutex<Option<PathBuf>>,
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
            spent: Mutex::new(None),
        }
    }

    fn seen(&self) -> MutexGuard<'_, ReadState> {
        // The state is a plain record of reads: a panic elsewhere cannot
        // have left it half-updated in a way that matters.
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn spent(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.spent.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ReadText for WorkingTree {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let outcome = DiskText.read(path);
        self.seen().saw_file(path, &outcome);
        outcome
    }

    fn read_up_to(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let outcome = DiskText.read_up_to(path, limit);
        // A file cut short is not what the file holds: it is not noted.
        if !outcome.as_ref().is_ok_and(|content| content.len() >= limit) {
            self.seen().saw_file(path, &outcome);
        }
        outcome
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let outcome = DiskText.list(dir);
        self.seen().saw_directory(dir, &outcome);
        outcome
    }

    /// The history is not part of the state a write is conditional on: a
    /// commit changes no file of the working tree.
    fn is_file(&self, path: &Path) -> bool {
        // The entry is looked at and not opened.
        fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
    }

    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        destination_of(path)
    }

    fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
        git::committed(project, paths)
    }

    fn committed_since(
        &self,
        project: &Path,
        paths: &[&Path],
        since: &str,
        each: &mut dyn FnMut(Step),
    ) -> Result<Ends, RangeError> {
        git::committed_since(project, paths, since, each)
    }

    fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
        git::added_lines(project, file)
    }

    fn files_at(
        &self,
        project: &Path,
        dir: &Path,
        commit: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
        git::files_at(project, dir, commit)
    }

    fn tree_at(&self, project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
        git::tree_at(project, paths, commit)
    }

    fn tree_at_within(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
        limit: usize,
    ) -> Result<Tree, Unread> {
        git::tree_at_within(project, paths, commit, limit)
    }
}

impl Storage for WorkingTree {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.seen().clone()
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        self.write_on(state, files, &Disk)
    }

    fn take_in(&self, state: &mut ReadState, read: Read<'_>) {
        state.take_in(read);
    }

    fn take_in_written(&self, state: &mut ReadState, files: &[FileWrite<'_>]) {
        state.wrote(files, &DiskText);
    }
}

impl WorkingTree {
    /// [`Storage::write`], with the replacing done by `on`.
    fn write_on(
        &self,
        state: &ReadState,
        files: &[FileWrite<'_>],
        on: &dyn Replacing,
    ) -> Result<(), WriteError> {
        let _lock = Lock::acquire(self.root.join(LOCK_FILE), self.patience)?;
        // Before the condition that was handed over: a value that is spent
        // writes nothing, whatever state the caller holds — one taken
        // before the write that spent it is of a disk that is no more.
        if let Some(path) = self.spent().clone() {
            return Err(WriteError::Changed { path });
        }
        if let Some(path) = state.first_change(&DiskText) {
            return Err(WriteError::Changed { path });
        }
        // What the tree remembers of the disk is brought up to the write
        // only when all of it is there: after a write that was put back,
        // the disk is what it remembers already.
        match replace_as_read(files, on, Some(state)) {
            Ok(()) => {
                self.seen().wrote(files, &DiskText);
                Ok(())
            }
            Err(error) => {
                // A write that left files behind has left the disk as this
                // value does not remember it. The value is one reading, and
                // that reading is over: every later write through it is
                // refused as one on a project that changed, and the project
                // is read again with a new value.
                if let WriteError::Left {
                    left,
                    changed,
                    unread,
                    ..
                } = &error
                    && let Some(path) = left.iter().chain(changed).chain(unread).next()
                {
                    self.seen().spoil(path);
                    self.spent().get_or_insert_with(|| path.clone());
                }
                Err(error)
            }
        }
    }
}

/// What replacing files is made of, so that each step can be made to fail
/// where a test needs it to.
trait Replacing {
    /// The destination of a write to `path`: see [`destination_of`].
    fn resolved(&self, path: &Path) -> io::Result<PathBuf>;
    /// The content of `destination`, or `None` when there is none. `path`
    /// is the path the write named it by.
    fn before(&self, path: &Path, destination: &Path) -> io::Result<Option<Vec<u8>>>;
    /// Replaces the content of `destination` with that of `file`,
    /// atomically, and returns the directories it had to create for it,
    /// outermost first.
    fn replace(&self, file: &FileWrite<'_>, destination: &Path)
    -> Result<Vec<PathBuf>, WriteError>;
    /// Removes `destination`; one that is not there is removed.
    fn remove(&self, path: &Path, destination: &Path) -> io::Result<()>;
    /// Removes the directory at `path` when it is empty; one that is not
    /// is left, and nothing is said.
    fn remove_empty_directory(&self, path: &Path);
    /// Makes durable what was done to the entries of the directory at
    /// `path`: the renames, the removals and the directories made in it.
    fn sync_directory(&self, path: &Path) -> io::Result<()>;
}

/// The files of the disk.
struct Disk;

impl Replacing for Disk {
    fn resolved(&self, path: &Path) -> io::Result<PathBuf> {
        destination_of(path)
    }

    fn before(&self, _: &Path, destination: &Path) -> io::Result<Option<Vec<u8>>> {
        // Read without waiting: a destination swapped for a pipe since it
        // was checked is refused, not waited on with the lock held.
        match read_regular(destination, true) {
            Ok(content) => Ok(Some(content)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn replace(
        &self,
        file: &FileWrite<'_>,
        destination: &Path,
    ) -> Result<Vec<PathBuf>, WriteError> {
        replace(file, destination)
    }

    fn remove(&self, _: &Path, destination: &Path) -> io::Result<()> {
        match fs::remove_file(destination) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn remove_empty_directory(&self, path: &Path) {
        // Only an empty directory is removed by this call.
        let _ = fs::remove_dir(path);
    }

    fn sync_directory(&self, path: &Path) -> io::Result<()> {
        sync_directory(path)
    }
}

/// Asks the operating system to write the directory at `path` to the disk,
/// so that a file renamed into it, or removed from it, is so after a loss
/// of power as well.
///
/// The content of a file is synced before it is renamed into place; the
/// rename itself is an entry of the directory, and is durable only once the
/// directory is. On Unix that is an `fsync` of the directory. On Windows a
/// directory cannot be opened for it through the standard library, and
/// nothing is done: there the rename is as durable as the file system's own
/// journal makes it.
fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // Opened without waiting, as every read of a write is: a directory
        // swapped for a pipe is refused, not waited on with the lock held.
        let directory = fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK)
            .open(path)?;
        if !directory.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "not a directory",
            ));
        }
        directory.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Replaces each of `files` in the order given, or none of them: when one
/// cannot be replaced, those replaced before it are put back as they were,
/// last first — the content a file had, or its absence.
///
/// # Errors
///
/// Returns the failure of the file that could not be replaced, as
/// [`WriteError::Io`] when everything before it was put back, and as
/// [`WriteError::Left`], naming what was not, otherwise.
#[cfg(test)]
fn replace_all(files: &[FileWrite<'_>], on: &dyn Replacing) -> Result<(), WriteError> {
    replace_as_read(files, on, None)
}

/// As [`replace_all`] says, with each file held to `state` once more just
/// before it is replaced: what it holds then is read anyway, to be put back
/// if a later file fails, and a file `state` covers that no longer holds
/// what was read is not replaced. The write then fails as one whose
/// condition does not hold, with what was replaced before put back.
///
/// The condition was checked for everything when the write began. This
/// narrows, for each file that is replaced, the time in which a program
/// that is not inka can change it unseen — an editor that saves the source
/// a defeater is being written into — from the whole of the write to what
/// lies between this read and the rename.
fn replace_as_read(
    files: &[FileWrite<'_>],
    on: &dyn Replacing,
    state: Option<&ReadState>,
) -> Result<(), WriteError> {
    let mut replaced: Vec<Replaced<'_, '_>> = Vec::new();
    for file in files {
        match replace_one(file, &replaced, on, state) {
            Ok(done) => replaced.push(done),
            Err(error) => return Err(put_back(&replaced, error, on)),
        }
    }
    // The write answers that it is done only when it is durable: each
    // directory an entry of which it changed is synced, once. One that
    // cannot be is a write that failed, and is put back like any other.
    for directory in touched(&replaced) {
        if let Err(source) = on.sync_directory(&directory) {
            let error = WriteError::Io {
                path: directory,
                source,
            };
            return Err(put_back(&replaced, error, on));
        }
    }
    Ok(())
}

/// The directories an entry of which the replacements of `replaced`
/// changed, each once, in the order they were first touched: the directory
/// of each destination, and the directory each directory that was created
/// was created in.
fn touched(replaced: &[Replaced<'_, '_>]) -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = Vec::new();
    let parents = replaced.iter().flat_map(|written| {
        written
            .created
            .iter()
            .chain(std::iter::once(&written.destination))
            .filter_map(|path| path.parent())
    });
    for parent in parents {
        // The directory of a bare name is the one the process is in.
        let directory = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if !directories.iter().any(|known| known == directory) {
            directories.push(directory.to_owned());
        }
    }
    directories
}

/// One file a write has replaced.
struct Replaced<'f, 'c> {
    file: &'f FileWrite<'c>,
    /// The file the write landed in ([`destination_of`]): two paths that
    /// lead to one file — a symbolic link and what it points at, however
    /// either is spelled — are one destination.
    destination: PathBuf,
    /// What the destination held before.
    before: Option<Vec<u8>>,
    /// The directories that were created for it, outermost first.
    created: Vec<PathBuf>,
}

/// Replaces `file`, held to what was read of it, after `replaced`.
fn replace_one<'f, 'c>(
    file: &'f FileWrite<'c>,
    replaced: &[Replaced<'_, '_>],
    on: &dyn Replacing,
    state: Option<&ReadState>,
) -> Result<Replaced<'f, 'c>, WriteError> {
    let failed = |source| WriteError::Io {
        path: file.path.to_owned(),
        source,
    };
    let changed = || WriteError::Changed {
        path: file.path.to_owned(),
    };
    // Resolved once. From here on the destination is what is read,
    // compared, replaced and, if it comes to that, put back: the links of
    // the path are not followed a second time. A file that stays under a
    // directory is held to it here, under the lock and before its content
    // is compared, and its destination is its own name under that
    // directory: no link is resolved for it.
    let destination = match file.within {
        Some(root) => destination_within(file.path, root)?,
        None => on.resolved(file.path).map_err(failed)?,
    };
    let before = on.before(file.path, &destination).map_err(failed)?;
    // A destination this write has replaced already — the same path again,
    // or another path to the same file — holds what the write last gave
    // it, which is not what was read: it is held to that instead.
    let earlier = replaced
        .iter()
        .rev()
        .find(|earlier| earlier.destination == destination);
    let as_expected = match earlier {
        Some(earlier) => before.as_deref() == Some(earlier.file.content),
        None => state.is_none_or(|state| state.still(file.path, before.as_deref())),
    };
    if !as_expected {
        return Err(changed());
    }
    let created = on.replace(file, &destination)?;
    Ok(Replaced {
        file,
        destination,
        before,
        created,
    })
}

/// What came of putting one file back.
enum PutBack {
    /// It is as it was before the write.
    Done,
    /// It holds what the write gave it, which was read and compared, and
    /// could not be put back.
    Failed,
    /// It no longer holds what the write gave it: something else has
    /// changed it since, and it is left as it was found.
    ChangedMeanwhile,
    /// It could not be read: what it holds is not known, and it is left.
    Unread,
}

/// Puts one file back as it was before the write gave it its content —
/// while that is still what it holds.
fn put_one_back(written: &Replaced<'_, '_>, on: &dyn Replacing) -> PutBack {
    let path = written.file.path;
    // The destination that was replaced, and not what the path leads to
    // now: a link in it may have been pointed elsewhere since.
    let destination = &written.destination;
    // Compared first: what a program that is not inka saved over this
    // write is not this write's to undo.
    match on.before(path, destination) {
        Ok(Some(held)) if held == written.file.content => {}
        Ok(_) => return PutBack::ChangedMeanwhile,
        Err(_) => return PutBack::Unread,
    }
    // A file that stays under a directory is put back as it was replaced:
    // only while its destination is still under it through no link.
    let within = written.file.within;
    let restored = match &written.before {
        Some(content) => {
            let back = FileWrite {
                path,
                content,
                within,
            };
            on.replace(&back, destination).is_ok()
        }
        None => {
            within.is_none_or(|root| still_within(path, root, destination).is_ok())
                && on.remove(path, destination).is_ok()
        }
    };
    if restored {
        PutBack::Done
    } else {
        PutBack::Failed
    }
}

/// Puts back what `replaced` held before, last first, and returns the error
/// the write fails with: `error` when all of it was put back, and one that
/// names what was not otherwise. The directories the write created are
/// removed where they are empty, innermost first.
fn put_back(replaced: &[Replaced<'_, '_>], error: WriteError, on: &dyn Replacing) -> WriteError {
    // What the failing step left itself (a staging file it could not
    // remove) is left all the same, after what is not put back here.
    let own: Vec<PathBuf> = match &error {
        WriteError::Left { left, .. } => left.clone(),
        _ => Vec::new(),
    };
    let mut left: Vec<PathBuf> = Vec::new();
    let mut changed: Vec<PathBuf> = Vec::new();
    let mut unread: Vec<PathBuf> = Vec::new();
    // The destinations that were not put back. A destination replaced more
    // than once is unwound a step at a time; once a step fails, what it
    // holds is not what an earlier step gave it, and the outcome of that
    // step stands: the earlier ones are not tried, and are not taken for a
    // change by something else.
    let mut settled: Vec<&Path> = Vec::new();
    for written in replaced.iter().rev() {
        if settled.contains(&written.destination.as_path()) {
            continue;
        }
        let kept = match put_one_back(written, on) {
            PutBack::Done => continue,
            PutBack::Failed => &mut left,
            PutBack::ChangedMeanwhile => &mut changed,
            PutBack::Unread => &mut unread,
        };
        kept.push(written.file.path.to_owned());
        settled.push(&written.destination);
    }
    // A directory made for a file that is gone again is gone with it. One
    // that is not empty — a file of the write was left in it, or something
    // else put one there — stays.
    for written in replaced.iter().rev() {
        for directory in written.created.iter().rev() {
            on.remove_empty_directory(directory);
        }
    }
    // What was put back is made durable too, as far as it can be: a
    // directory that is gone again has nothing to sync, and one that cannot
    // be synced changes nothing of what the write answers — it failed.
    for directory in touched(replaced) {
        let _ = on.sync_directory(&directory);
    }
    if left.is_empty() && changed.is_empty() && unread.is_empty() {
        return error;
    }
    left.reverse();
    left.extend(own);
    changed.reverse();
    unread.reverse();
    let (path, source) = match error {
        WriteError::Io { path, source } | WriteError::Left { path, source, .. } => (path, source),
        // A file that changed after it was read, found when it was to be
        // replaced: what was not put back is named all the same.
        WriteError::Changed { path } => (path, io::Error::other("it changed after it was read")),
        // A file that would not stay under its directory, likewise.
        WriteError::Refused { path, reason } => (path, io::Error::other(reason)),
        // A file is replaced, has changed, or fails to be: no other error
        // comes of it.
        other @ WriteError::Locked { .. } => return other,
    };
    WriteError::Left {
        path,
        source,
        left,
        changed,
        unread,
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

/// Replaces the content of `destination` with that of `file` through a
/// temporary file and a rename, and returns the directories it had to
/// create for it, outermost first. When it fails, those directories are
/// removed again. `destination` is where the write lands
/// ([`destination_of`]); no link is followed here.
///
/// A file that stays under a directory ([`FileWrite::within`]) is held to
/// it once more when its content is staged, as the last thing before the
/// rename, which replaces the name it is given and follows no link at it.
fn replace(file: &FileWrite<'_>, destination: &Path) -> Result<Vec<PathBuf>, WriteError> {
    let failed = |path: &Path| {
        let path = path.to_owned();
        move |source| WriteError::Io { path, source }
    };
    let dir = destination.parent().unwrap_or(Path::new(""));
    let undo = |created: &[PathBuf]| {
        for directory in created.iter().rev() {
            let _ = fs::remove_dir(directory);
        }
    };
    let held = || match file.within {
        Some(root) => still_within(file.path, root, destination),
        None => Ok(()),
    };
    // Before anything is made for the file: no directory is created, and
    // nothing is staged, where the path no longer leads under its root.
    held()?;
    // The directories that are not there are made one at a time, outermost
    // first, and only those this call made are its own: one that something
    // else made in the meantime is there already, and is not removed.
    let mut missing: Vec<&Path> = dir
        .ancestors()
        .take_while(|ancestor| !ancestor.as_os_str().is_empty() && !ancestor.exists())
        .collect();
    missing.reverse();
    let mut created: Vec<PathBuf> = Vec::new();
    for directory in missing {
        match fs::create_dir(directory) {
            Ok(()) => created.push(directory.to_owned()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                undo(&created);
                return Err(failed(directory)(source));
            }
        }
    }

    // And again as the last thing before the staging file is created, with
    // the directories made.
    if let Err(error) = held() {
        undo(&created);
        return Err(error);
    }

    // A staging file that could not be removed after a failure holds what
    // this write gave it, and is named as left.
    let mut leftover: Option<PathBuf> = None;
    // Why the file would not stay under its directory, when that is what
    // stopped the write.
    let mut refusal: Option<WriteError> = None;
    let written = stage(destination).and_then(|(temporary, mut out)| {
        // Which file was staged, where the platform says: its name may
        // lead elsewhere by the time it is removed.
        let staged = out.metadata().ok().as_ref().and_then(identity);
        let written = (|| {
            out.write_all(file.content)?;
            out.sync_all()?;
            drop(out);
            if let Err(error) = held() {
                let said = io::Error::other(match &error {
                    WriteError::Refused { reason, .. } => reason.clone(),
                    other => other.to_string(),
                });
                refusal = Some(error);
                return Err(said);
            }
            fs::rename(&temporary, destination)
        })();
        if written.is_err() && !unstaged(&temporary, staged, file.within.is_some()) {
            leftover = Some(temporary);
        }
        written
    });
    match written {
        Ok(()) => Ok(created),
        Err(source) => {
            undo(&created);
            match leftover {
                None => Err(refusal.unwrap_or_else(|| failed(file.path)(source))),
                Some(temporary) => Err(WriteError::Left {
                    path: file.path.to_owned(),
                    source,
                    left: vec![temporary],
                    changed: Vec::new(),
                    unread: Vec::new(),
                }),
            }
        }
    }
}

/// Which file `metadata` is of, where the platform gives a file a number
/// that stays its own under whatever name it is reached: on Unix, the
/// device and the inode. `None` elsewhere.
#[cfg_attr(
    unix,
    expect(
        clippy::unnecessary_wraps,
        reason = "there is no such number on the other platforms"
    )
)]
fn identity(metadata: &fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Some((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        None
    }
}

/// Removes the staging file at `temporary` after a write that failed, and
/// says whether it is gone.
///
/// A file that is not there is gone. For a `held` file — one that stays
/// under a directory ([`FileWrite::within`]) — that is not taken for
/// granted: its directory may have been swapped since it was staged, so
/// the name must lead to the file that was `staged`, where the platform
/// can tell, and must be there to be removed. Otherwise the staging file
/// is somewhere this name does not reach, and is left.
fn unstaged(temporary: &Path, staged: Option<(u64, u64)>, held: bool) -> bool {
    if held {
        let found = fs::symlink_metadata(temporary)
            .ok()
            .map(|metadata| identity(&metadata));
        match found {
            // Not there, or another file under the name.
            None => return false,
            Some(found) if staged.is_some() && found != staged => return false,
            Some(_) => {}
        }
    }
    match fs::remove_file(temporary) {
        Ok(()) => true,
        // Created by this write, so nobody else's file is removed here.
        Err(error) => !held && error.kind() == io::ErrorKind::NotFound,
    }
}

/// The names from `root` down to `path`: `path` is `root` followed by
/// names alone, at least one, and none of them is `.git`. Otherwise, why it
/// is not. Nothing is looked at on the disk.
fn names_within<'p>(path: &'p Path, root: &Path) -> Result<Vec<&'p std::ffi::OsStr>, String> {
    let outside = || format!("{} is not inside {}", path.display(), root.display());
    let below = path.strip_prefix(root).map_err(|_| outside())?;
    let mut names = Vec::new();
    for component in below.components() {
        let Component::Normal(name) = component else {
            return Err(outside());
        };
        if name.eq_ignore_ascii_case(".git") {
            return Err(format!("{} is in a .git directory", path.display()));
        }
        names.push(name);
    }
    if names.is_empty() {
        return Err(outside());
    }
    Ok(names)
}

/// The real path of the directory a write stays under, which is trusted:
/// links on the way to it are followed.
fn real_root(path: &Path, root: &Path) -> Result<PathBuf, WriteError> {
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    fs::canonicalize(root).map_err(|source| WriteError::Io {
        path: path.to_owned(),
        source,
    })
}

/// How a directory is given its real path: [`fs::canonicalize`], and in a
/// test what the disk would answer had it been changed just then.
type Real<'a> = &'a dyn Fn(&Path) -> io::Result<PathBuf>;

/// Holds each of `names`, from `real_root` down, to what a file written
/// under a directory through no link passes, and returns where they lead:
/// the destination of the write. `path` is the path the write named the
/// file by.
///
/// None of the names is a link, each but the last is a directory, and the
/// last is a regular file. Each directory is then given its real path,
/// through `real`, and that must be the directory itself — the one the name
/// was just seen to be, directly in the directory before it — and not
/// merely one under the root: a name that leads to another directory of
/// the project by the time it is resolved is refused like one that leads
/// out of it. It is the same directory when its real path is the path it
/// was reached by; and, where the platform can tell one file from another
/// ([`identity`]), when it is the same file directly in the same directory
/// under another spelling of its name, as a file system that ignores case
/// gives it. A real name that is `.git` is refused as the written one is.
///
/// What is not there yet is made by the write, and ends the look: the
/// names from there on are taken as they are written.
fn held_below(
    path: &Path,
    real_root: &Path,
    names: &[&std::ffi::OsStr],
    real: Real<'_>,
) -> Result<PathBuf, WriteError> {
    let refused = |reason: String| WriteError::Refused {
        path: path.to_owned(),
        reason,
    };
    let unread = |source| WriteError::Io {
        path: path.to_owned(),
        source,
    };
    let mut at = real_root.to_path_buf();
    for (index, name) in names.iter().enumerate() {
        let next = at.join(name);
        let last = index + 1 == names.len();
        let metadata = match fs::symlink_metadata(&next) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(names[index..].iter().fold(at, |path, name| path.join(name)));
            }
            Err(source) => return Err(unread(source)),
        };
        if metadata.file_type().is_symlink() {
            return Err(refused(format!(
                "{} is a link, and the write goes through none",
                next.display()
            )));
        }
        if last {
            if !metadata.is_file() {
                return Err(refused(format!("{} is not a regular file", next.display())));
            }
            return Ok(next);
        }
        if !metadata.is_dir() {
            return Err(refused(format!("{} is not a directory", next.display())));
        }
        let led = real(&next).map_err(unread)?;
        if led != next && !respelled(&at, &led, &metadata) {
            return Err(refused(format!(
                "{} leads to {}, and the write goes through no link",
                next.display(),
                led.display()
            )));
        }
        if led
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
        {
            return Err(refused(format!(
                "{} is in a .git directory",
                path.display()
            )));
        }
        at = led;
    }
    Ok(at)
}

/// Whether `led` is the directory `seen` describes under another spelling
/// of its name: directly in `at`, and the same file, where the platform
/// can tell ([`identity`]). Where it cannot, no other spelling is taken.
fn respelled(at: &Path, led: &Path, seen: &fs::Metadata) -> bool {
    let Some(seen) = identity(seen) else {
        return false;
    };
    led.parent() == Some(at)
        && fs::symlink_metadata(led).is_ok_and(|found| identity(&found) == Some(seen))
}

/// The destination of a write to `path` that stays under `root` through no
/// link ([`FileWrite::within`]): the real path of `root`, which is trusted,
/// and under it the names of `path`, none of which is a link or `.git`,
/// each directory under its real name ([`held_below`]). Unlike
/// [`destination_of`], it resolves no link below `root`: one that is there
/// refuses the write.
///
/// # Errors
///
/// Returns [`WriteError::Refused`] for a path that is not `root` followed
/// by names, that has `.git` among them, or one of whose names is a link,
/// leads elsewhere than to itself, or is not what it has to be, and
/// [`WriteError::Io`] when it cannot be looked at.
fn destination_within(path: &Path, root: &Path) -> Result<PathBuf, WriteError> {
    let names = names_within(path, root).map_err(|reason| WriteError::Refused {
        path: path.to_owned(),
        reason,
    })?;
    let real_root = real_root(path, root)?;
    held_below(path, &real_root, &names, &|path| fs::canonicalize(path))
}

/// Whether `destination`, which [`destination_within`] gave for a write to
/// `path` under `root`, is still under `root` through no link, each of its
/// names leading to itself: looked at again before anything is made for
/// the file, before it is staged, and as the last thing before it is
/// replaced, or removed when it is put back.
///
/// # Errors
///
/// As [`destination_within`].
fn still_within(path: &Path, root: &Path, destination: &Path) -> Result<(), WriteError> {
    let real_root = real_root(path, root)?;
    let names = names_within(destination, &real_root).map_err(|reason| WriteError::Refused {
        path: path.to_owned(),
        reason,
    })?;
    held_below(path, &real_root, &names, &|path| fs::canonicalize(path)).map(|_| ())
}

/// The destination of a write to `path`: the one file the write lands in,
/// under the one name that is its own.
///
/// A symbolic link at `path` is written through, so that the link stays
/// and the file it leads to is replaced — also when that file does not
/// exist yet. What it leads to is then named by its real path: the real
/// path of the file when it is there, and otherwise the real path of the
/// nearest directory above it that is, with the names below it as they are
/// written. Two paths to one file therefore have one destination, however
/// they are spelled — through a link, through `..`.
///
/// This is worked out once for a file a write replaces. The write then
/// reads, compares, replaces and puts back that destination, and follows
/// no link again: a link that is pointed elsewhere while the write runs
/// changes nothing of what the write does, or of what it undoes.
fn destination_of(path: &Path) -> io::Result<PathBuf> {
    let target = resolve_links(path)?;
    // The longest part of the path that is there has a real path; what is
    // not there yet has only its name.
    let mut below: Vec<&std::ffi::OsStr> = Vec::new();
    let mut above = target.as_path();
    loop {
        match fs::canonicalize(above) {
            Ok(real) => {
                return Ok(below.iter().rev().fold(real, |path, name| path.join(name)));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let (Some(parent), Some(name)) = (above.parent(), above.file_name()) else {
            // Nothing of it is there to resolve, or it does not end in a
            // name: it is taken as it is written.
            return Ok(target);
        };
        below.push(name);
        above = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
    }
}

/// What `path` leads to when it is a symbolic link, and `path` itself when
/// it is not — also when the file at the end of the links does not exist
/// yet, so that a write creates it and the link stays.
fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    // The number of links Linux follows before it gives up.
    const MOST_LINKS: usize = 40;
    let mut target = path.to_owned();
    for _ in 0..MOST_LINKS {
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.is_symlink() => {
                let to = fs::read_link(&target)?;
                // A relative link is relative to where the link is.
                target = target.parent().unwrap_or(Path::new("")).join(to);
            }
            _ => return Ok(target),
        }
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

/// Opens an empty staging file beside `target`, ready to take its next
/// content: nothing is written to it before it is as private as `target`.
/// On Unix it is in the group of `target` too, so that the people who read
/// the file through that group still can once it is replaced; when it
/// cannot be given that group, nothing is staged and the write fails.
///
/// An existing target that cannot be written refuses the write here, as
/// opening it to append did: the rename that follows would not ask, since
/// it needs only the directory to be writable.
fn stage(target: &Path) -> io::Result<(PathBuf, fs::File)> {
    #[cfg(unix)]
    let give: &GiveGroup = &give_group;
    // Off Unix a file has no group to keep.
    #[cfg(not(unix))]
    let give: &GiveGroup = &|_, _| Ok(());
    stage_with(target, give)
}

/// [`stage`], with the group given by `give_group`.
fn stage_with(target: &Path, give_group: &GiveGroup) -> io::Result<(PathBuf, fs::File)> {
    let mut asking = fs::OpenOptions::new();
    asking.append(true);
    // Opened without waiting: a target swapped for a pipe since it was
    // checked is refused, not waited on with the lock held.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        asking.custom_flags(O_NONBLOCK);
    }
    let replaced = match asking.open(target) {
        // Opened only to ask; nothing is written through this handle.
        Ok(existing) => {
            let metadata = existing.metadata()?;
            if !metadata.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "not a regular file",
                ));
            }
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let (path, file) = create_first_free(staging_candidates(target), replaced.is_some())?;
    let Some(replaced) = replaced else {
        return Ok((path, file));
    };
    // The group before the mode: giving a file a group may take away a
    // set-group-id bit of its mode, which the mode then puts back.
    #[cfg(unix)]
    let grouped = keep_group(&file, &replaced, give_group);
    #[cfg(not(unix))]
    let grouped: io::Result<()> = {
        let _ = give_group;
        Ok(())
    };
    let made = grouped.and_then(|()| fs::set_permissions(&path, replaced.permissions()));
    if let Err(error) = made {
        let _ = fs::remove_file(&path);
        return Err(error);
    }
    Ok((path, file))
}

/// Gives a file a group, by its numeric id.
type GiveGroup = dyn Fn(&fs::File, u32) -> io::Result<()>;

/// Gives `file` the group `group`, as the owner of a file may for a group
/// it is a member of.
#[cfg(unix)]
fn give_group(file: &fs::File, group: u32) -> io::Result<()> {
    std::os::unix::fs::fchown(file, None, Some(group))
}

/// Puts `staged` in the group of the file it is to replace, which `replaced`
/// describes, when it is not in it already.
#[cfg(unix)]
fn keep_group(
    staged: &fs::File,
    replaced: &fs::Metadata,
    give_group: &GiveGroup,
) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;

    let group = replaced.gid();
    if staged.metadata()?.gid() == group {
        return Ok(());
    }
    give_group(staged, group).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "the file it replaces belongs to group {group}, which the new file cannot be \
                 given: {error}"
            ),
        )
    })
}

/// What the name of every staging file starts with.
const STAGING_PREFIX: &str = ".inka-";

/// What the name of every staging file ends with. Neither `.inka` nor
/// `.jsonl`, so nothing takes a staging file for a project file.
const STAGING_SUFFIX: &str = ".inka-tmp";

/// Whether `name` is one a staging file is given: `.inka-<unique>.inka-tmp`.
fn is_staging_name(name: &std::ffi::OsStr) -> bool {
    let name = name.as_encoded_bytes();
    name.starts_with(STAGING_PREFIX.as_bytes()) && name.ends_with(STAGING_SUFFIX.as_bytes())
}

/// The names to try for a staging file beside `target`, each one new to
/// this process.
///
/// A name does not carry the name of `target`: it is short whatever the
/// target is called, so a target whose name is as long as the file system
/// allows can still be staged.
fn staging_candidates(target: &Path) -> impl Iterator<Item = PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::iter::repeat_with(move || {
        target.with_file_name(format!(
            "{STAGING_PREFIX}{}-{}{STAGING_SUFFIX}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    })
}

/// Creates the first of `candidates` that nothing has the name of, and
/// returns it with its path.
///
/// A file is created only if nothing has its name, so one that was already
/// there is never opened, truncated or renamed away. A `private` file is
/// created readable and writable by its owner alone where the platform has
/// such a thing, whatever the process would give a new file by default.
fn create_first_free(
    candidates: impl IntoIterator<Item = PathBuf>,
    private: bool,
) -> io::Result<(PathBuf, fs::File)> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    for path in candidates {
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            // Left by an earlier process with the same id: try the next.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "every name for a staging file is taken",
    ))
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
    /// The history a test gave it, or the reason it cannot be read; none
    /// until one is given.
    history: Mutex<Option<Result<Committed, Unread>>>,
    /// The range a test gave it, or the reason it cannot be read.
    range: Mutex<Option<Result<Range, RangeError>>>,
    /// The lines of each file with the commit that added them, as a test
    /// gave them, or the reason they cannot be read.
    added: Mutex<Option<Result<AddedLines, Unread>>>,
    /// The files of each commit a test named, or the reason they cannot be
    /// read.
    at: Mutex<Option<Result<FilesAt, Unread>>>,
}

/// The lines of each file of `HEAD` with the commit that added them, a file
/// by the path the core forms for it, as a test gives them to an
/// [`InMemory`].
pub type AddedLines = BTreeMap<PathBuf, Vec<AddedLine>>;

/// The files of each commit, by the name a test gives the commit, each file
/// by the path the core forms for it, as a test gives them to an
/// [`InMemory`].
pub type FilesAt = BTreeMap<String, BTreeMap<PathBuf, Vec<u8>>>;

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

    /// Every file held right now, with its content, by path, read without
    /// becoming part of the state: what a caller that keeps the project
    /// itself reads back after an operation wrote through this storage.
    #[must_use]
    pub fn all(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        self.files().0.clone()
    }

    /// Gives the project a history: what [`ReadText::committed`] answers
    /// from then on, for every directory, or the reason it cannot be read.
    /// Until one is given, the storage keeps no history
    /// ([`Unread::NotKept`]). A commit that is given without a full id has
    /// its short id for one.
    pub fn set_history(&self, history: Result<Committed, Unread>) {
        *self.history.lock().unwrap_or_else(PoisonError::into_inner) = Some(history);
    }

    /// Gives the project the commits of a range: what
    /// [`ReadText::committed_since`] answers from then on, whatever commit
    /// it is asked to start from, or the reason the range cannot be read.
    /// The short ids of its ends are their full ids too, and so is that of
    /// a commit given without a full id.
    pub fn set_range(&self, range: Result<Range, RangeError>) {
        *self.range.lock().unwrap_or_else(PoisonError::into_inner) = Some(range);
    }

    /// Gives the files of `HEAD` their lines, each with the commit that
    /// added it: what [`ReadText::added_lines`] answers from then on, a file
    /// by the path the core forms for it, or the reason they cannot be read.
    /// A file the map does not name has no lines.
    pub fn set_added_lines(&self, added: Result<AddedLines, Unread>) {
        *self.added.lock().unwrap_or_else(PoisonError::into_inner) = Some(added);
    }

    /// Gives commits their files: what [`ReadText::files_at`] answers from
    /// then on, by the name of the commit, each file by the path the core
    /// forms for it, or the reason they cannot be read. A commit the map
    /// does not name cannot be read ([`Unread::Earlier`]).
    pub fn set_files_at(&self, at: Result<FilesAt, Unread>) {
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn seen(&self) -> MutexGuard<'_, ReadState> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ReadText for Files {
    /// The file at `path`. A path that files lie under is a directory, and
    /// is refused as the disk refuses one.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if let Some(content) = self.0.get(path) {
            return Ok(content.clone());
        }
        let from = (std::ops::Bound::Included(path), std::ops::Bound::Unbounded);
        let directory = (self.0.range::<Path, _>(from))
            .next()
            .is_some_and(|(held, _)| held.starts_with(path));
        Err(if directory {
            // The words `read_regular` refuses a directory with.
            io::Error::new(io::ErrorKind::IsADirectory, "Is a directory")
        } else {
            io::Error::new(io::ErrorKind::NotFound, "no such file")
        })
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
    /// The file at `path`, its `.` and `..` resolved by name first, as the
    /// disk resolves them: a manifest may name `sub/../values.toml`. A path
    /// that `..` takes above the files names none of them.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let path = &lexical(path);
        let outcome = self.files().read(path);
        self.seen().saw_file(path, &outcome);
        outcome
    }

    /// The entries of `dir`, its `.` and `..` resolved by name first.
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let dir = &lexical(dir);
        let outcome = self.files().list(dir);
        self.seen().saw_directory(dir, &outcome);
        outcome
    }

    /// The files of the given history that are at or under one of `paths`
    /// in `project`.
    fn committed(&self, project: &Path, paths: &[&Path]) -> Result<Committed, Unread> {
        let paths: Vec<PathBuf> = paths.iter().map(|path| project.join(path)).collect();
        let history = self
            .history
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or(Err(Unread::NotKept))?;
        Ok(under(&paths, history))
    }

    /// The commits of the given range that change something at or under
    /// one of `paths` in `project`, with what they hold there: as in the
    /// history of a working tree, a commit that holds there what each of
    /// its parents holds is not handed on, and a merge that differs from
    /// one parent is. A commit without a parent changes what it holds.
    fn committed_since(
        &self,
        project: &Path,
        paths: &[&Path],
        since: &str,
        each: &mut dyn FnMut(Step),
    ) -> Result<Ends, RangeError> {
        let _ = since;
        let paths: Vec<PathBuf> = paths.iter().map(|path| project.join(path)).collect();
        let range = self
            .range
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or(Err(Unread::NotKept.into()))?;
        // With no path nothing is held, and no commit changes anything
        // there: no commit is handed on.
        for step in range.steps {
            let committed = under(&paths, step.committed);
            let held = (&committed.head, &committed.links, &committed.submodules);
            let changes = if committed.parents.is_empty() {
                held != (&BTreeMap::new(), &BTreeSet::new(), &BTreeSet::new())
            } else {
                (committed.parents.iter())
                    .any(|parent| held != (&parent.files, &parent.links, &parent.submodules))
            };
            if changes {
                each(Step {
                    id: step.id,
                    committed,
                });
            }
        }
        // A range is given by its short ids alone, which are its full
        // ids here.
        Ok(Ends {
            since_commit: range.since.clone(),
            since: range.since,
            head_commit: range.head.clone(),
            head: range.head,
        })
    }

    /// The lines given for `file` in `project`; none for a file not given.
    fn added_lines(&self, project: &Path, file: &Path) -> Result<Vec<AddedLine>, Unread> {
        let added = self
            .added
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or(Err(Unread::NotKept))?;
        Ok(added.get(&project.join(file)).cloned().unwrap_or_default())
    }

    /// The files given for `commit` that are under `dir` in `project`.
    fn files_at(
        &self,
        project: &Path,
        dir: &Path,
        commit: &str,
    ) -> Result<BTreeMap<PathBuf, Vec<u8>>, Unread> {
        let dir = &project.join(dir);
        let at = self
            .at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or(Err(Unread::NotKept))?;
        let files = at.get(commit).ok_or(Unread::Earlier)?;
        Ok(files
            .iter()
            .filter(|(path, _)| path.starts_with(dir) && *path != dir)
            .map(|(path, content)| (path.clone(), content.clone()))
            .collect())
    }

    /// What the commit named `commit` holds at or under one of `paths` in
    /// `project`: a commit of the history or of the range a test gave,
    /// `HEAD`, a commit of the range or a parent of either, by its full
    /// id. A commit neither names cannot be read ([`Unread::Earlier`]),
    /// and a storage that was given neither keeps no history.
    fn tree_at(&self, project: &Path, paths: &[&Path], commit: &str) -> Result<Tree, Unread> {
        let paths: Vec<PathBuf> = paths.iter().map(|path| project.join(path)).collect();
        let history = (self.history.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let range = (self.range.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if history.is_none() && range.is_none() {
            return Err(Unread::NotKept);
        }
        let given = (history.into_iter().flatten())
            .chain(
                (range.into_iter().flatten())
                    .flat_map(|range| range.steps.into_iter().map(|step| step.committed)),
            )
            .map(|committed| under(&paths, committed));
        for committed in given {
            if committed.full_id == commit {
                return Ok(Tree {
                    files: committed.head,
                    links: committed.links,
                    submodules: committed.submodules,
                    too_long: BTreeSet::new(),
                    directories: BTreeSet::new(),
                });
            }
            if let Some(parent) =
                (committed.parents.into_iter()).find(|parent| parent.full_id == commit)
            {
                return Ok(Tree {
                    files: parent.files,
                    links: parent.links,
                    submodules: parent.submodules,
                    too_long: BTreeSet::new(),
                    directories: BTreeSet::new(),
                });
            }
        }
        Err(Unread::Earlier)
    }
}

/// `path` with its `.` components dropped and each `..` taking away the name
/// before it, by name alone: an [`InMemory`] has no links that would make
/// the result differ from what the disk resolves. A `..` with no name before
/// it is kept, so such a path names none of the files.
fn lexical(path: &Path) -> PathBuf {
    let mut resolved: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match resolved.last() {
                Some(Component::Normal(_)) => {
                    resolved.pop();
                }
                _ => resolved.push(component),
            },
            _ => resolved.push(component),
        }
    }
    resolved.iter().collect()
}

/// `committed`, with the files, the links and the submodules that are at
/// one of `paths` or under it and no others.
///
/// A commit that is given without a full id has its short id for one: a
/// history a test gives names each commit once, and two commits it names
/// differently are two commits.
fn under(paths: &[PathBuf], committed: Committed) -> Committed {
    let asked = |path: &Path| paths.iter().any(|asked| path.starts_with(asked));
    let files = |files: BTreeMap<PathBuf, Vec<u8>>| {
        files.into_iter().filter(|(path, _)| asked(path)).collect()
    };
    let links = |links: BTreeSet<PathBuf>| links.into_iter().filter(|path| asked(path)).collect();
    let full = |full_id: String, id: &str| {
        if full_id.is_empty() {
            id.to_owned()
        } else {
            full_id
        }
    };
    Committed {
        full_id: full(committed.full_id, &committed.id),
        id: committed.id,
        head: files(committed.head),
        links: links(committed.links),
        submodules: links(committed.submodules),
        parents: committed
            .parents
            .into_iter()
            .map(|parent| Parent {
                full_id: full(parent.full_id, &parent.id),
                id: parent.id,
                files: files(parent.files),
                links: links(parent.links),
                submodules: links(parent.submodules),
            })
            .collect(),
    }
}

impl Storage for InMemory {
    type State = ReadState;

    fn state(&self) -> ReadState {
        self.seen().clone()
    }

    fn take_in(&self, state: &mut ReadState, read: Read<'_>) {
        state.take_in(read);
    }

    fn take_in_written(&self, state: &mut ReadState, files: &[FileWrite<'_>]) {
        state.wrote(files, &*self.files());
    }

    fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
        // Holding the files from the check to the last write is what makes
        // the two one step here.
        let mut current = self.files();
        if let Some(path) = state.first_change(&*current) {
            return Err(WriteError::Changed { path });
        }
        // There is no link here: a file that stays under a directory is
        // held to it by its name alone, before any file is written.
        for file in files {
            if let Some(root) = file.within
                && let Err(reason) = names_within(file.path, root)
            {
                return Err(WriteError::Refused {
                    path: file.path.to_owned(),
                    reason,
                });
            }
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
            within: None,
        }]
    }

    /// A project directory with one argument file and one record file.
    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::create_dir(dir.path().join("argument")).expect("the directory is created");
        fs::write(dir.path().join("argument/a.inka"), "a").expect("the file is written");
        fs::create_dir(dir.path().join("records")).expect("the directory is created");
        fs::write(dir.path().join("records/iwata.jsonl"), "{}\n").expect("the file is written");
        dir
    }

    #[test]
    fn a_working_tree_says_which_path_it_read_twice_with_different_results() {
        // Arrange: one reading of the record file and of its directory.
        let dir = tree();
        let tree = WorkingTree::new(dir.path());
        let file = dir.path().join("records/iwata.jsonl");
        tree.read(&file).expect("the file reads");
        tree.list(&dir.path().join("records"))
            .expect("the directory lists");
        assert_eq!(tree.state().changed(), None);

        // Act: another writer appends, and the file is read again.
        fs::write(&file, "{}\n{}\n").expect("the file is written");
        tree.read(&file).expect("the file reads");

        // Assert: the state names the file, and a new file in the
        // directory would be named by the directory.
        assert_eq!(tree.state().changed(), Some(file.as_path()));
        let other = WorkingTree::new(dir.path());
        other
            .list(&dir.path().join("records"))
            .expect("the directory lists");
        fs::write(dir.path().join("records/aoki.jsonl"), "{}\n").expect("the file is written");
        other
            .list(&dir.path().join("records"))
            .expect("the directory lists");
        assert_eq!(
            other.state().changed(),
            Some(dir.path().join("records").as_path())
        );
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

    /// Reads `values` through `storage`, pins it, reads `values` again
    /// after `change` gave it other content and before `restore` put it
    /// back, and writes `record` through the pin.
    fn written_after_a_read_back<S: Storage>(
        storage: &S,
        values: &Path,
        record: &Path,
        change: &dyn Fn(&str),
    ) -> Result<(), WriteError> {
        storage.read(values).expect("the file reads");
        let pinned = Pinned::new(storage);
        change("b");
        pinned.read(values).expect("the file reads");
        change("a");
        pinned.write(&pinned.state(), &write(record, "{}\n{}\n"))
    }

    #[test]
    fn a_pinned_write_on_a_working_tree_is_conditional_on_what_is_read_through_it_after_the_pin() {
        // Arrange
        let dir = tree();
        let values = dir.path().join("argument/a.inka");
        let record = dir.path().join("records/iwata.jsonl");
        let storage = WorkingTree::new(dir.path());

        // Act: the file reads otherwise after the pin, and is put back
        // before the write.
        let written = written_after_a_read_back(&storage, &values, &record, &|content| {
            fs::write(&values, content).expect("the file is written");
        });

        // Assert
        assert!(
            matches!(&written, Err(WriteError::Changed { path }) if *path == values),
            "{written:?}"
        );
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n");
    }

    #[test]
    fn what_all_hands_back_is_not_part_of_the_state() {
        // Arrange: one file read, another only handed back by `all`.
        let storage = InMemory::new();
        let read = Path::new("project/argument/a.inka");
        let unread = Path::new("project/values.toml");
        storage.put(read, "a");
        storage.put(unread, "x = 1");
        storage.read(read).expect("the file reads");
        let snapshot = storage.all();

        // Act: the file only `all` saw changes before a conditional write.
        storage.put(unread, "x = 2");
        let written = storage.write(&storage.state(), &write(read, "b"));

        // Assert: the write goes through, and the snapshot kept what it held.
        assert!(written.is_ok(), "{written:?}");
        assert_eq!(storage.get(read).expect("held"), b"b");
        assert_eq!(snapshot.get(unread).map(Vec::as_slice), Some(&b"x = 1"[..]));
    }

    #[test]
    fn a_path_through_a_parent_reads_the_file_it_resolves_to_in_memory() {
        // Arrange
        let storage = InMemory::new();
        storage.put("project/values.toml", "x = 1");
        storage.put("project/sub/keep.txt", "");

        // Act & Assert: `.` and `..` resolve by name; above the files is
        // nothing.
        assert_eq!(
            storage
                .read(Path::new("project/sub/../values.toml"))
                .expect("the file reads"),
            b"x = 1"
        );
        assert_eq!(
            storage
                .read(Path::new("project/./sub/./../values.toml"))
                .expect("the file reads"),
            b"x = 1"
        );
        assert_eq!(
            storage
                .read(Path::new("project/../values.toml"))
                .map_err(|error| error.kind()),
            Err(io::ErrorKind::NotFound)
        );
        assert_eq!(
            lexical(Path::new("../../a")),
            PathBuf::from("../../a"),
            "a `..` with no name before it is kept"
        );
    }

    #[test]
    fn a_pinned_write_in_memory_is_conditional_on_what_is_read_through_it_after_the_pin() {
        // Arrange
        let storage = InMemory::new();
        let values = Path::new("project/argument/a.inka");
        let record = Path::new("project/records/iwata.jsonl");
        storage.put(values, "a");
        storage.put(record, "{}\n");

        // Act
        let written = written_after_a_read_back(&storage, values, record, &|content| {
            storage.put(values, content);
        });

        // Assert
        assert!(
            matches!(&written, Err(WriteError::Changed { path }) if path == values),
            "{written:?}"
        );
        assert_eq!(storage.get(record).expect("held"), b"{}\n");
    }

    /// Lists `dir` through `storage`, pins it, lists `dir` again through
    /// the pin after `add` put a file in it and before `remove` took it out,
    /// and writes `record` through the pin.
    fn written_after_a_listing_back<S: Storage>(
        storage: &S,
        dir: &Path,
        record: &Path,
        add: &dyn Fn(),
        remove: &dyn Fn(),
    ) -> Result<(), WriteError> {
        storage.list(dir).expect("the directory lists");
        let pinned = Pinned::new(storage);
        add();
        pinned.list(dir).expect("the directory lists");
        remove();
        pinned.write(&pinned.state(), &write(record, "{}\n{}\n"))
    }

    #[test]
    fn a_pinned_write_on_a_working_tree_is_conditional_on_what_is_listed_through_it_after_the_pin()
    {
        // Arrange
        let dir = tree();
        let argument = dir.path().join("argument");
        let added = argument.join("b.inka");
        let record = dir.path().join("records/iwata.jsonl");
        let storage = WorkingTree::new(dir.path());

        // Act: the directory lists otherwise after the pin, and is put back
        // before the write.
        let written = written_after_a_listing_back(
            &storage,
            &argument,
            &record,
            &|| fs::write(&added, "b").expect("the file is written"),
            &|| fs::remove_file(&added).expect("the file is removed"),
        );

        // Assert
        assert!(
            matches!(&written, Err(WriteError::Changed { path }) if *path == argument),
            "{written:?}"
        );
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n");
    }

    #[test]
    fn a_pinned_write_in_memory_is_conditional_on_what_is_listed_through_it_after_the_pin() {
        // Arrange
        let storage = InMemory::new();
        let argument = Path::new("project/argument");
        let added = argument.join("b.inka");
        let record = Path::new("project/records/iwata.jsonl");
        storage.put(argument.join("a.inka"), "a");
        storage.put(record, "{}\n");

        // Act
        let written = written_after_a_listing_back(
            &storage,
            argument,
            record,
            &|| storage.put(&added, "b"),
            &|| storage.remove(&added),
        );

        // Assert
        assert!(
            matches!(&written, Err(WriteError::Changed { path }) if path == argument),
            "{written:?}"
        );
        assert_eq!(storage.get(record).expect("held"), b"{}\n");
    }

    #[test]
    fn a_pinned_write_still_ignores_what_another_writer_writes_through_the_storage() {
        // Arrange: the reason a state is held at the pin. A record another
        // operation writes through the same storage after the pin is not
        // taken into the pinned state.
        let memory = InMemory::new();
        let record = Path::new("project/records/iwata.jsonl");
        let other = Path::new("project/records/sato.jsonl");
        memory.put(record, "{}\n");
        memory.put(other, "{}\n");
        memory.read(record).expect("the file reads");
        memory.read(other).expect("the file reads");
        let pinned = Pinned::new(&memory);

        // Act: another writer appends through the storage itself.
        memory
            .write(&memory.state(), &write(other, "{}\n{}\n"))
            .expect("nothing changed");
        let written = pinned.write(&pinned.state(), &write(record, "{}\n{}\n"));

        // Assert: the pinned write is refused, as it was before reads were
        // taken in.
        assert!(
            matches!(&written, Err(WriteError::Changed { path }) if path == other),
            "{written:?}"
        );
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
                    path: dir.path().join("argument"),
                    kind: EntryKind::Directory,
                },
                Entry {
                    path: dir.path().join("records"),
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
        let record = dir.path().join("records/iwata.jsonl");
        storage.read(&record).expect("the file reads");
        storage
            .list(&dir.path().join("records"))
            .expect("the directory lists");

        // Act
        let result = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert
        result.expect("nothing changed");
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
        assert_eq!(
            DiskText
                .list(&dir.path().join("records"))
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
        let acceptances = dir.path().join("records");
        storage.list(&acceptances).expect("the directory lists");
        let first = acceptances.join("suzuki.jsonl");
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
        let record = dir.path().join("records/iwata.jsonl");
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
        let acceptances = dir.path().join("records");
        let record = acceptances.join("iwata.jsonl");
        storage.list(&acceptances).expect("the directory lists");
        storage.read(&record).expect("the file reads");
        let state = storage.state();
        fs::write(acceptances.join("suzuki.jsonl"), "{}\n").expect("the file is added");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&state, &write(&record, "{}\n{}\n"));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &acceptances),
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
        let result = storage.write(&state, &write(&dir.path().join("records/iwata.jsonl"), ""));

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
        let record = dir.path().join("records/suzuki.jsonl");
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
        let target = dir.path().join("records/iwata.jsonl");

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
        let record = dir.path().join("records/iwata.jsonl");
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
        let acceptances = dir.path().join("records");
        let record = acceptances.join("iwata.jsonl");
        let theirs = acceptances.join("suzuki.jsonl");
        storage.list(&acceptances).expect("the directory lists");
        fs::write(&theirs, "{}\n").expect("the file is added");
        storage.list(&acceptances).expect("the directory lists");
        fs::remove_file(&theirs).expect("the file is removed");
        let before = contents(dir.path());

        // Act
        let result = storage.write(&storage.state(), &write(&record, ""));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == &acceptances),
            "{result:?}"
        );
        assert_eq!(contents(dir.path()), before);
    }

    #[test]
    fn a_file_and_a_directory_read_twice_with_the_same_result_do_not_stop_the_write() {
        // Arrange
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let acceptances = dir.path().join("records");
        let record = acceptances.join("iwata.jsonl");
        for _ in 0..2 {
            storage.read(&record).expect("the file reads");
            storage.list(&acceptances).expect("the directory lists");
            storage
                .read(&acceptances.join("suzuki.jsonl"))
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
        let acceptances = Path::new("p/records");
        storage.put("p/records/iwata.jsonl", "{}\n");
        storage.list(acceptances).expect("the directory lists");
        let mut state = storage.state();
        let files = Files(BTreeMap::from([
            (PathBuf::from("p/records/iwata.jsonl"), b"{}\n".to_vec()),
            (PathBuf::from("p/records/sato.jsonl"), b"{}\n".to_vec()),
            (PathBuf::from("p/records/suzuki.jsonl"), b"{}\n".to_vec()),
        ]));

        // Act
        state.wrote(&write(Path::new("p/records/sato.jsonl"), "{}\n"), &files);

        // Assert: the state is of no further use.
        assert_eq!(state.first_change(&files), Some(acceptances.to_owned()));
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
        let record = dir.path().join("records/iwata.jsonl");
        let sibling = dir.path().join("records/.iwata.jsonl.inka-tmp");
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
        let left: Vec<_> = fs::read_dir(dir.path().join("records"))
            .expect("the directory lists")
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }

    #[test]
    fn a_staging_name_that_is_taken_is_passed_over_for_the_next() {
        // Arrange: the first candidate exists, the second does not.
        let dir = tree();
        let taken = dir.path().join("records/.iwata.jsonl.1-0.inka-tmp");
        let free = dir.path().join("records/.iwata.jsonl.1-1.inka-tmp");
        fs::write(&taken, "kept").expect("the file is written");

        // Act
        let created = create_first_free([taken.clone(), free.clone()], false);
        let exhausted = create_first_free([taken.clone(), free.clone()], false);

        // Assert
        let (path, _) = created.expect("the second candidate is free");
        assert_eq!(path, free);
        assert_eq!(fs::read(&taken).expect("the file reads"), b"kept");
        assert_eq!(fs::read(&free).expect("the file reads"), b"");
        assert_eq!(
            exhausted.expect_err("both are taken now").kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn the_staging_names_of_one_file_are_all_different_and_beside_it() {
        // Arrange: an ordinary name, and one as long as a name may be.
        let record = Path::new("p/records/iwata.jsonl");
        let longest = Path::new("p/records").join("a".repeat(249) + ".jsonl");

        // Act
        let names: Vec<PathBuf> = staging_candidates(record).take(3).collect();
        let beside_longest = staging_candidates(&longest).next().expect("a name");

        // Assert
        assert!(names[0] != names[1] && names[1] != names[2] && names[0] != names[2]);
        for name in names.iter().chain([&beside_longest]) {
            assert_eq!(name.parent(), record.parent());
            let name = name.file_name().expect("a file name");
            assert!(is_staging_name(name));
            // The process id and the counter are at most twenty digits each.
            assert!(name.len() <= 64, "{name:?}");
        }
        assert!(!is_staging_name(std::ffi::OsStr::new("iwata.jsonl")));
        assert!(!is_staging_name(std::ffi::OsStr::new(LOCK_FILE)));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_whose_name_is_as_long_as_a_name_may_be_is_written() {
        // Arrange: 255 bytes, the limit of a name on the file systems the
        // tests run on. Unix only: on Windows the whole path has a limit
        // that a temporary directory and such a name exceed together.
        let dir = tree();
        let record = dir.path().join("records").join("a".repeat(249) + ".jsonl");
        let storage = WorkingTree::new(dir.path());

        // Act
        let created = storage.write(&storage.state(), &write(&record, "{}\n"));
        let replaced = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert
        created.expect("the file is created");
        replaced.expect("the file is replaced");
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
    }

    #[test]
    fn a_directory_is_listed_whatever_it_is_called_and_a_staging_file_is_not() {
        // Arrange: a directory and a file with the name of a staging file,
        // and a directory with the name of the lock file.
        let dir = tree();
        let argument = dir.path().join("argument");
        let directory = argument.join(".inka-draft.inka-tmp");
        let file = argument.join(".inka-1-0.inka-tmp");
        let lock = argument.join(LOCK_FILE);
        fs::create_dir(&directory).expect("the directory is created");
        fs::write(&file, "staged").expect("the file is written");
        fs::create_dir(&lock).expect("the directory is created");

        // Act
        let mut entries = DiskText.list(&argument).expect("the directory lists");
        entries.sort();

        // Assert
        let directory_entry = |path: PathBuf| Entry {
            path,
            kind: EntryKind::Directory,
        };
        let mut expected = vec![
            directory_entry(lock),
            directory_entry(directory),
            Entry {
                path: argument.join("a.inka"),
                kind: EntryKind::File,
            },
        ];
        expected.sort();
        assert_eq!(entries, expected);
    }

    #[test]
    fn a_staging_file_that_comes_and_goes_between_two_listings_is_no_change() {
        // Arrange: another writer's staging file is there for the first
        // listing and gone, renamed into place, for the second.
        let dir = tree();
        let storage = WorkingTree::new(dir.path());
        let acceptances = dir.path().join("records");
        let record = acceptances.join("iwata.jsonl");
        let (staged, _) = stage(&record).expect("a staging file creates");
        let first = storage.list(&acceptances).expect("the directory lists");
        fs::remove_file(&staged).expect("the staging file goes");
        let second = storage.list(&acceptances).expect("the directory lists");

        // Act
        let result = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert
        assert_eq!(first, second);
        assert_eq!(first.len(), 1, "{first:?}");
        result.expect("the two listings agree");
    }

    #[cfg(unix)]
    #[test]
    fn a_staging_file_is_as_private_as_its_target_before_any_content_is_in_it() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange: a record only its owner may read.
        let dir = tree();
        let record = dir.path().join("records/iwata.jsonl");
        fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).expect("the mode sets");
        let mode = |path: &Path| {
            let metadata = fs::metadata(path).expect("the file is there");
            metadata.permissions().mode() & 0o777
        };

        // Act: the staging file as a write has it when it starts to write.
        let (staged, _file) = stage(&record).expect("a staging file creates");
        let (staged_mode, staged_content) = (mode(&staged), fs::read(&staged));
        fs::remove_file(&staged).expect("the staging file goes");
        let storage = WorkingTree::new(dir.path());
        let written = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));

        // Assert
        assert_eq!(staged_mode, 0o600);
        assert_eq!(staged_content.expect("the file reads"), b"");
        written.expect("nothing changed");
        assert_eq!(mode(&record), 0o600);
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
    }

    /// What a test of the group of a replaced file does where the user
    /// running it is in one group only, and so cannot put a file in another:
    /// it is skipped, unless `INKA_REQUIRE_SECOND_GROUP` is `1`, as CI sets it
    /// on Linux and macOS, where it fails instead so that it cannot pass
    /// without having run.
    #[cfg(unix)]
    fn without_a_second_group() {
        assert!(
            std::env::var_os("INKA_REQUIRE_SECOND_GROUP").is_none_or(|required| required != "1"),
            "INKA_REQUIRE_SECOND_GROUP=1, and the user running the tests is in one group only: \
             the test of the group of a replaced file needs a second group of the user's"
        );
        eprintln!("skipped: the user running the tests is in one group only");
    }

    /// A group the running user is a member of other than the group `path`
    /// is in, when there is one: `id -G` lists them, on Linux and macOS alike.
    #[cfg(unix)]
    fn another_group_of_mine(path: &Path) -> Option<u32> {
        use std::os::unix::fs::MetadataExt as _;

        let now = fs::metadata(path).expect("the file is there").gid();
        let listed = std::process::Command::new("id").arg("-G").output().ok()?;
        String::from_utf8(listed.stdout)
            .ok()?
            .split_whitespace()
            .filter_map(|group| group.parse::<u32>().ok())
            .find(|&group| group != now)
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_record_keeps_the_group_of_the_file_it_replaces() {
        use std::os::unix::fs::MetadataExt as _;

        // Arrange: a record in a group of the user's other than the one a
        // new file of the user's gets.
        let dir = tree();
        let record = dir.path().join("records/iwata.jsonl");
        let Some(group) = another_group_of_mine(&record) else {
            // A user in one group alone cannot put a file in another.
            return without_a_second_group();
        };
        std::os::unix::fs::chown(&record, None, Some(group)).expect("the group is given");
        let storage = WorkingTree::new(dir.path());
        storage.read(&record).expect("the record reads");

        // Act
        storage
            .write(&storage.state(), &write(&record, "{}\n{}\n"))
            .expect("nothing changed");

        // Assert
        assert_eq!(
            fs::metadata(&record).expect("the file is there").gid(),
            group
        );
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n{}\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_whose_group_cannot_be_kept_is_not_staged_and_says_why() {
        // Arrange: a record in another group, which the staging file is
        // refused.
        let dir = tree();
        let record = dir.path().join("records/iwata.jsonl");
        let before = fs::read(&record).expect("the file reads");
        let Some(group) = another_group_of_mine(&record) else {
            return without_a_second_group();
        };
        std::os::unix::fs::chown(&record, None, Some(group)).expect("the group is given");
        let refused = |_: &fs::File, _: u32| Err(io::Error::from(io::ErrorKind::PermissionDenied));

        // Act
        let staged = stage_with(&record, &refused);

        // Assert: why, and nothing left beside the record or in it.
        let error = staged.expect_err("the group cannot be given");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            error.to_string().starts_with(&format!(
                "the file it replaces belongs to group {group}, which the new file cannot be given"
            )),
            "{error}"
        );
        let staging: Vec<_> = fs::read_dir(record.parent().expect("a directory"))
            .expect("the directory lists")
            .filter_map(Result::ok)
            .filter(|entry| is_staging_name(&entry.file_name()))
            .collect();
        assert!(staging.is_empty(), "{staging:?}");
        assert_eq!(fs::read(&record).expect("the file reads"), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_staging_file_takes_a_wider_mode_from_its_target_too() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange
        let dir = tree();
        let record = dir.path().join("records/iwata.jsonl");
        fs::set_permissions(&record, fs::Permissions::from_mode(0o664)).expect("the mode sets");

        // Act
        let (staged, _file) = stage(&record).expect("a staging file creates");

        // Assert
        let metadata = fs::metadata(&staged).expect("the file is there");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o664);
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_is_a_link_to_a_file_not_there_yet_is_created_through_the_link() {
        // Arrange
        let dir = tree();
        let link = dir.path().join("records/suzuki.jsonl");
        let target = dir.path().join("records/suzuki.records");
        std::os::unix::fs::symlink("suzuki.records", &link).expect("the link is made");
        let storage = WorkingTree::new(dir.path());
        storage.read(&link).expect_err("the link leads nowhere yet");

        // Act
        let result = storage.write(&storage.state(), &write(&link, "{}\n"));

        // Assert: the file the link names is created, and the link stays.
        result.expect("nothing changed");
        assert_eq!(fs::read(&target).expect("the file reads"), b"{}\n");
        assert!(
            fs::symlink_metadata(&link)
                .expect("the link is there")
                .is_symlink()
        );
        assert_eq!(fs::read(&link).expect("the link reads"), b"{}\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_is_a_link_to_an_existing_file_is_written_through_the_link() {
        // Arrange
        let dir = tree();
        let link = dir.path().join("records/suzuki.jsonl");
        std::os::unix::fs::symlink("iwata.jsonl", &link).expect("the link is made");
        let storage = WorkingTree::new(dir.path());

        // Act
        let result = storage.write(&storage.state(), &write(&link, "{}\n{}\n"));

        // Assert
        result.expect("nothing changed");
        assert_eq!(
            fs::read(dir.path().join("records/iwata.jsonl")).expect("the file reads"),
            b"{}\n{}\n"
        );
        assert!(
            fs::symlink_metadata(&link)
                .expect("the link is there")
                .is_symlink()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_may_not_be_written_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange: a read-only record in a directory that can be written.
        let dir = tree();
        let record = dir.path().join("records/iwata.jsonl");
        fs::set_permissions(&record, fs::Permissions::from_mode(0o444)).expect("the mode sets");
        if fs::OpenOptions::new().append(true).open(&record).is_ok() {
            // Whoever runs this may write anything, as root may: there is
            // no refusal to see.
            return;
        }
        let storage = WorkingTree::new(dir.path());
        let fresh = dir.path().join("records/suzuki.jsonl");

        // Act
        let refused = storage.write(&storage.state(), &write(&record, "{}\n{}\n"));
        let created = storage.write(&storage.state(), &write(&fresh, "{}\n"));

        // Assert
        assert!(
            matches!(
                &refused,
                Err(WriteError::Io { path, source })
                    if path == &record && source.kind() == io::ErrorKind::PermissionDenied
            ),
            "{refused:?}"
        );
        assert_eq!(fs::read(&record).expect("the file reads"), b"{}\n");
        let left: Vec<_> = fs::read_dir(dir.path().join("records"))
            .expect("the directory lists")
            .collect();
        created.expect("a file that is not there yet is created");
        assert_eq!(left.len(), 2, "no staging file is left: {left:?}");
    }

    #[test]
    fn a_write_gives_up_on_a_lock_another_writer_keeps_and_writes_nothing() {
        // Arrange: another writer holds the lock and does not let go.
        let dir = tree();
        let mut storage = WorkingTree::new(dir.path());
        storage.patience = Duration::from_millis(50);
        let lock = dir.path().join(LOCK_FILE);
        let held = Lock::acquire(lock.clone(), Duration::ZERO).expect("the lock is free");
        let record = dir.path().join("records/iwata.jsonl");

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
        let record = dir.path().join("records/iwata.jsonl");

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
        let record = dir.path().join("records/iwata.jsonl");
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
        let record = dir.path().join("records/iwata.jsonl");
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
                                within: None,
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
        let missing = storage.list(Path::new("p/records"));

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
        storage.put("p/records/iwata.jsonl", "{}\n");
        storage
            .list(Path::new("p/records"))
            .expect("the directory lists");
        let state = storage.state();
        storage.put("p/records/suzuki.jsonl", "{}\n");

        // Act
        let result = storage.write(&state, &write(Path::new("p/records/iwata.jsonl"), ""));

        // Assert
        assert!(
            matches!(&result, Err(WriteError::Changed { path }) if path == Path::new("p/records")),
            "{result:?}"
        );
        assert_eq!(
            storage.get(Path::new("p/records/iwata.jsonl")),
            Some(b"{}\n".to_vec())
        );
    }

    // --- A write of several files that fails part way ---------------------------

    /// The three files of a write, in three directories of `root`: one
    /// that is there, one that is not, and a third.
    fn three(root: &Path) -> [PathBuf; 3] {
        [
            root.join("argument").join("a.inka"),
            root.join("views").join("new.json"),
            root.join("records").join("alice.jsonl"),
        ]
    }

    /// A write of `content` to each of `paths`.
    fn writes<'p>(paths: &'p [PathBuf; 3], content: &'p [u8]) -> Vec<FileWrite<'p>> {
        paths
            .iter()
            .map(|path| FileWrite {
                path,
                content,
                within: None,
            })
            .collect()
    }

    #[test]
    fn a_staging_file_the_failing_step_left_is_named_as_left() {
        let staged = PathBuf::from("records/.iwata.jsonl.inka-stage-0");
        let failing = || WriteError::Left {
            path: PathBuf::from("records/iwata.jsonl"),
            source: io::Error::from(io::ErrorKind::PermissionDenied),
            left: vec![staged.clone()],
            changed: Vec::new(),
            unread: Vec::new(),
        };

        // Nothing written before it: the step's own leftover is the answer.
        let alone = put_back(&[], failing(), &Disk);

        let WriteError::Left { left, .. } = &alone else {
            panic!("a leftover staging file is no clean failure: {alone:?}");
        };
        assert_eq!(left, std::slice::from_ref(&staged));
        assert!(alone.to_string().contains(&staged.display().to_string()));
    }

    #[test]
    fn a_failure_with_nothing_left_stays_a_clean_failure() {
        let error = put_back(
            &[],
            WriteError::Io {
                path: PathBuf::from("records/iwata.jsonl"),
                source: io::Error::from(io::ErrorKind::PermissionDenied),
            },
            &Disk,
        );

        assert!(matches!(error, WriteError::Io { .. }), "{error:?}");
    }

    /// The files of the disk, with a replacement that fails where it is
    /// told to: at the given call, counted from the first, for the path.
    struct Faulty {
        fail: Vec<(PathBuf, usize)>,
        calls: Mutex<Vec<PathBuf>>,
        /// A file something else saves, with what it saves, at the moment
        /// the first fault strikes.
        meanwhile: Mutex<Option<(PathBuf, &'static str)>>,
        /// The directories that were synced, in the order they were.
        synced: Mutex<Vec<PathBuf>>,
        /// A directory that cannot be synced.
        unsyncable: Mutex<Option<PathBuf>>,
    }

    impl Faulty {
        fn failing(fail: &[(&Path, usize)]) -> Self {
            Self {
                fail: fail
                    .iter()
                    .map(|(path, call)| ((*path).to_owned(), *call))
                    .collect(),
                calls: Mutex::new(Vec::new()),
                meanwhile: Mutex::new(None),
                synced: Mutex::new(Vec::new()),
                unsyncable: Mutex::new(None),
            }
        }

        /// As it is, with the directory at `path` one that cannot be
        /// synced.
        fn with_a_directory_that_cannot_be_synced(self, path: &Path) -> Self {
            *self.unsyncable.lock().expect("the directory") = Some(path.to_owned());
            self
        }

        /// The directories that were synced so far, in order.
        fn synced(&self) -> Vec<PathBuf> {
            self.synced.lock().expect("the syncs").clone()
        }

        /// As it is, with `content` saved to `path` by something else when
        /// the first fault strikes.
        fn with_a_save_meanwhile(self, path: &Path, content: &'static str) -> Self {
            *self.meanwhile.lock().expect("the save") = Some((path.to_owned(), content));
            self
        }

        /// Whether this call for `path` is one that is to fail.
        fn fails(&self, path: &Path) -> bool {
            let mut calls = self.calls.lock().expect("the calls");
            calls.push(path.to_owned());
            let count = calls.iter().filter(|called| *called == path).count();
            let fails = self
                .fail
                .iter()
                .any(|(at, call)| at == path && *call == count);
            if fails && let Some((saved, content)) = self.meanwhile.lock().expect("the save").take()
            {
                fs::write(saved, content).expect("the save writes");
            }
            fails
        }
    }

    impl Replacing for Faulty {
        fn before(&self, path: &Path, destination: &Path) -> io::Result<Option<Vec<u8>>> {
            Disk.before(path, destination)
        }

        fn resolved(&self, path: &Path) -> io::Result<PathBuf> {
            Disk.resolved(path)
        }

        fn replace(
            &self,
            file: &FileWrite<'_>,
            destination: &Path,
        ) -> Result<Vec<PathBuf>, WriteError> {
            if self.fails(file.path) {
                return Err(WriteError::Io {
                    path: file.path.to_owned(),
                    source: io::Error::other("the disk is full"),
                });
            }
            Disk.replace(file, destination)
        }

        fn remove_empty_directory(&self, path: &Path) {
            Disk.remove_empty_directory(path);
        }

        fn sync_directory(&self, path: &Path) -> io::Result<()> {
            if self.unsyncable.lock().expect("the directory").as_deref() == Some(path) {
                return Err(io::Error::other("the directory cannot be synced"));
            }
            self.synced.lock().expect("the syncs").push(path.to_owned());
            Disk.sync_directory(path)
        }

        fn remove(&self, path: &Path, destination: &Path) -> io::Result<()> {
            if self.fails(path) {
                return Err(io::Error::other("the disk is full"));
            }
            Disk.remove(path, destination)
        }
    }

    #[test]
    fn a_write_whose_second_or_third_file_fails_puts_back_the_files_before_it() {
        for failing in [1, 2] {
            // Arrange: the first file is there, the others are not.
            let dir = tempfile::tempdir().expect("a temporary directory");
            let paths = three(dir.path());
            fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
            fs::write(&paths[0], "as it was\n").expect("the file writes");
            let on = Faulty::failing(&[(&paths[failing], 1)]);

            // Act
            let error = replace_all(&writes(&paths, b"new\n"), &on)
                .expect_err("one of the files cannot be replaced");

            // Assert: the error is the one of the file that failed, and
            // nothing of the write remains: the file that was there has its
            // content back, and those that were not are not there.
            assert!(
                matches!(&error, WriteError::Io { path, .. } if *path == paths[failing]),
                "{failing}: {error}"
            );
            assert!(
                error
                    .to_string()
                    .ends_with("the disk is full; nothing was written"),
                "{error}"
            );
            assert_eq!(
                fs::read_to_string(&paths[0]).expect("the file reads"),
                "as it was\n",
                "{failing}"
            );
            assert!(!paths[1].exists(), "{failing}");
            assert!(!paths[2].exists(), "{failing}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_put_back_after_a_failed_write_has_its_content_and_its_group_back() {
        use std::os::unix::fs::MetadataExt as _;

        // Arrange: the first file of a write is there, in another group of
        // the user's; the second cannot be replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let Some(group) = another_group_of_mine(&paths[0]) else {
            return without_a_second_group();
        };
        std::os::unix::fs::chown(&paths[0], None, Some(group)).expect("the group is given");
        let on = Faulty::failing(&[(&paths[1], 1)]);

        // Act: the first file is replaced, the second fails, and the first
        // is put back.
        replace_all(&writes(&paths, b"new\n"), &on).expect_err("the second cannot be replaced");

        // Assert: its content and its group are as they were.
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "as it was\n"
        );
        assert_eq!(
            fs::metadata(&paths[0]).expect("the file is there").gid(),
            group
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_working_tree_that_put_a_write_back_takes_the_next_conditional_write() {
        use std::os::unix::fs::PermissionsExt as _;

        // Arrange: a tree that has read its files, and a directory nothing
        // can be created in, where the third file of the write goes.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        for path in &paths {
            fs::create_dir_all(path.parent().expect("a directory")).expect("it creates");
        }
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let locked = paths[2].parent().expect("a directory").to_owned();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("permissions");
        if fs::write(locked.join("probe"), "").is_ok() {
            // A superuser: the permission does not bind, and there is no
            // failure to arrange.
            return;
        }
        let tree = WorkingTree::new(dir.path());
        assert_eq!(tree.read_text(&paths[0]).expect("it reads"), "as it was\n");
        assert!(tree.read(&paths[1]).is_err());

        // Act
        let error = tree
            .write(&tree.state(), &writes(&paths, b"new\n"))
            .expect_err("the third file cannot be created");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("permissions");

        // Assert: nothing of the write remains on the disk.
        assert!(matches!(error, WriteError::Io { .. }), "{error}");
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "as it was\n"
        );
        assert!(!paths[1].exists());
        assert!(!paths[2].exists());

        // Act & Assert: what the tree remembers is still what the disk
        // holds, so the same write, on the same tree, now goes through.
        tree.write(&tree.state(), &writes(&paths, b"new\n"))
            .expect("the tree is as it was read");
        for path in &paths {
            assert_eq!(fs::read_to_string(path).expect("the file reads"), "new\n");
        }
    }

    #[test]
    fn a_write_that_cannot_be_put_back_names_every_file_it_left_replaced() {
        // Arrange: the first file is there and the second is not; the third
        // cannot be replaced, and then neither can the first be put back
        // nor the second be removed.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let on = Faulty::failing(&[(&paths[2], 1), (&paths[0], 2), (&paths[1], 2)]);

        // Act
        let error = replace_all(&writes(&paths, b"new\n"), &on)
            .expect_err("the third file cannot be replaced");

        // Assert: the error is that of the file that failed, and names the
        // two that hold what the write gave them, in the order written.
        let WriteError::Left { path, left, .. } = &error else {
            panic!("expected what was left, got {error}");
        };
        assert_eq!(path, &paths[2]);
        assert_eq!(left, &paths[..2]);
        assert!(
            error.to_string().contains(&format!(
                "what was written before could not all be put back, and these are left as this \
                 write made them: {}, {}",
                paths[0].display(),
                paths[1].display()
            )),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "new\n"
        );
        assert_eq!(
            fs::read_to_string(&paths[1]).expect("the file reads"),
            "new\n"
        );
        assert!(!paths[2].exists());

        // When only one of them cannot be put back, only that one is named.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        let on = Faulty::failing(&[(&paths[2], 1), (&paths[1], 2)]);
        let error = replace_all(&writes(&paths, b"new\n"), &on).expect_err("it fails");
        assert!(
            matches!(&error, WriteError::Left { left, .. } if left == &paths[1..2]),
            "{error}"
        );
        assert!(!paths[0].exists());
    }

    #[test]
    fn a_memory_storage_writes_every_file_of_a_write_or_none() {
        // A write that is refused for what was read writes none of its
        // files; one that is taken writes them all. Nothing in between can
        // fail: the files are put in one map under one lock.
        let storage = InMemory::new();
        storage.put("project/a.inka", "as it was\n");
        assert_eq!(
            storage
                .read_text(Path::new("project/a.inka"))
                .expect("reads"),
            "as it was\n"
        );
        storage.put("project/a.inka", "edited elsewhere\n");
        let paths = [
            PathBuf::from("project/a.inka"),
            PathBuf::from("project/b.json"),
        ];
        let files: Vec<FileWrite<'_>> = paths
            .iter()
            .map(|path| FileWrite {
                path,
                content: b"new\n",
                within: None,
            })
            .collect();

        assert!(matches!(
            storage.write(&storage.state(), &files),
            Err(WriteError::Changed { .. })
        ));
        assert_eq!(storage.get(Path::new("project/b.json")), None);
        assert_eq!(
            storage.get(Path::new("project/a.inka")),
            Some(b"edited elsewhere\n".to_vec())
        );
    }

    #[test]
    fn a_file_something_else_changed_after_it_was_written_is_not_put_back_over_the_change() {
        // Arrange: the first file is there and the second is not. When the
        // third cannot be replaced, an editor has saved the first, which
        // this write had already replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let on = Faulty::failing(&[(&paths[2], 1)])
            .with_a_save_meanwhile(&paths[0], "saved by an editor\n");

        // Act
        let error = replace_all(&writes(&paths, b"new\n"), &on)
            .expect_err("the third file cannot be replaced");

        // Assert: what the editor saved is kept, and the error names the
        // file as changed meanwhile and not as nothing written. The second
        // file, which still held what the write gave it, is put back.
        let WriteError::Left {
            path,
            left,
            changed,
            ..
        } = &error
        else {
            panic!("expected what was left, got {error}");
        };
        assert_eq!(path, &paths[2]);
        assert_eq!(left, &Vec::<PathBuf>::new());
        assert_eq!(changed, &paths[..1]);
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "saved by an editor\n"
        );
        assert!(!paths[1].exists());
        assert_eq!(
            error.to_string(),
            format!(
                "failed to write {}: the disk is full; what was written before was not all put \
                 back: these were changed by something else meanwhile and are left as found: {}",
                paths[2].display(),
                paths[0].display()
            )
        );

        // A file that something else removed meanwhile is left gone, and
        // named the same way.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let on = Faulty::failing(&[]);
        let files = writes(&paths, b"new\n");
        on.replace(&files[0], &paths[0])
            .expect("the first is replaced");
        fs::remove_file(&paths[0]).expect("something else removes it");
        let error = put_back(
            &[Replaced {
                file: &files[0],
                destination: paths[0].clone(),
                before: Some(b"as it was\n".to_vec()),
                created: Vec::new(),
            }],
            WriteError::Io {
                path: paths[1].clone(),
                source: io::Error::other("the disk is full"),
            },
            &on,
        );
        assert!(
            matches!(&error, WriteError::Left { left, changed, .. }
                if left.is_empty() && changed == &paths[..1]),
            "{error}"
        );
        assert!(!paths[0].exists());
    }

    #[test]
    fn a_file_that_changed_after_it_was_read_is_found_when_it_is_to_be_replaced() {
        // Arrange: a tree has read two files. After the condition of a
        // write would have been checked, an editor saves the second.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        for path in &paths[..2] {
            fs::create_dir_all(path.parent().expect("a directory")).expect("it creates");
            fs::write(path, "as it was\n").expect("the file writes");
        }
        let tree = WorkingTree::new(dir.path());
        for path in &paths[..2] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }
        let state = tree.state();
        fs::write(&paths[1], "saved by an editor\n").expect("the file writes");

        // Act: the replacements of a write that is held to what was read.
        let files = writes(&paths, b"new\n");
        let error = replace_as_read(&files[..2], &Disk, Some(&state))
            .expect_err("the second file is not what was read");

        // Assert: the write fails as one whose condition does not hold,
        // naming the file. What the editor saved is kept, and the first
        // file, which was replaced before, is put back.
        assert!(
            matches!(&error, WriteError::Changed { path } if *path == paths[1]),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(&paths[1]).expect("the file reads"),
            "saved by an editor\n"
        );
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "as it was\n"
        );

        // A file the state does not cover is replaced whatever it holds,
        // and one written twice in a write is held to what was read once.
        fs::write(&paths[1], "as it was\n").expect("the file writes");
        let twice = [files[0], files[0], files[2]];
        replace_as_read(&twice, &Disk, Some(&state)).expect("nothing has changed");
        assert_eq!(
            fs::read_to_string(&paths[2]).expect("the file reads"),
            "new\n"
        );
    }

    #[test]
    fn a_file_written_twice_that_cannot_be_put_back_is_not_taken_for_a_change_by_another() {
        // Arrange: one file written twice in a write, then a file that
        // cannot be replaced; and the first putting back fails.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let files = [
            FileWrite {
                path: &paths[0],
                content: b"once\n",
                within: None,
            },
            FileWrite {
                path: &paths[0],
                content: b"twice\n",
                within: None,
            },
            FileWrite {
                path: &paths[2],
                content: b"new\n",
                within: None,
            },
        ];
        // The third replacement of the first path is the putting back.
        let on = Faulty::failing(&[(&paths[2], 1), (&paths[0], 3)]);

        // Act
        let error = replace_all(&files, &on).expect_err("the last file cannot be replaced");

        // Assert: the file holds what the write last gave it, and is named
        // as left by this write, not as changed by something else.
        let WriteError::Left {
            left,
            changed,
            unread,
            ..
        } = &error
        else {
            panic!("expected what was left, got {error}");
        };
        assert_eq!(left, &paths[..1]);
        assert_eq!(changed, &Vec::<PathBuf>::new());
        assert_eq!(unread, &Vec::<PathBuf>::new());
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "twice\n"
        );
    }

    #[test]
    fn a_directory_made_for_a_file_that_is_put_back_is_removed_with_it() {
        // Arrange: the second and the third file go to directories that are
        // not there; the third cannot be replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = [
            dir.path().join("argument").join("a.inka"),
            dir.path().join("views").join("deep").join("new.json"),
            dir.path().join("records").join("alice.jsonl"),
        ];
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let tree = WorkingTree::new(dir.path());
        assert_eq!(tree.read_text(&paths[0]).expect("it reads"), "as it was\n");
        // The tree has seen that the directory is not there.
        assert!(tree.list(&dir.path().join("views")).is_err());
        let on = Faulty::failing(&[(&paths[2], 1)]);

        // Act
        replace_all(&writes(&paths, b"new\n"), &on).expect_err("the third file fails");

        // Assert: nothing of the write remains, the directories it made
        // among it: the tree reads as it did.
        assert!(!dir.path().join("views").exists());
        assert!(!dir.path().join("records").exists());
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "as it was\n"
        );

        // Act & Assert: the same write on the same tree goes through.
        tree.write(&tree.state(), &writes(&paths, b"new\n"))
            .expect("the tree is as it was read");
        for path in &paths {
            assert_eq!(fs::read_to_string(path).expect("the file reads"), "new\n");
        }
    }

    #[cfg(unix)]
    #[test]
    fn two_paths_to_one_file_are_written_as_one_destination() {
        // Arrange: a file and a symbolic link to it, both read through a
        // tree and both to be written with the same content, as a format
        // of the two does.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("a.inka");
        let link = dir.path().join("b.inka");
        fs::write(&file, "as it was\n").expect("the file writes");
        std::os::unix::fs::symlink(&file, &link).expect("the link is made");
        let tree = WorkingTree::new(dir.path());
        for path in [&file, &link] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }
        let files = [
            FileWrite {
                path: &file,
                content: b"formatted\n",
                within: None,
            },
            FileWrite {
                path: &link,
                content: b"formatted\n",
                within: None,
            },
        ];

        // Act & Assert: the second path holds what the write gave the
        // first, which is no change by something else.
        tree.write(&tree.state(), &files).expect("both are written");
        assert_eq!(fs::read_to_string(&file).expect("reads"), "formatted\n");
        assert!(fs::symlink_metadata(&link).expect("is there").is_symlink());

        // A change made through one of them between the two is one.
        fs::write(&file, "as it was\n").expect("the file writes");
        let state = WorkingTree::new(dir.path());
        for path in [&file, &link] {
            state.read_text(path).expect("it reads");
        }
        let first = replace_one(&files[0], &[], &Disk, Some(&state.state())).expect("replaced");
        fs::write(&file, "saved by an editor\n").expect("the file writes");
        let error = replace_one(&files[1], &[first], &Disk, Some(&state.state()))
            .err()
            .expect("the file is not what the write gave it");
        assert!(matches!(error, WriteError::Changed { .. }), "{error}");
    }

    #[test]
    fn a_file_that_cannot_be_read_back_is_named_as_not_known() {
        /// The disk, where one path cannot be read once it was replaced.
        struct Unreadable(PathBuf, Mutex<bool>);
        impl Replacing for Unreadable {
            fn resolved(&self, path: &Path) -> io::Result<PathBuf> {
                Disk.resolved(path)
            }
            fn before(&self, path: &Path, destination: &Path) -> io::Result<Option<Vec<u8>>> {
                if path == self.0 && *self.1.lock().expect("the flag") {
                    return Err(io::Error::other("the file cannot be read"));
                }
                Disk.before(path, destination)
            }
            fn replace(
                &self,
                file: &FileWrite<'_>,
                destination: &Path,
            ) -> Result<Vec<PathBuf>, WriteError> {
                if file.path == self.0 {
                    *self.1.lock().expect("the flag") = true;
                }
                if file.path.ends_with("alice.jsonl") {
                    return Err(WriteError::Io {
                        path: file.path.to_owned(),
                        source: io::Error::other("the disk is full"),
                    });
                }
                Disk.replace(file, destination)
            }
            fn remove(&self, path: &Path, destination: &Path) -> io::Result<()> {
                Disk.remove(path, destination)
            }
            fn remove_empty_directory(&self, path: &Path) {
                Disk.remove_empty_directory(path);
            }
            fn sync_directory(&self, path: &Path) -> io::Result<()> {
                Disk.sync_directory(path)
            }
        }

        // Arrange: the first file cannot be read after it was replaced; the
        // third cannot be replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let on = Unreadable(paths[0].clone(), Mutex::new(false));

        // Act
        let error = replace_all(&writes(&paths, b"new\n"), &on).expect_err("the third fails");

        // Assert: it is named as a file whose content is not known, and not
        // as one that holds what the write gave it.
        let WriteError::Left {
            left,
            changed,
            unread,
            ..
        } = &error
        else {
            panic!("expected what was left, got {error}");
        };
        assert_eq!((left.len(), changed.len()), (0, 0));
        assert_eq!(unread, &paths[..1]);
        assert!(
            error.to_string().ends_with(&format!(
                "what was written before was not all put back: these could not be read, and \
                 may or may not be as this write made them: {}",
                paths[0].display()
            )),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_spelled_through_another_directory_is_the_file_it_leads_to() {
        // Arrange: a file, and beside it a directory with a link that leads
        // back to the file through `..`.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("a.inka");
        fs::create_dir(dir.path().join("sub")).expect("it creates");
        let link = dir.path().join("sub").join("b.inka");
        fs::write(&file, "as it was\n").expect("the file writes");
        std::os::unix::fs::symlink("../a.inka", &link).expect("the link is made");
        assert_eq!(
            destination_of(&link).expect("it resolves"),
            destination_of(&file).expect("it resolves")
        );
        let tree = WorkingTree::new(dir.path());
        for path in [&file, &link] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }
        let files = [
            FileWrite {
                path: &file,
                content: b"formatted\n",
                within: None,
            },
            FileWrite {
                path: &link,
                content: b"formatted\n",
                within: None,
            },
        ];

        // Act & Assert: the two are one destination, and both writes go
        // through; the link is still a link.
        tree.write(&tree.state(), &files).expect("both are written");
        assert_eq!(fs::read_to_string(&file).expect("reads"), "formatted\n");
        assert!(fs::symlink_metadata(&link).expect("is there").is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_pointed_elsewhere_during_a_write_does_not_move_what_is_put_back() {
        // Arrange: a link to `a`, written through; then the link is pointed
        // at `b`, and a later file of the write cannot be replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let (a, b) = (dir.path().join("a.inka"), dir.path().join("b.inka"));
        let link = dir.path().join("link.inka");
        fs::write(&a, "a as it was\n").expect("the file writes");
        fs::write(&b, "b as it was\n").expect("the file writes");
        std::os::unix::fs::symlink(&a, &link).expect("the link is made");
        let through = FileWrite {
            path: &link,
            content: b"new\n",
            within: None,
        };
        let first = replace_one(&through, &[], &Disk, None).expect("the first is replaced");
        assert_eq!(fs::read_to_string(&a).expect("reads"), "new\n");
        fs::remove_file(&link).expect("the link is removed");
        std::os::unix::fs::symlink(&b, &link).expect("the link is made again");

        // Act: the write is put back.
        let later = dir.path().join("records").join("alice.jsonl");
        let error = put_back(
            &[first],
            WriteError::Io {
                path: later.clone(),
                source: io::Error::other("the disk is full"),
            },
            &Disk,
        );

        // Assert: what was replaced is what is put back — `a` — and what
        // the link leads to now is not touched. Nothing of the write
        // remains, as the error says.
        assert!(
            matches!(&error, WriteError::Io { path, .. } if *path == later),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&a).expect("reads"), "a as it was\n");
        assert_eq!(fs::read_to_string(&b).expect("reads"), "b as it was\n");
    }

    #[test]
    fn a_directory_something_else_made_meanwhile_is_not_removed_with_the_write() {
        // Arrange: a file to be written two directories down, of which the
        // first is there, as if something else had just made it.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let outer = dir.path().join("views");
        let path = outer.join("deep").join("new.json");
        fs::create_dir(&outer).expect("it creates");

        // Act: the replacement makes what is missing, and says what it
        // made.
        let destination = destination_of(&path).expect("it resolves");
        let created = replace(
            &FileWrite {
                path: &path,
                content: b"new\n",
                within: None,
            },
            &destination,
        )
        .expect("the file is written");

        // Assert: only the directory it made is its own to remove.
        assert_eq!(created.len(), 1, "{created:?}");
        assert!(created[0].ends_with("deep"), "{created:?}");
    }

    /// The real path of `path`, as a destination is named.
    fn real(path: &Path) -> PathBuf {
        destination_of(path).expect("it resolves")
    }

    #[test]
    fn a_write_syncs_each_directory_it_changed_an_entry_of_once() {
        // Arrange: two files in one directory that is there, and one in a
        // directory two levels down that is not.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let argument = dir.path().join("argument");
        fs::create_dir(&argument).expect("it creates");
        let paths = [
            argument.join("a.inka"),
            argument.join("b.inka"),
            dir.path().join("records").join("views").join("new.json"),
        ];
        let files: Vec<FileWrite<'_>> = paths
            .iter()
            .map(|path| FileWrite {
                path,
                content: b"new\n",
                within: None,
            })
            .collect();
        let on = Faulty::failing(&[]);

        // Act
        replace_all(&files, &on).expect("the files are written");

        // Assert: the directory of the two files once, and, for the third,
        // each directory in which something was made: the root, where
        // `records` was, `records`, where `views` was, and `views`, where
        // the file is.
        let root = real(dir.path());
        assert_eq!(
            on.synced(),
            [
                root.join("argument"),
                root.clone(),
                root.join("records"),
                root.join("records").join("views"),
            ]
        );
    }

    #[test]
    fn a_directory_that_cannot_be_synced_fails_the_write_which_is_put_back() {
        // Arrange: a file that is there and one that is not, in two
        // directories, the second of which cannot be synced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        for path in &paths[..2] {
            fs::create_dir_all(path.parent().expect("a directory")).expect("it creates");
        }
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let unsyncable = real(paths[1].parent().expect("a directory"));
        let on = Faulty::failing(&[]).with_a_directory_that_cannot_be_synced(&unsyncable);

        // Act
        let error =
            replace_all(&writes(&paths, b"new\n")[..2], &on).expect_err("the write is not durable");

        // Assert: the write fails, naming the directory, and nothing of it
        // remains: a write that cannot be made durable did not happen.
        assert!(
            matches!(&error, WriteError::Io { path, .. } if *path == unsyncable),
            "{error}"
        );
        assert!(
            error
                .to_string()
                .ends_with("the directory cannot be synced; nothing was written"),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(&paths[0]).expect("the file reads"),
            "as it was\n"
        );
        assert!(!paths[1].exists());
    }

    #[test]
    fn a_tree_whose_write_left_files_behind_refuses_to_write_again() {
        // Arrange: a tree that has read a file; a write through it replaces
        // that file, fails on the next, and cannot put the first back.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        fs::create_dir_all(paths[0].parent().expect("a directory")).expect("it creates");
        fs::write(&paths[0], "as it was\n").expect("the file writes");
        let tree = WorkingTree::new(dir.path());
        assert_eq!(tree.read_text(&paths[0]).expect("it reads"), "as it was\n");
        let on = Faulty::failing(&[(&paths[2], 1), (&paths[0], 2)]);
        let files = [
            FileWrite {
                path: &paths[0],
                content: b"new\n",
                within: None,
            },
            FileWrite {
                path: &paths[2],
                content: b"new\n",
                within: None,
            },
        ];

        // Act
        let error = tree
            .write_on(&tree.state(), &files, &on)
            .expect_err("the second file cannot be replaced");
        assert!(
            matches!(&error, WriteError::Left { left, .. } if left == &paths[..1]),
            "{error}"
        );

        // Assert: the tree is one reading, and that reading is over: a
        // write through it is refused, naming the file that was left, also
        // one that would put the file right. A new tree reads the project
        // as it is and writes.
        let again = tree
            .write(&tree.state(), &files[..1])
            .expect_err("the tree does not remember the disk as it is");
        assert!(
            matches!(&again, WriteError::Changed { path } if *path == paths[0]),
            "{again}"
        );
        let fresh = WorkingTree::new(dir.path());
        assert_eq!(fresh.read_text(&paths[0]).expect("it reads"), "new\n");
        fresh
            .write(&fresh.state(), &writes(&paths, b"as it was\n")[..1])
            .expect("a new reading writes");
    }

    #[test]
    fn a_spent_tree_refuses_a_write_under_a_state_taken_before_it_was_spent() {
        // Arrange: a tree that has read two files, and a copy of its state.
        // Then a write through it leaves the first file replaced.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let paths = three(dir.path());
        for path in &paths[..2] {
            fs::create_dir_all(path.parent().expect("a directory")).expect("it creates");
            fs::write(path, "as it was\n").expect("the file writes");
        }
        let tree = WorkingTree::new(dir.path());
        for path in &paths[..2] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }
        let earlier = tree.state();
        let on = Faulty::failing(&[(&paths[2], 1), (&paths[0], 2)]);
        let files = writes(&paths, b"new\n");
        let both = [files[0], files[2]];
        let error = tree
            .write_on(&earlier, &both, &on)
            .expect_err("the second file cannot be replaced");
        assert!(matches!(error, WriteError::Left { .. }), "{error}");

        // Act: the caller still holds the state it took before, and writes
        // a file the failed write never touched.
        let again = tree
            .write(&earlier, &files[1..2])
            .expect_err("the tree is spent");

        // Assert: refused for the tree, whatever the state handed over,
        // and nothing is written.
        assert!(
            matches!(&again, WriteError::Changed { path } if *path == paths[0]),
            "{again}"
        );
        assert_eq!(
            fs::read_to_string(&paths[1]).expect("the file reads"),
            "as it was\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn two_names_of_one_file_through_a_hard_link_are_written_as_two_files() {
        // Arrange: one file under two names, both read through a tree.
        let dir = tempfile::tempdir().expect("a temporary directory");
        let (one, other) = (dir.path().join("a.inka"), dir.path().join("b.inka"));
        fs::write(&one, "as it was\n").expect("the file writes");
        fs::hard_link(&one, &other).expect("the link is made");
        assert_ne!(
            destination_of(&one).expect("it resolves"),
            destination_of(&other).expect("it resolves")
        );
        let tree = WorkingTree::new(dir.path());
        for path in [&one, &other] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }

        // Act: a write of the first name alone.
        tree.write(
            &tree.state(),
            &[FileWrite {
                path: &one,
                content: b"new\n",
                within: None,
            }],
        )
        .expect("the first name is replaced");

        // Assert: the name is given a file of its own; the other name keeps
        // the file that was there, with the old content.
        assert_eq!(fs::read_to_string(&one).expect("reads"), "new\n");
        assert_eq!(fs::read_to_string(&other).expect("reads"), "as it was\n");

        // Act & Assert: a write of both names replaces each: the second
        // still holds what was read of it, so nothing has changed for it.
        // They are two files from then on.
        let tree = WorkingTree::new(dir.path());
        fs::write(&one, "as it was\n").expect("the file writes");
        for path in [&one, &other] {
            assert_eq!(tree.read_text(path).expect("it reads"), "as it was\n");
        }
        let files = [
            FileWrite {
                path: &one,
                content: b"formatted\n",
                within: None,
            },
            FileWrite {
                path: &other,
                content: b"formatted\n",
                within: None,
            },
        ];
        tree.write(&tree.state(), &files)
            .expect("both are replaced");
        fs::write(&one, "edited\n").expect("the file writes");
        assert_eq!(fs::read_to_string(&other).expect("reads"), "formatted\n");
    }

    /// A commit's files and links, inside the records of two projects and
    /// beside them.
    fn held(mark: &str) -> (BTreeMap<PathBuf, Vec<u8>>, BTreeSet<PathBuf>) {
        let files = [
            "one/records/alice.jsonl",
            "one/records/views/ab.json",
            "one/recordsbeside/alice.jsonl",
            "one/argument/a.inka",
            "two/records/alice.jsonl",
        ];
        let links = [
            "one/records",
            "one/records/bob.jsonl",
            "one/notes",
            "two/records/bob.jsonl",
        ];
        (
            files
                .iter()
                .map(|path| (PathBuf::from(path), mark.as_bytes().to_vec()))
                .collect(),
            links.iter().map(PathBuf::from).collect(),
        )
    }

    fn commit_with_a_parent(mark: &str) -> Committed {
        let (head, links) = held(mark);
        let (files, parent_links) = held("parent");
        Committed {
            id: "2222222".to_owned(),
            full_id: String::new(),
            head,
            links,
            submodules: BTreeSet::new(),
            parents: vec![Parent {
                id: "1111111".to_owned(),
                full_id: String::new(),
                files,
                links: parent_links,
                submodules: BTreeSet::new(),
            }],
        }
    }

    /// The paths of what `committed` holds, with `/`: of the commit and of
    /// its one parent, the files and then the links of each.
    fn paths_of(committed: &Committed) -> [Vec<String>; 4] {
        fn names<'p>(paths: impl Iterator<Item = &'p PathBuf>) -> Vec<String> {
            paths
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect()
        }
        let parent = &committed.parents[0];
        [
            names(committed.head.keys()),
            names(committed.links.iter()),
            names(parent.files.keys()),
            names(parent.links.iter()),
        ]
    }

    const FILES_OF_ONE: [&str; 2] = ["one/records/alice.jsonl", "one/records/views/ab.json"];
    const LINKS_OF_ONE: [&str; 2] = ["one/records", "one/records/bob.jsonl"];

    #[test]
    fn the_history_in_memory_is_given_for_each_path_asked_for_and_for_none_without_one() {
        // Arrange
        let storage = InMemory::new();
        storage.set_history(Ok(commit_with_a_parent("head")));
        let project = Path::new("one");

        // Act: one file and one directory; then no path.
        let both = storage
            .committed(
                project,
                &[Path::new("records/alice.jsonl"), Path::new("records/views")],
            )
            .expect("the history is read");
        let none = storage
            .committed(project, &[])
            .expect("the history is read");

        // Assert
        assert_eq!(
            paths_of(&both),
            [
                FILES_OF_ONE.map(str::to_owned).to_vec(),
                Vec::new(),
                FILES_OF_ONE.map(str::to_owned).to_vec(),
                Vec::new(),
            ]
        );
        assert!(paths_of(&none).iter().all(Vec::is_empty));
    }

    #[test]
    fn a_commit_in_memory_given_without_a_full_id_has_its_short_id_for_one() {
        // Arrange: a history whose commits have a short id alone, and one
        // whose commits have a full id as well.
        let short_alone = InMemory::new();
        short_alone.set_history(Ok(commit_with_a_parent("head")));
        let with_full_ids = InMemory::new();
        let mut committed = commit_with_a_parent("head");
        committed.full_id = "2222222222222222".to_owned();
        committed.parents[0].full_id = "1111111111111111".to_owned();
        with_full_ids.set_history(Ok(committed));
        let ids = |storage: &InMemory| {
            let committed = storage
                .committed(Path::new("one"), &[])
                .expect("the history is read");
            let parent = &committed.parents[0];
            [
                (committed.id.clone(), committed.full_id.clone()),
                (parent.id.clone(), parent.full_id.clone()),
            ]
        };
        let pair = |id: &str, full_id: &str| (id.to_owned(), full_id.to_owned());

        // Act / Assert: two commits a test names differently are two
        // commits to a caller that tells them apart by the full id.
        assert_eq!(
            ids(&short_alone),
            [pair("2222222", "2222222"), pair("1111111", "1111111")]
        );
        assert_eq!(
            ids(&with_full_ids),
            [
                pair("2222222", "2222222222222222"),
                pair("1111111", "1111111111111111")
            ]
        );
    }

    #[test]
    fn the_history_in_memory_is_given_for_one_directory_of_one_project() {
        // Arrange
        let storage = InMemory::new();
        storage.set_history(Ok(commit_with_a_parent("head")));

        // Act
        let committed = storage
            .committed(Path::new("one"), &[Path::new("records")])
            .expect("the history is read");

        // Assert: the files and the links at the directory or under it, of
        // the commit and of its parent, and none of another project or of a
        // directory whose name only starts the same.
        assert_eq!(
            paths_of(&committed),
            [
                FILES_OF_ONE.map(str::to_owned).to_vec(),
                LINKS_OF_ONE.map(str::to_owned).to_vec(),
                FILES_OF_ONE.map(str::to_owned).to_vec(),
                LINKS_OF_ONE.map(str::to_owned).to_vec(),
            ]
        );
        assert_eq!(
            committed.head[Path::new("one/records/alice.jsonl")],
            b"head"
        );
        assert_eq!(committed.parents[0].id, "1111111");
    }

    #[test]
    fn the_range_in_memory_is_given_commit_by_commit_for_one_directory_of_one_project() {
        // Arrange: two commits of a range.
        let storage = InMemory::new();
        storage.set_range(Ok(Range {
            since: "0000000".to_owned(),
            head: "bbbbbbb".to_owned(),
            steps: vec![
                Step {
                    id: "aaaaaaa".to_owned(),
                    committed: commit_with_a_parent("first"),
                },
                Step {
                    id: "bbbbbbb".to_owned(),
                    committed: commit_with_a_parent("second"),
                },
            ],
        }));

        // Act
        let mut given = Vec::new();
        let ends = storage
            .committed_since(
                Path::new("one"),
                &[Path::new("records")],
                "base",
                &mut |step| {
                    given.push(step);
                },
            )
            .expect("the range is read");

        // Assert: the ends, and each commit in its order with what is at
        // the directory or under it and nothing else.
        assert_eq!(
            ends,
            Ends {
                since: "0000000".to_owned(),
                since_commit: "0000000".to_owned(),
                head: "bbbbbbb".to_owned(),
                head_commit: "bbbbbbb".to_owned(),
            }
        );
        let ids: Vec<&str> = given.iter().map(|step| step.id.as_str()).collect();
        assert_eq!(ids, ["aaaaaaa", "bbbbbbb"]);
        for (step, mark) in given.iter().zip(["first", "second"]) {
            assert_eq!(
                paths_of(&step.committed),
                [
                    FILES_OF_ONE.map(str::to_owned).to_vec(),
                    LINKS_OF_ONE.map(str::to_owned).to_vec(),
                    FILES_OF_ONE.map(str::to_owned).to_vec(),
                    LINKS_OF_ONE.map(str::to_owned).to_vec(),
                ]
            );
            assert_eq!(
                step.committed.head[Path::new("one/records/alice.jsonl")],
                mark.as_bytes()
            );
        }
    }

    #[test]
    fn the_range_in_memory_hands_on_the_commits_that_change_something_at_the_paths_asked_for() {
        // Arrange: a commit that changes only a file outside the paths; one
        // that changes a record file; a merge that holds what its first
        // parent holds and not what the second does; a merge that holds
        // what both its parents hold; and a commit without a parent.
        let held = |records: &str, notes: &str| -> BTreeMap<PathBuf, Vec<u8>> {
            [
                ("one/records/alice.jsonl", records),
                ("one/inka.toml", "manifest"),
                ("one/notes.txt", notes),
            ]
            .into_iter()
            .map(|(path, content)| (PathBuf::from(path), content.as_bytes().to_vec()))
            .collect()
        };
        let step = |id: &str, head: BTreeMap<PathBuf, Vec<u8>>, parents: Vec<_>| Step {
            id: id.to_owned(),
            committed: Committed {
                id: id.to_owned(),
                head,
                parents: (parents.into_iter().enumerate())
                    .map(|(order, files)| Parent {
                        id: format!("parent {order}"),
                        files,
                        ..Parent::default()
                    })
                    .collect(),
                ..Committed::default()
            },
        };
        let storage = InMemory::new();
        storage.set_range(Ok(Range {
            since: "0000000".to_owned(),
            head: "eeeeeee".to_owned(),
            steps: vec![
                step("aaaaaaa", held("one", "new"), vec![held("one", "old")]),
                step("bbbbbbb", held("one two", "new"), vec![held("one", "new")]),
                step(
                    "ccccccc",
                    held("one", "new"),
                    vec![held("one", "new"), held("one two", "new")],
                ),
                step(
                    "ddddddd",
                    held("one", "new"),
                    vec![held("one", "new"), held("one", "old")],
                ),
                step("eeeeeee", held("one", "new"), Vec::new()),
            ],
        }));

        // Act
        let mut given = Vec::new();
        storage
            .committed_since(
                Path::new("one"),
                &[Path::new("records"), Path::new("inka.toml")],
                "base",
                &mut |step| given.push(step.id),
            )
            .expect("the range is read");

        // Assert: the commit that changes nothing at the paths is passed
        // over, and so is the merge that is as both its parents there.
        assert_eq!(given, ["bbbbbbb", "ccccccc", "eeeeeee"]);
    }

    #[test]
    fn the_range_in_memory_gives_no_commit_when_no_path_is_asked_for() {
        // Arrange: a range of one commit, and one that cannot be read.
        let storage = InMemory::new();
        storage.set_range(Ok(Range {
            since: "0000000".to_owned(),
            head: "aaaaaaa".to_owned(),
            steps: vec![Step {
                id: "aaaaaaa".to_owned(),
                committed: commit_with_a_parent("first"),
            }],
        }));

        // Act
        let mut given = Vec::new();
        let ends = storage.committed_since(Path::new("one"), &[], "base", &mut |step| {
            given.push(step);
        });
        storage.set_range(Err(RangeError::NotAnAncestor));
        let unread = storage.committed_since(Path::new("one"), &[], "base", &mut |step| {
            given.push(step);
        });

        // Assert: no commit changes anything at no path, as in the history
        // of a working tree; the ends and the error are as they were given.
        assert_eq!(given, []);
        assert_eq!(
            ends,
            Ok(Ends {
                since: "0000000".to_owned(),
                since_commit: "0000000".to_owned(),
                head: "aaaaaaa".to_owned(),
                head_commit: "aaaaaaa".to_owned(),
            })
        );
        assert_eq!(unread, Err(RangeError::NotAnAncestor));
    }

    #[test]
    fn a_pinned_storage_gives_the_history_and_the_range_of_the_storage_it_holds() {
        // Arrange
        let storage = InMemory::new();
        storage.set_history(Ok(commit_with_a_parent("head")));
        storage.set_range(Ok(Range {
            since: "0000000".to_owned(),
            head: "aaaaaaa".to_owned(),
            steps: vec![Step {
                id: "aaaaaaa".to_owned(),
                committed: commit_with_a_parent("first"),
            }],
        }));
        let pinned = Pinned::new(&storage);
        let (project, dir) = (Path::new("one"), &[Path::new("records")][..]);

        // Act / Assert: the same answers as the storage gives.
        assert_eq!(
            pinned.committed(project, dir),
            storage.committed(project, dir)
        );
        let mut through = Vec::new();
        let mut direct = Vec::new();
        let ends = pinned.committed_since(project, dir, "base", &mut |step| through.push(step));
        assert_eq!(
            ends,
            storage.committed_since(project, dir, "base", &mut |step| direct.push(step))
        );
        assert_eq!(through.len(), 1);
        assert_eq!(through, direct);

        // Act / Assert: and the same reasons when they cannot be read.
        storage.set_history(Err(Unread::Parent));
        storage.set_range(Err(RangeError::NotAnAncestor));
        assert_eq!(pinned.committed(project, dir), Err(Unread::Parent));
        let mut given = Vec::new();
        assert_eq!(
            pinned.committed_since(project, dir, "base", &mut |step| given.push(step)),
            Err(RangeError::NotAnAncestor)
        );
        assert_eq!(given, []);
    }

    #[test]
    fn a_storage_that_keeps_no_history_says_so_for_a_range_and_gives_no_commit() {
        // Arrange: a reader with the default of the interface.
        struct NoHistory;
        impl ReadText for NoHistory {
            fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
                Err(io::Error::new(io::ErrorKind::NotFound, "no such file"))
            }
            fn list(&self, _: &Path) -> io::Result<Vec<Entry>> {
                Err(io::Error::new(io::ErrorKind::NotFound, "no such directory"))
            }
        }
        let (project, dir) = (Path::new("one"), &[Path::new("records")][..]);

        // Act / Assert
        let mut given = Vec::new();
        assert_eq!(NoHistory.committed(project, dir), Err(Unread::NotKept));
        assert_eq!(
            NoHistory.committed_since(project, dir, "base", &mut |step| given.push(step)),
            Err(RangeError::Unread(Unread::NotKept))
        );
        assert_eq!(given, []);
    }
}

#[cfg(test)]
mod regular_files {
    use super::*;

    #[test]
    fn a_listed_name_of_any_kind_is_not_an_absent_file() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let views = dir.path().join("views");
        fs::create_dir(&views).expect("the directory is created");
        fs::create_dir(views.join("a.json")).expect("the directory is created");
        let tree = WorkingTree::new(dir.path());
        // The listing holds `a.json`, as a directory: a file of that name is
        // not absent there, so a write of it is not covered by the listing.
        tree.list(&views).expect("listed");
        let state = tree.state();
        assert!(!state.covers(&views.join("a.json")));
        assert!(state.covers(&views.join("b.json")));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_refused_without_waiting_for_a_writer() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let pipe = dir.path().join("pipe.jsonl");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        let failure = read_regular(&pipe, true).expect_err("a pipe is not read");
        assert_eq!(failure.kind(), io::ErrorKind::InvalidInput);
        assert!(DiskText.read(&pipe).is_err());
        let file = dir.path().join("file.jsonl");
        fs::write(&file, "{}\n").expect("written");
        assert_eq!(read_regular(&file, true).expect("read"), b"{}\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_read_that_became_a_pipe_has_changed() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("a.inka");
        fs::write(&file, "a").expect("written");
        let tree = WorkingTree::new(dir.path());
        tree.read(&file).expect("read");
        let state = tree.state();
        fs::remove_file(&file).expect("removed");
        let made = std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        assert_eq!(state.first_change(&DiskText), Some(file));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_destination_that_became_a_pipe_fails_without_waiting() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let pipe = dir.path().join("a.jsonl");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        // What the old content was, read for a rollback: refused at once.
        let before = Disk.before(&pipe, &pipe).expect_err("a pipe is not read");
        assert_eq!(before.kind(), io::ErrorKind::InvalidInput);
        // Staging a replacement of it: refused at once, and nothing staged.
        assert!(stage(&pipe).is_err());
        let left: Vec<_> = fs::read_dir(dir.path())
            .expect("listed")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("a.jsonl")]);
        // Syncing a directory that became a pipe: refused at once too.
        assert!(sync_directory(&pipe).is_err());
        // A file not there yet is still created.
        assert_eq!(
            Disk.before(&dir.path().join("new.jsonl"), &dir.path().join("new.jsonl"))
                .expect("read"),
            None
        );
    }
}

/// A write that stays under a directory through no link
/// ([`FileWrite::within`]).
#[cfg(test)]
mod within {
    use super::*;

    const AS_READ: &str = "as read\n";

    /// A project with one file in a directory of its own, and beside the
    /// project a directory that is not part of it, with a file of the same
    /// name and the same bytes.
    struct Places {
        _dir: tempfile::TempDir,
        root: PathBuf,
        /// `sub/policy.txt` in the project.
        file: PathBuf,
        /// The directory outside the project.
        outside: PathBuf,
        /// `policy.txt` in the directory outside.
        target: PathBuf,
    }

    fn places() -> Places {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let root = dir.path().join("project");
        let outside = dir.path().join("outside");
        fs::create_dir_all(root.join("sub")).expect("the directory is created");
        fs::create_dir(&outside).expect("the directory is created");
        let (file, target) = (root.join("sub/policy.txt"), outside.join("policy.txt"));
        fs::write(&file, AS_READ).expect("the file is written");
        fs::write(&target, AS_READ).expect("the file is written");
        Places {
            _dir: dir,
            root,
            file,
            outside,
            target,
        }
    }

    /// A write of `new` to `path`, which stays under `root`.
    fn held<'p>(path: &'p Path, root: &'p Path) -> [FileWrite<'p>; 1] {
        [FileWrite {
            path,
            content: b"new\n",
            within: Some(root),
        }]
    }

    /// Why `result` was refused.
    fn reason(result: Result<(), WriteError>) -> String {
        match result {
            Err(WriteError::Refused { reason, .. }) => reason,
            other => panic!("the write is refused: {other:?}"),
        }
    }

    /// The names in `dir`, the lock file aside.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("the directory lists")
            .map(|entry| entry.expect("an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| name != LOCK_FILE)
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_held_under_its_root_is_replaced_and_one_not_there_is_created() {
        // Arrange
        let places = places();
        let new = places.root.join("made/for/it.txt");
        let storage = WorkingTree::new(&places.root);
        storage.read(&places.file).expect("the file reads");

        // Act
        let replaced = storage.write(&storage.state(), &held(&places.file, &places.root));
        let created = storage.write(&storage.state(), &held(&new, &places.root));

        // Assert
        replaced.expect("the file is replaced");
        created.expect("the file is created");
        assert_eq!(fs::read_to_string(&places.file).expect("reads"), "new\n");
        assert_eq!(fs::read_to_string(&new).expect("reads"), "new\n");
        assert_eq!(names(&places.root.join("sub")), ["policy.txt"]);
    }

    #[test]
    fn a_path_that_is_not_under_the_root_by_names_alone_is_refused() {
        // Arrange: a path beside the root, and one that leaves it by `..`.
        let places = places();
        let beside = places.target.clone();
        let through = places.root.join("..").join("outside").join("policy.txt");
        let storage = WorkingTree::new(&places.root);

        // Act
        let beside = storage.write(&storage.state(), &held(&beside, &places.root));
        let through = storage.write(&storage.state(), &held(&through, &places.root));
        let itself = storage.write(&storage.state(), &held(&places.root, &places.root));

        // Assert
        for refused in [beside, through, itself] {
            let reason = reason(refused);
            assert!(reason.contains("is not inside"), "{reason}");
        }
        assert_eq!(fs::read_to_string(&places.target).expect("reads"), AS_READ);
        assert_eq!(names(&places.outside), ["policy.txt"]);
    }

    #[test]
    fn a_path_under_a_git_directory_is_refused_and_nothing_is_made_there() {
        // Arrange: a `.git` that is there, and one that is not, however it
        // is written.
        let places = places();
        fs::create_dir(places.root.join(".git")).expect("the directory is created");
        let hook = places.root.join(".git/hooks/pre-commit");
        let nested = places.root.join("sub/.GIT/config");
        let storage = WorkingTree::new(&places.root);

        // Act
        let hook = storage.write(&storage.state(), &held(&hook, &places.root));
        let nested = storage.write(&storage.state(), &held(&nested, &places.root));

        // Assert
        for refused in [hook, nested] {
            let reason = reason(refused);
            assert!(reason.ends_with("is in a .git directory"), "{reason}");
        }
        assert_eq!(names(&places.root.join(".git")), Vec::<String>::new());
        assert_eq!(names(&places.root.join("sub")), ["policy.txt"]);
    }

    #[test]
    fn something_that_is_no_file_or_no_directory_on_the_way_is_refused() {
        // Arrange: a directory where the file is to be, and a file where a
        // directory is.
        let places = places();
        let directory = places.root.join("sub");
        let below = places.file.join("deeper.txt");
        let storage = WorkingTree::new(&places.root);

        // Act
        let directory = storage.write(&storage.state(), &held(&directory, &places.root));
        let below = storage.write(&storage.state(), &held(&below, &places.root));

        // Assert
        let directory = reason(directory);
        assert!(directory.ends_with("is not a regular file"), "{directory}");
        let below = reason(below);
        assert!(below.ends_with("is not a directory"), "{below}");
        assert_eq!(fs::read_to_string(&places.file).expect("reads"), AS_READ);
    }

    #[test]
    fn a_file_refused_after_others_of_the_write_has_them_put_back() {
        // Arrange: the second file of the write is in `.git`.
        let places = places();
        let hook = places.root.join(".git/hooks/pre-commit");
        let files = [
            held(&places.file, &places.root)[0],
            held(&hook, &places.root)[0],
        ];
        let storage = WorkingTree::new(&places.root);

        // Act
        let result = storage.write(&storage.state(), &files);

        // Assert: refused, with nothing of the write remaining.
        let error = result.expect_err("the write is refused");
        assert!(
            matches!(&error, WriteError::Refused { path, .. } if *path == hook),
            "{error}"
        );
        assert!(
            error
                .to_string()
                .ends_with("is in a .git directory; nothing was written"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&places.file).expect("reads"), AS_READ);
        assert!(!places.root.join(".git").exists());
    }

    #[test]
    fn the_storage_in_memory_holds_a_file_to_its_root_by_its_names() {
        // Arrange
        let root = Path::new("/project");
        let inside = root.join("sub/policy.txt");
        let outside = Path::new("/outside/policy.txt");
        let leaving = root.join("../outside/policy.txt");
        let hook = root.join(".git/hooks/pre-commit");
        let storage = InMemory::new();
        storage.put(outside, AS_READ);

        // Act
        let written = storage.write(&storage.state(), &held(&inside, root));
        let refused = [outside, &leaving, &hook].map(|path| {
            // Each with a file that could be written, which is not.
            let other = root.join("other.txt");
            let files = [held(&other, root)[0], held(path, root)[0]];
            storage.write(&storage.state(), &files)
        });
        let free = storage.write(
            &storage.state(),
            &[FileWrite {
                path: outside,
                content: b"new\n",
                within: None,
            }],
        );

        // Assert: refused with nothing written, and written without a root
        // as it always was.
        written.expect("a file under the root is written");
        assert_eq!(storage.get(&inside).as_deref(), Some(&b"new\n"[..]));
        let before_free = refused.map(reason);
        assert!(before_free[0].contains("is not inside"), "{before_free:?}");
        assert!(before_free[1].contains("is not inside"), "{before_free:?}");
        assert!(
            before_free[2].ends_with("is in a .git directory"),
            "{before_free:?}"
        );
        assert_eq!(storage.get(&root.join("other.txt")), None);
        assert_eq!(storage.get(&hook), None);
        free.expect("a file with no root is written where it is");
        assert_eq!(storage.get(outside).as_deref(), Some(&b"new\n"[..]));
    }

    #[cfg(unix)]
    mod links {
        use std::os::unix::fs::symlink;

        use super::*;

        /// `sub/policy.txt` made a link to the file outside.
        fn file_linked(places: &Places) {
            fs::remove_file(&places.file).expect("the file is removed");
            symlink(&places.target, &places.file).expect("the link is made");
        }

        /// `sub` made a link to the directory outside, with what it was
        /// kept beside it.
        fn directory_linked(places: &Places) {
            let sub = places.root.join("sub");
            fs::rename(&sub, places.root.join("sub-as-it-was")).expect("the directory moves");
            symlink(&places.outside, &sub).expect("the link is made");
        }

        fn is_link(path: &Path) -> bool {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink())
        }

        #[test]
        fn a_destination_that_is_a_link_is_refused_and_what_it_leads_to_is_as_it_was() {
            // Arrange: the link leads to a file of the same bytes, so
            // nothing that was read has changed.
            let places = places();
            let storage = WorkingTree::new(&places.root);
            storage.read(&places.file).expect("the file reads");
            file_linked(&places);

            // Act
            let result = storage.write(&storage.state(), &held(&places.file, &places.root));

            // Assert
            let reason = reason(result);
            assert!(
                reason.ends_with("policy.txt is a link, and the write goes through none"),
                "{reason}"
            );
            assert_eq!(fs::read_to_string(&places.target).expect("reads"), AS_READ);
            assert!(is_link(&places.file));
            assert_eq!(names(&places.outside), ["policy.txt"]);
            assert_eq!(names(&places.root.join("sub")), ["policy.txt"]);
        }

        #[test]
        fn a_link_to_a_file_that_is_not_there_is_refused_and_nothing_is_created() {
            // Arrange
            let places = places();
            fs::remove_file(&places.target).expect("the target is removed");
            file_linked(&places);
            let storage = WorkingTree::new(&places.root);

            // Act
            let result = storage.write(&storage.state(), &held(&places.file, &places.root));

            // Assert
            let reason = reason(result);
            assert!(reason.contains("is a link"), "{reason}");
            assert_eq!(names(&places.outside), Vec::<String>::new());
        }

        #[test]
        fn a_directory_on_the_way_that_is_a_link_is_refused_for_a_file_there_or_not() {
            // Arrange: `sub` leads outside, where a file of the name is
            // and another is not.
            let places = places();
            let storage = WorkingTree::new(&places.root);
            storage.read(&places.file).expect("the file reads");
            directory_linked(&places);
            let new = places.root.join("sub/deeper/new.txt");

            // Act
            let there = storage.write(&storage.state(), &held(&places.file, &places.root));
            let not_there = storage.write(&storage.state(), &held(&new, &places.root));

            // Assert
            for refused in [there, not_there] {
                let reason = reason(refused);
                assert!(
                    reason.ends_with("sub is a link, and the write goes through none"),
                    "{reason}"
                );
            }
            assert_eq!(fs::read_to_string(&places.target).expect("reads"), AS_READ);
            assert_eq!(names(&places.outside), ["policy.txt"]);
        }

        #[test]
        fn a_link_to_another_file_of_the_project_is_refused_too() {
            // Arrange: no link is written through, wherever it leads.
            let places = places();
            let other = places.root.join("other.txt");
            fs::write(&other, AS_READ).expect("the file is written");
            fs::remove_file(&places.file).expect("the file is removed");
            symlink(&other, &places.file).expect("the link is made");
            let storage = WorkingTree::new(&places.root);

            // Act
            let result = storage.write(&storage.state(), &held(&places.file, &places.root));

            // Assert
            let reason = reason(result);
            assert!(reason.contains("is a link"), "{reason}");
            assert_eq!(fs::read_to_string(&other).expect("reads"), AS_READ);
        }

        #[test]
        fn a_root_reached_through_a_link_is_written_under() {
            // Arrange: the root is trusted, links on the way to it too.
            let places = places();
            let alias = places.outside.join("alias");
            symlink(&places.root, &alias).expect("the link is made");
            let file = alias.join("sub/policy.txt");
            let storage = WorkingTree::new(&alias);

            // Act
            let result = storage.write(&storage.state(), &held(&file, &alias));

            // Assert
            result.expect("the file is replaced");
            assert_eq!(fs::read_to_string(&places.file).expect("reads"), "new\n");
        }

        #[test]
        fn a_write_that_names_no_root_goes_through_a_link_as_it_always_did() {
            // Arrange: the same links, and writes that are held to nothing.
            let through_file = places();
            file_linked(&through_file);
            let through_directory = places();
            directory_linked(&through_directory);

            // Act
            let write = |places: &Places| {
                let storage = WorkingTree::new(&places.root);
                storage.write(
                    &storage.state(),
                    &[FileWrite {
                        path: &places.file,
                        content: b"new\n",
                        within: None,
                    }],
                )
            };
            let file = write(&through_file);
            let directory = write(&through_directory);

            // Assert: what each link leads to is replaced, and the link
            // stays.
            file.expect("written through the link");
            directory.expect("written through the link");
            for places in [&through_file, &through_directory] {
                assert_eq!(fs::read_to_string(&places.target).expect("reads"), "new\n");
            }
            assert!(is_link(&through_file.file));
            assert!(is_link(&through_directory.root.join("sub")));
        }

        /// The disk, with something done to it once the content of a
        /// destination was read to be compared: after the storage held the
        /// path to its root, and before it replaces the file.
        struct SwappedAfterTheComparison<F: Fn()>(F);

        impl<F: Fn()> Replacing for SwappedAfterTheComparison<F> {
            fn resolved(&self, path: &Path) -> io::Result<PathBuf> {
                Disk.resolved(path)
            }
            fn before(&self, path: &Path, destination: &Path) -> io::Result<Option<Vec<u8>>> {
                let before = Disk.before(path, destination);
                (self.0)();
                before
            }
            fn replace(
                &self,
                file: &FileWrite<'_>,
                destination: &Path,
            ) -> Result<Vec<PathBuf>, WriteError> {
                Disk.replace(file, destination)
            }
            fn remove(&self, path: &Path, destination: &Path) -> io::Result<()> {
                Disk.remove(path, destination)
            }
            fn remove_empty_directory(&self, path: &Path) {
                Disk.remove_empty_directory(path);
            }
            fn sync_directory(&self, path: &Path) -> io::Result<()> {
                Disk.sync_directory(path)
            }
        }

        #[test]
        fn a_file_swapped_for_a_link_after_it_was_compared_is_not_written_through() {
            // Arrange
            let places = places();
            let storage = WorkingTree::new(&places.root);
            storage.read(&places.file).expect("the file reads");
            let swap = SwappedAfterTheComparison(|| file_linked(&places));

            // Act
            let result =
                storage.write_on(&storage.state(), &held(&places.file, &places.root), &swap);

            // Assert: refused at the last look before the rename, with the
            // staging file gone.
            let reason = reason(result);
            assert!(reason.contains("is a link"), "{reason}");
            assert_eq!(fs::read_to_string(&places.target).expect("reads"), AS_READ);
            assert!(is_link(&places.file));
            assert_eq!(names(&places.outside), ["policy.txt"]);
            assert_eq!(names(&places.root.join("sub")), ["policy.txt"]);
        }

        #[test]
        fn a_directory_swapped_for_a_link_after_the_file_was_compared_is_not_written_through() {
            // Arrange
            let places = places();
            let storage = WorkingTree::new(&places.root);
            storage.read(&places.file).expect("the file reads");
            let swap = SwappedAfterTheComparison(|| directory_linked(&places));

            // Act
            let result =
                storage.write_on(&storage.state(), &held(&places.file, &places.root), &swap);

            // Assert
            let reason = reason(result);
            assert!(reason.contains("sub is a link"), "{reason}");
            assert_eq!(fs::read_to_string(&places.target).expect("reads"), AS_READ);
            assert_eq!(names(&places.outside), ["policy.txt"]);
        }

        #[test]
        fn a_directory_swapped_for_a_link_to_another_of_the_project_is_not_written_through() {
            // Arrange: after the file was compared, `sub` becomes a link to
            // another directory inside the project, which holds a file of
            // the same name and the same bytes.
            let places = places();
            let other = places.root.join("other");
            fs::create_dir(&other).expect("the directory is created");
            fs::write(other.join("policy.txt"), AS_READ).expect("the file is written");
            let storage = WorkingTree::new(&places.root);
            storage.read(&places.file).expect("the file reads");
            let swap = SwappedAfterTheComparison(|| {
                let sub = places.root.join("sub");
                fs::rename(&sub, places.root.join("sub-as-it-was")).expect("it moves");
                symlink(&other, &sub).expect("the link is made");
            });

            // Act
            let result =
                storage.write_on(&storage.state(), &held(&places.file, &places.root), &swap);

            // Assert: under the root is not enough.
            let reason = reason(result);
            assert!(reason.contains("sub is a link"), "{reason}");
            assert_eq!(
                fs::read_to_string(other.join("policy.txt")).expect("reads"),
                AS_READ
            );
            assert_eq!(names(&other), ["policy.txt"]);
        }

        #[test]
        fn a_name_that_resolves_to_another_directory_of_the_project_is_refused() {
            // Arrange: `sub` is seen to be a directory and no link, and is
            // then resolved to another directory of the project — what the
            // disk answers when the name is swapped for a link between the
            // two looks, and swapped back after them.
            let places = places();
            let real_root = fs::canonicalize(&places.root).expect("the root resolves");
            let other = real_root.join("other");
            fs::create_dir(&other).expect("the directory is created");
            fs::write(other.join("policy.txt"), AS_READ).expect("the file is written");
            let names = [
                std::ffi::OsStr::new("sub"),
                std::ffi::OsStr::new("policy.txt"),
            ];
            let elsewhere = |path: &Path| {
                if path.ends_with("sub") {
                    Ok(other.clone())
                } else {
                    fs::canonicalize(path)
                }
            };

            // Act
            let swapped = held_below(&places.file, &real_root, &names, &elsewhere);
            let as_it_is = held_below(&places.file, &real_root, &names, &|path| {
                fs::canonicalize(path)
            });

            // Assert: refused though it is under the root, with no link on
            // the way to it; and the directory itself is its destination.
            let Err(WriteError::Refused { reason, .. }) = swapped else {
                panic!("a name that leads elsewhere is refused: {swapped:?}");
            };
            assert!(
                reason.ends_with("other, and the write goes through no link"),
                "{reason}"
            );
            assert_eq!(
                as_it_is.expect("held"),
                real_root.join("sub").join("policy.txt")
            );
        }

        #[test]
        fn an_existing_file_is_not_put_back_through_a_link() {
            // Arrange: a file that was there is replaced; then the
            // directory it is in is swapped for a link to one outside that
            // has a file of that name with what the write gave it.
            let places = places();
            let file = held(&places.file, &places.root);
            let first = replace_one(&file[0], &[], &Disk, None).expect("the file is replaced");
            assert_eq!(first.before.as_deref(), Some(AS_READ.as_bytes()));
            directory_linked(&places);
            fs::write(&places.target, "new\n").expect("the file is written");

            // Act: a later file of the write fails, and the write is put
            // back.
            let later = places.root.join("later.txt");
            let error = put_back(
                &[first],
                WriteError::Io {
                    path: later,
                    source: io::Error::other("the disk is full"),
                },
                &Disk,
            );

            // Assert: the file outside keeps its bytes, and the write says
            // what it left.
            assert!(
                matches!(&error, WriteError::Left { left, .. } if *left == [places.file.clone()]),
                "{error}"
            );
            assert_eq!(fs::read_to_string(&places.target).expect("reads"), "new\n");
            assert_eq!(names(&places.outside), ["policy.txt"]);
        }

        #[test]
        fn a_staging_file_of_a_held_write_that_its_name_no_longer_reaches_is_left() {
            // Arrange: a staging file; one that is gone from under its
            // name; and one whose name leads to another file.
            let places = places();
            let sub = places.root.join("sub");
            let (staged, out) = stage(&places.file).expect("a staging file creates");
            let which = identity(&out.metadata().expect("the metadata"));
            let gone = sub.join(".inka-gone.inka-tmp");
            let (other, _other) = stage(&places.file).expect("a staging file creates");

            // Act
            let not_there = unstaged(&gone, which, true);
            let another = unstaged(&other, which, true);
            let found = unstaged(&staged, which, true);
            let not_held = unstaged(&gone, which, false);

            // Assert: only the file that was staged is removed and said
            // to be gone; a write that is not held takes a missing one for
            // gone, as it did.
            assert!(!not_there);
            assert!(!another);
            assert!(other.exists());
            assert!(found);
            assert!(!staged.exists());
            assert!(not_held);
        }

        #[test]
        fn a_file_that_was_not_there_is_not_removed_through_a_link_when_it_is_put_back() {
            // Arrange: a file the write created, and then the directory it
            // is in swapped for a link to one outside that has a file of
            // that name with what the write gave it.
            let places = places();
            let new = places.root.join("sub/new.txt");
            let file = held(&new, &places.root);
            let first = replace_one(&file[0], &[], &Disk, None).expect("the file is created");
            directory_linked(&places);
            fs::write(places.outside.join("new.txt"), "new\n").expect("the file is written");

            // Act
            let error = put_back(
                &[first],
                WriteError::Io {
                    path: places.file.clone(),
                    source: io::Error::other("the disk is full"),
                },
                &Disk,
            );

            // Assert: the file outside is not removed, and the write says
            // what it left.
            assert!(
                matches!(&error, WriteError::Left { left, .. } if *left == [new.clone()]),
                "{error}"
            );
            assert_eq!(
                fs::read_to_string(places.outside.join("new.txt")).expect("reads"),
                "new\n"
            );
        }
    }
}

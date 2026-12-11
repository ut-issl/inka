//! The `inka fmt` command: rewrite every argument file of a project in the
//! canonical layout, or, with `--check`, only report which would change.
//!
//! The layout itself is the core's; this module decides what to do with each
//! file's outcome. A file that does not parse is reported with the same
//! snippets as `inka check` and left untouched, while the others are still
//! formatted, so one broken file never holds the rest back.
//!
//! In a project of format 2 the record files get their LF line endings back
//! as well: a carriage return before a line feed, which git's conversion of
//! line endings writes on checkout, is taken away, and nothing else of them
//! is changed (`inka_core::records::with_crlf`). A file that `HEAD` holds
//! with CRLF is left as it is. Git is run only to read `HEAD`: nothing is
//! staged or committed.
//!
//! The files are written through the storage interface, like every other
//! write to a project: see [`run`].

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use inka_core::project::{FormattedFile, ProjectFormat, format_project};
use inka_core::records::{self, WithCrlf};
use inka_core::source::{Diagnostics, Error, SourceMap};
use inka_core::storage::{DiskText, FileWrite, ReadText, Storage, WorkingTree};

use crate::check::Outcome;
use crate::render::render;

/// Runs `inka fmt` against `project_dir`.
///
/// With `check`, nothing is written and no lock is taken: every file that
/// would change is listed on `out`, the argument files first and then the
/// record files with CRLF line endings, and the run fails if there is one.
/// Without it, every such file is rewritten in place. Either way the run
/// fails when a file does not parse, or when the project's manifest or
/// values cannot be loaded — then nothing is formatted at all, since whether
/// a fence may be re-indented depends on the values.
///
/// The files are rewritten through the storage the project was read
/// through, in one write: under the project's lock, and only if nothing
/// that was read has changed since. A file edited in the meantime is not
/// overwritten — no file is written then — and no decision is recorded
/// between the reading and the rewriting.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`. A failure to
/// write the formatted files is reported on `err` instead.
pub fn run(
    project_dir: &Path,
    check: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    run_through(
        &WorkingTree::new(project_dir),
        project_dir,
        check,
        out,
        err,
        color,
    )
}

/// [`run`], reading and writing the project through `storage`.
fn run_through<S: Storage>(
    storage: &S,
    project_dir: &Path,
    check: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    // A check writes nothing, so it has no state to keep: it reads the
    // working tree as it is.
    let format = if check {
        format_project(project_dir, &DiskText)
    } else {
        format_project(project_dir, storage)
    };
    let ProjectFormat {
        format,
        source_map,
        files,
    } = match format {
        Ok(format) => format,
        Err(error) => {
            let diagnostics = Diagnostics {
                errors: vec![Error::unanchored(error.to_string())],
                warnings: Vec::new(),
            };
            render(&SourceMap::new(), &diagnostics, err, color)?;
            return Ok(Outcome::Failed);
        }
    };

    let mut errors = Vec::new();
    let mut unformatted = false;
    let mut rewritten = Vec::new();
    for FormattedFile { path, result } in files {
        match result {
            Ok(None) => {}
            Ok(Some(_)) if check => {
                writeln!(out, "{}", path.display())?;
                unformatted = true;
            }
            Ok(Some(formatted)) => rewritten.push((path, formatted.into_bytes())),
            Err(file_errors) => errors.extend(file_errors),
        }
    }
    // The record files are read through the same storage as the argument
    // files, so that the write is conditional on them too: a record
    // appended meanwhile is not overwritten.
    let reader: &dyn ReadText = if check { &DiskText } else { storage };
    match records::with_crlf(project_dir, format, reader) {
        Ok(with_crlf) => {
            for WithCrlf { path, with_lf } in with_crlf {
                if check {
                    writeln!(out, "{}", path.display())?;
                    unformatted = true;
                } else {
                    rewritten.push((path, with_lf));
                }
            }
        }
        Err(error) => errors.push(Error::unanchored(error.to_string())),
    }
    // Nothing to rewrite takes no lock and leaves no lock file.
    if !rewritten.is_empty() {
        let writes: Vec<FileWrite<'_>> = rewritten
            .iter()
            .map(|(path, content)| FileWrite { path, content })
            .collect();
        let written = one_content_each(storage, &writes).and_then(|()| {
            storage
                .write(&storage.state(), &writes)
                .map_err(|e| e.to_string())
        });
        if let Err(error) = written {
            errors.push(Error::unanchored(error));
        }
    }

    let diagnostics = Diagnostics {
        errors,
        warnings: Vec::new(),
    };
    render(&source_map, &diagnostics, err, color)?;
    if unformatted || diagnostics.has_errors() {
        Ok(Outcome::Failed)
    } else {
        Ok(Outcome::Ok)
    }
}

/// Holds `writes` to one content for each file they land in: two paths that
/// lead to one file — a stored view that is a link to an argument file, say
/// — are given the same content, or nothing is written. The second would
/// otherwise replace what the first gave the file.
///
/// # Errors
///
/// Returns the message that names the two paths, or the path whose links
/// cannot be followed.
fn one_content_each(reader: &dyn ReadText, writes: &[FileWrite<'_>]) -> Result<(), String> {
    let mut destinations: HashMap<PathBuf, &FileWrite<'_>> = HashMap::new();
    for write in writes {
        let destination = reader.real_path(write.path).map_err(|error| {
            format!(
                "failed to read {}: {error}; nothing was written",
                write.path.display()
            )
        })?;
        match destinations.get(&destination) {
            Some(first) if first.content != write.content => {
                return Err(format!(
                    "{} and {} are one file, which `inka fmt` would rewrite in two ways; \
                     nothing was written",
                    first.path.display(),
                    write.path.display()
                ));
            }
            Some(_) => {}
            None => {
                destinations.insert(destination, write);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use inka_core::storage::{Entry, InMemory, ReadState, ReadText, WriteError};

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n";
    const UNFORMATTED: &str = "fiat   leaf   {\n```\ntaken as given\n```\n}\n\n\n";

    /// A project in memory with one argument file that is not formatted.
    fn project() -> (InMemory, PathBuf) {
        let files = InMemory::new();
        let leaf = Path::new("project").join("argument").join("leaf.inka");
        files.put(Path::new("project").join("inka.toml"), MANIFEST);
        files.put(&leaf, UNFORMATTED);
        (files, leaf)
    }

    /// A storage whose file is edited by someone else after `fmt` has read
    /// the project, before it writes.
    struct EditedBeforeWrite<'a> {
        inner: &'a InMemory,
        path: PathBuf,
        content: &'static str,
    }

    impl ReadText for EditedBeforeWrite<'_> {
        fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
            self.inner.read(path)
        }

        fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
            self.inner.list(dir)
        }
    }

    impl Storage for EditedBeforeWrite<'_> {
        type State = ReadState;

        fn state(&self) -> ReadState {
            self.inner.state()
        }

        fn take_in(&self, state: &mut Self::State, read: inka_core::storage::Read<'_>) {
            self.inner.take_in(state, read);
        }

        fn take_in_written(&self, state: &mut Self::State, files: &[FileWrite<'_>]) {
            self.inner.take_in_written(state, files);
        }

        fn write(&self, state: &ReadState, files: &[FileWrite<'_>]) -> Result<(), WriteError> {
            self.inner.put(&self.path, self.content);
            self.inner.write(state, files)
        }
    }

    #[test]
    fn a_file_is_rewritten_through_the_storage_the_project_was_read_through() {
        // Arrange
        let (files, leaf) = project();
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run_through(
            &files,
            Path::new("project"),
            false,
            &mut out,
            &mut err,
            false,
        )
        .expect("writing to vecs succeeds");

        // Assert
        assert!(matches!(outcome, Outcome::Ok));
        let formatted = files.get(&leaf).expect("the file is there");
        assert_ne!(formatted, UNFORMATTED.as_bytes());
        assert!(formatted.starts_with(b"fiat leaf {"));
    }

    #[test]
    fn a_file_edited_after_it_was_read_is_left_as_edited_and_the_run_fails() {
        // Arrange
        let (files, leaf) = project();
        let edited = "fiat   leaf   {\n```\nedited meanwhile\n```\n}\n";
        let storage = EditedBeforeWrite {
            inner: &files,
            path: leaf.clone(),
            content: edited,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run_through(
            &storage,
            Path::new("project"),
            false,
            &mut out,
            &mut err,
            false,
        )
        .expect("writing to vecs succeeds");

        // Assert
        assert!(matches!(outcome, Outcome::Failed));
        assert_eq!(files.get(&leaf), Some(edited.as_bytes().to_vec()));
        let message = String::from_utf8(err).expect("UTF-8");
        assert!(
            message.contains(&format!(
                "{} changed after it was read; nothing was written",
                leaf.display()
            )),
            "{message}"
        );
    }

    /// A project of format 2 in memory, formatted, whose record file of
    /// alice has CRLF line endings.
    fn project_with_crlf_records() -> (InMemory, PathBuf) {
        let files = InMemory::new();
        let records = Path::new("project").join("records").join("alice.jsonl");
        files.put(
            Path::new("project").join("inka.toml"),
            MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
        );
        files.put(
            Path::new("project").join("argument").join("leaf.inka"),
            "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        );
        files.put(&records, "{\"one\":1}\r\n{\"two\":2}\r\n");
        (files, records)
    }

    #[test]
    fn a_record_file_gets_its_lf_line_endings_back_through_the_storage() {
        // Arrange
        let (files, records) = project_with_crlf_records();
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run_through(
            &files,
            Path::new("project"),
            false,
            &mut out,
            &mut err,
            false,
        )
        .expect("writing to vecs succeeds");

        // Assert
        assert!(
            matches!(outcome, Outcome::Ok),
            "{}",
            String::from_utf8_lossy(&err)
        );
        assert_eq!(
            files.get(&records),
            Some(b"{\"one\":1}\n{\"two\":2}\n".to_vec())
        );
        assert_eq!((out, err), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_record_appended_after_the_file_was_read_is_not_overwritten() {
        // Arrange: a record is appended to the file between the reading
        // and the writing.
        let (files, records) = project_with_crlf_records();
        let appended = "{\"one\":1}\r\n{\"two\":2}\r\n{\"three\":3}\n";
        let storage = EditedBeforeWrite {
            inner: &files,
            path: records.clone(),
            content: appended,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run_through(
            &storage,
            Path::new("project"),
            false,
            &mut out,
            &mut err,
            false,
        )
        .expect("writing to vecs succeeds");

        // Assert
        assert!(matches!(outcome, Outcome::Failed));
        assert_eq!(files.get(&records), Some(appended.as_bytes().to_vec()));
        let message = String::from_utf8(err).expect("UTF-8");
        assert!(
            message.contains(&format!(
                "{} changed after it was read; nothing was written",
                records.display()
            )),
            "{message}"
        );
    }

    #[test]
    fn a_check_reads_and_writes_nothing_through_the_storage() {
        // Arrange: a project on disk only, which a storage in memory does
        // not hold: a check that went through it would find no project.
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest writes");
        std::fs::create_dir(dir.path().join("argument")).expect("the directory creates");
        let leaf = dir.path().join("argument").join("leaf.inka");
        std::fs::write(&leaf, UNFORMATTED).expect("the file writes");
        let storage = InMemory::new();
        let (mut out, mut err) = (Vec::new(), Vec::new());

        // Act
        let outcome = run_through(&storage, dir.path(), true, &mut out, &mut err, false)
            .expect("writing to vecs succeeds");

        // Assert
        assert!(matches!(outcome, Outcome::Failed));
        assert_eq!(
            String::from_utf8(out).expect("UTF-8"),
            format!("{}\n", leaf.display())
        );
        assert!(storage.state().is_empty());
        assert_eq!(
            std::fs::read(&leaf).expect("the file reads"),
            UNFORMATTED.as_bytes()
        );
    }
}

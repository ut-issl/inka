//! The formatter against the checked-in fixture projects: formatting never
//! changes what a project means, and `format_project` reports per file.

use std::io;
use std::path::{Path, PathBuf};

use inka_core::graph::Graph;
use inka_core::project::{LoadError, format_project, load_project_with};
use inka_core::storage::{DiskText, Entry, EntryKind, ReadText};
use inka_core::view::ArgumentView;

mod common;
use common::fixture_dir;

/// The disk, except that some files read as different text.
struct Overlay {
    files: Vec<(PathBuf, String)>,
}

impl ReadText for Overlay {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.files.iter().find(|(overlaid, _)| overlaid == path) {
            Some((_, text)) => Ok(text.clone().into_bytes()),
            None => DiskText.read(path),
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        DiskText.list(dir)
    }
}

fn view_through(project_dir: &Path, reader: &dyn ReadText) -> ArgumentView {
    let project = load_project_with(project_dir, reader)
        .result
        .unwrap_or_else(|error| panic!("{} should load: {error}", project_dir.display()));
    let graph = Graph::build(&project.blocks).expect("fixture builds a graph");
    ArgumentView::build(&graph, &project.source_map)
}

/// Every argument file of `project_dir` in its formatted form, whether or
/// not it was already formatted.
fn formatted_files(project_dir: &Path) -> Vec<(PathBuf, String)> {
    let format = format_project(project_dir, &DiskText).expect("fixture formats");
    format
        .files
        .into_iter()
        .map(|file| {
            let text = match file.result.expect("fixture parses") {
                Some(formatted) => formatted,
                None => std::fs::read_to_string(&file.path).expect("fixture reads"),
            };
            (file.path, text)
        })
        .collect()
}

#[test]
fn formatting_a_fixture_changes_no_node_of_its_view() {
    for name in ["aocs", "dogfood"] {
        // Arrange
        let project_dir = fixture_dir(name);
        let formatted = Overlay {
            files: formatted_files(&project_dir),
        };

        // Act
        let before = view_through(&project_dir, &DiskText);
        let after = view_through(&project_dir, &formatted);

        // Assert: the view is every input of every view hash.
        assert_eq!(after, before, "{name}: formatting changed the view");
    }
}

#[test]
fn formatting_a_formatted_fixture_changes_nothing() {
    for name in ["aocs", "dogfood"] {
        // Arrange
        let project_dir = fixture_dir(name);
        let formatted = Overlay {
            files: formatted_files(&project_dir),
        };

        // Act
        let again = format_project(&project_dir, &formatted).expect("fixture formats");

        // Assert
        for file in again.files {
            let result = file.result.expect("formatted text parses");
            assert_eq!(result, None, "{} is not a fixed point", file.path.display());
        }
    }
}

#[test]
fn a_file_that_does_not_parse_is_reported_and_the_others_are_still_formatted() {
    // Arrange
    let project_dir = fixture_dir("aocs");
    let broken = project_dir.join("argument/momentum.inka");
    let reader = Overlay {
        files: vec![(broken.clone(), "structure {\n".to_owned())],
    };

    // Act
    let format = format_project(&project_dir, &reader).expect("the project loads");

    // Assert
    assert!(format.files.len() > 1);
    for file in &format.files {
        if file.path == broken {
            let errors = file
                .result
                .as_ref()
                .expect_err("the broken file is reported");
            assert_ne!(errors.as_slice(), []);
        } else {
            assert!(file.result.is_ok(), "{} should format", file.path.display());
        }
    }
}

/// The disk, with one more argument file that only this reader lists and
/// holds.
struct OneMoreFile {
    path: PathBuf,
    text: String,
}

impl ReadText for OneMoreFile {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        if path == self.path {
            Ok(self.text.clone().into_bytes())
        } else {
            DiskText.read(path)
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let mut entries = DiskText.list(dir)?;
        if self.path.parent() == Some(dir) {
            entries.push(Entry {
                path: self.path.clone(),
                kind: EntryKind::File,
            });
        }
        Ok(entries)
    }
}

#[test]
fn the_argument_files_to_format_are_the_ones_the_reader_lists() {
    // Arrange: a file the disk does not have, in a layout that is not the
    // canonical one.
    let project_dir = fixture_dir("aocs");
    let extra = project_dir.join("argument/only_in_the_reader.inka");
    let text = "fiat   only_in_the_reader   {\n```\nheld by the reader\n```\n}\n\n\n\n";
    let reader = OneMoreFile {
        path: extra.clone(),
        text: text.to_owned(),
    };
    assert!(!extra.exists());

    // Act
    let with = format_project(&project_dir, &reader).expect("the project loads");
    let without = format_project(&project_dir, &DiskText).expect("the project loads");

    // Assert
    assert_eq!(with.files.len(), without.files.len() + 1);
    let file = with
        .files
        .iter()
        .find(|file| file.path == extra)
        .expect("the listed file is formatted");
    let formatted = file
        .result
        .as_ref()
        .expect("the file parses")
        .as_ref()
        .expect("the file is not in the canonical layout");
    assert_ne!(formatted, text);
    assert!(
        formatted.contains("fiat only_in_the_reader {"),
        "{formatted}"
    );
}

#[test]
fn a_project_without_a_manifest_is_not_formatted() {
    // Arrange
    let project_dir = fixture_dir("no-such-project");

    // Act
    let result = format_project(&project_dir, &DiskText);

    // Assert
    assert!(matches!(result, Err(LoadError::Read { .. })));
}

/// The disk, with the root of the project listed as `entries` say, the
/// files of `texts` readable, and a failure for every listing of the root
/// when `entries` is `None`.
struct PolicyRoot {
    root: PathBuf,
    entries: Option<Vec<Entry>>,
    texts: Vec<(PathBuf, String)>,
}

impl ReadText for PolicyRoot {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.texts.iter().find(|(file, _)| file == path) {
            Some((_, text)) => Ok(text.clone().into_bytes()),
            None => DiskText.read(path),
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        if dir != self.root {
            return DiskText.list(dir);
        }
        match &self.entries {
            Some(entries) => {
                let mut listed = DiskText.list(dir)?;
                listed.extend(entries.iter().cloned());
                Ok(listed)
            }
            None => Err(io::Error::from(io::ErrorKind::PermissionDenied)),
        }
    }
}

fn policy_paths(reader: &PolicyRoot) -> Vec<PathBuf> {
    format_project(&reader.root, reader)
        .expect("the project formats")
        .files
        .into_iter()
        .map(|file| file.path)
        .filter(|path| path.extension().is_some_and(|ext| ext == "inkapolicy"))
        .collect()
}

#[test]
fn policy_files_are_the_regular_inkapolicy_files_of_the_root_in_path_order() {
    // Arrange: two policies listed out of order, a directory and a broken
    // link with the extension, and a file with another extension.
    let root = fixture_dir("aocs");
    let entry = |name: &str, kind| Entry {
        path: root.join(name),
        kind,
    };
    let reader = PolicyRoot {
        root: root.clone(),
        entries: Some(vec![
            entry("z.inkapolicy", EntryKind::File),
            entry("a.inkapolicy", EntryKind::File),
            entry("dir.inkapolicy", EntryKind::Directory),
            entry("link.inkapolicy", EntryKind::Other),
            entry("notes.policy", EntryKind::File),
        ]),
        texts: vec![
            (root.join("z.inkapolicy"), "current b\n".to_owned()),
            (root.join("a.inkapolicy"), "current a\n".to_owned()),
        ],
    };

    // Act
    let actual = policy_paths(&reader);

    // Assert
    // Between them, the policy the fixture has on the disk.
    assert_eq!(
        actual,
        [
            root.join("a.inkapolicy"),
            root.join("project.inkapolicy"),
            root.join("z.inkapolicy")
        ]
    );
}

#[test]
fn a_policy_entry_whose_kind_is_unknown_is_a_read_error() {
    // Arrange
    let root = fixture_dir("aocs");
    let reader = PolicyRoot {
        root: root.clone(),
        entries: Some(vec![Entry {
            path: root.join("project.inkapolicy"),
            kind: EntryKind::Uninspected(io::ErrorKind::PermissionDenied),
        }]),
        texts: Vec::new(),
    };

    // Act
    let actual = format_project(&root, &reader);

    // Assert
    assert!(
        matches!(&actual, Err(LoadError::Read { path, .. }) if path.ends_with("project.inkapolicy")),
        "{:?}",
        actual.map(|format| format.files.len())
    );
}

#[test]
fn a_root_that_cannot_be_listed_is_a_read_error() {
    // Arrange
    let root = fixture_dir("aocs");
    let reader = PolicyRoot {
        root: root.clone(),
        entries: None,
        texts: Vec::new(),
    };

    // Act
    let actual = format_project(&root, &reader);

    // Assert
    assert!(
        matches!(&actual, Err(LoadError::Read { path, .. }) if *path == root),
        "{:?}",
        actual.map(|format| format.files.len())
    );
}

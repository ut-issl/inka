//! Loading a project into the shared view, with every failure reported the way
//! `inka check` reports it.
//!
//! The loading itself is the core's [`load_argument_with`]: one operation every
//! presenter of an argument shares, so they cannot disagree about what counts
//! as a presentable one. This module is its terminal face — it renders the
//! findings to a stream and hands the argument on.

use std::io::{self, Write};
use std::path::Path;

use inka_core::argument::{Argument, load_argument_with};
use inka_core::source::Diagnostics;
use inka_core::storage::{DiskText, ReadText};
use inka_core::view::ArgumentView;

use crate::render::render;

/// Loads and projects the project rooted at `project_dir`.
///
/// The view-only convenience over [`load_project_view`], for commands that
/// render the argument and never read the manifest.
///
/// # Errors
///
/// Propagates any I/O error from writing to `err`.
pub fn load_view(
    project_dir: &Path,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Option<ArgumentView>> {
    Ok(load_project_view(project_dir, err, color)?.map(|loaded| loaded.view))
}

/// Loads and projects the project rooted at `project_dir`, keeping the
/// manifest alongside the view.
///
/// Returns `None` when the argument cannot be rendered, having already written
/// the reason to `err`. Warnings are written whether or not the load succeeded,
/// so one run surfaces everything it saw.
///
/// # Errors
///
/// Propagates any I/O error from writing to `err`.
pub fn load_project_view(
    project_dir: &Path,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Option<Argument>> {
    load_project_view_with(project_dir, &DiskText, err, color)
}

/// [`load_project_view`], reading the project through `reader`: a command
/// that goes on to write passes the storage it writes through.
///
/// # Errors
///
/// Propagates any I/O error from writing to `err`.
pub fn load_project_view_with(
    project_dir: &Path,
    reader: &dyn ReadText,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Option<Argument>> {
    match load_argument_with(project_dir, reader) {
        Ok(argument) => {
            let diagnostics = Diagnostics {
                errors: Vec::new(),
                warnings: argument.warnings.clone(),
            };
            render(&argument.source_map, &diagnostics, err, color)?;
            Ok(Some(argument))
        }
        Err(rejected) => {
            render(&rejected.source_map, &rejected.diagnostics, err, color)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use inka_core::storage::InMemory;

    #[test]
    fn the_project_is_read_through_the_reader_it_is_given_not_from_the_disk() {
        // Arrange: a project that exists in memory only.
        let reader = InMemory::new();
        let dir = Path::new("nowhere-on-disk");
        reader.put(
            dir.join("inka.toml"),
            "[project]\nname = \"t\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
        );
        reader.put(
            dir.join("argument/a.inka"),
            "objective only_in_memory {\n    ```\n    held in memory\n    ```\n    supporters:\n        leaf\n}\n\nfiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
        );
        let mut err = Vec::new();

        // Act
        let through = load_project_view_with(dir, &reader, &mut err, false)
            .expect("writing to a vec succeeds");
        let from_disk =
            load_project_view(dir, &mut Vec::new(), false).expect("writing to a vec succeeds");

        // Assert
        let argument = through.unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(&err)));
        assert_eq!(argument.view.roots, ["only_in_memory"]);
        assert_eq!(err, b"");
        assert!(from_disk.is_none(), "nothing of the project is on disk");
    }
}

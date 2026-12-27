//! Where a write may land: inside the project, through no link.
//!
//! The storage writes through a symbolic link (`inka_core::storage`) unless
//! a write says the directory it stays under (`FileWrite::within`). What
//! writes a file whose path comes from the project itself — a page of
//! `inka serve`, and the conversion of names to accounts, which writes the
//! policy file the manifest names — says so, and the storage holds the file
//! to the project when it replaces it. The path is looked at here first, so
//! that a file that is no place for a write is refused before anything
//! else is done, in the words of who writes.

use std::io;
use std::path::{Component, Path};

/// Whether the file at `path` may be written where it is: every name from
/// the project's directory down to it is a directory or the file itself,
/// none of them a link, and none of them `.git`; what is not there yet is
/// made there. A link inside the project could take a write anywhere.
/// `writer` is who is said to write no file through a link: `a page`, or
/// `a conversion`.
///
/// # Errors
///
/// Returns why the file may not be written there.
pub fn writable(project_dir: &Path, path: &Path, writer: &str) -> Result<(), String> {
    let below = path
        .strip_prefix(project_dir)
        .map_err(|_| format!("{} is not inside the project", path.display()))?;
    let mut at = project_dir.to_path_buf();
    let names: Vec<_> = below.components().collect();
    for (index, component) in names.iter().enumerate() {
        let Component::Normal(name) = component else {
            return Err(format!("{} is not inside the project", path.display()));
        };
        if name.eq_ignore_ascii_case(".git") {
            return Err(format!("{} is in a .git directory", path.display()));
        }
        at.push(name);
        match std::fs::symlink_metadata(&at) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a link; {writer} writes no file through one",
                    at.display()
                ));
            }
            Ok(metadata) if index + 1 < names.len() && !metadata.is_dir() => {
                return Err(format!("{} is not a directory", at.display()));
            }
            Ok(metadata) if index + 1 == names.len() && !metadata.is_file() => {
                return Err(format!("{} is not a regular file", at.display()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("{} cannot be inspected: {error}", at.display())),
        }
    }
    Ok(())
}

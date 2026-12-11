//! The `inka policy` commands: tools for a policy file on its own.
//!
//! `inka policy canon <file>` prints the canonical form of a policy file
//! (`docs/en/design/policy-language.md` → Canonical form). With `--hashes` it
//! prints, instead, the hash of the version and of each part, one per line, as
//! a record on the policy names them. A file that does not parse is reported
//! with the same snippets as `inka check`, and nothing else is printed.

use std::io::Write;
use std::path::Path;

use inka_core::policy::{self, canonical};
use inka_core::source::{Diagnostics, SourceMap};

use crate::check::Outcome;
use crate::render::render;

/// Runs `inka policy canon` on `file`.
///
/// # Errors
///
/// Returns an error when writing to `out` or `err` fails.
pub fn canon(
    file: &Path,
    hashes: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> std::io::Result<Outcome> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) => {
            writeln!(err, "error: cannot read {}: {error}", file.display())?;
            return Ok(Outcome::Failed);
        }
    };
    let mut source_map = SourceMap::new();
    let file_id = source_map.add_file(file.to_path_buf(), text.clone());
    let parse = policy::parse(file_id, &text);
    if !parse.errors.is_empty() {
        let diagnostics = Diagnostics {
            errors: parse.errors,
            warnings: Vec::new(),
        };
        render(&source_map, &diagnostics, err, color)?;
        return Ok(Outcome::Failed);
    }
    let canonical = canonical::canonical(&parse.policy);
    if hashes {
        writeln!(out, "{} version", canonical.version)?;
        for part in &canonical.parts {
            writeln!(out, "{} {}", part.hash, part.name)?;
        }
    } else {
        out.write_all(canonical.text.as_bytes())?;
    }
    Ok(Outcome::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer that refuses every write.
    struct Broken;

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("refused"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_write_is_returned_as_an_error() {
        // Arrange
        let dir = tempfile::TempDir::new().expect("create a temp dir");
        let path = dir.path().join("project.inkapolicy");
        std::fs::write(&path, "role lead { bob }\n").expect("write the policy");

        // Act
        let actual = canon(&path, false, &mut Broken, &mut Vec::new(), false);

        // Assert
        assert_eq!(
            actual.expect_err("the write should fail").to_string(),
            "refused"
        );
    }
}

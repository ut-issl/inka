//! One project's current findings, as LSP diagnostics grouped by file.
//!
//! This is `inka check` re-targeted at an editor: a full load through the
//! overlay reader, then the graph checks, with every finding mapped onto the
//! file and range its span names. Findings that have no span — a missing
//! objective, a manifest that does not parse, a broken values or evidence
//! file — are anchored to the file that carries the problem, falling back to
//! `inka.toml`: the manifest declares the project, so project-level problems
//! read as manifest problems.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inka_core::evidence::EvidenceError;
use inka_core::graph;
use inka_core::project::{LoadError, load_project_with};
use inka_core::source::{DiagnosticRef, SourceMap, Span};
use inka_core::storage::ReadText;
use inka_core::values::ValuesError;
use lsp_types::{Diagnostic, DiagnosticSeverity, Range};

use crate::position;

/// The diagnostic source label clients display next to every finding.
const SOURCE: &str = "inka";

/// Loads the project at `root` through `reader` and returns every current
/// finding, keyed by the file it anchors to. Files without findings are
/// absent; the publisher decides what to clear.
pub fn analyze(root: &Path, reader: &dyn ReadText) -> HashMap<PathBuf, Vec<Diagnostic>> {
    let mut found: HashMap<PathBuf, Vec<Diagnostic>> = HashMap::new();
    let manifest = root.join("inka.toml");
    // Load-stage warnings are not mapped: the only one, that the project's
    // format is experimental, is about the project as a whole and has no
    // range in an argument file to attach to. `inka check` reports it.
    match load_project_with(root, reader).result {
        Ok(project) => {
            for finding in graph::check(&project).in_source_order() {
                let severity = match finding {
                    DiagnosticRef::Error(_) => DiagnosticSeverity::ERROR,
                    DiagnosticRef::Warning(_) => DiagnosticSeverity::WARNING,
                };
                push(
                    &mut found,
                    &project.source_map,
                    &manifest,
                    finding.span(),
                    severity,
                    finding.message(),
                );
            }
        }
        Err(LoadError::Invalid { source_map, errors }) => {
            for error in errors {
                push(
                    &mut found,
                    &source_map,
                    &manifest,
                    error.span,
                    DiagnosticSeverity::ERROR,
                    &error.message,
                );
            }
        }
        Err(error) => {
            let path = anchor_of(&error).unwrap_or(manifest);
            found.entry(path).or_default().push(diagnostic(
                Range::default(),
                DiagnosticSeverity::ERROR,
                &error.to_string(),
            ));
        }
    }
    found
}

/// Appends one finding under the file its span resolves to, or under the
/// manifest when it has no span.
fn push(
    found: &mut HashMap<PathBuf, Vec<Diagnostic>>,
    source_map: &SourceMap,
    manifest: &Path,
    span: Option<Span>,
    severity: DiagnosticSeverity,
    message: &str,
) {
    let located = span.and_then(|span| source_map.file(span.file_id).map(|file| (file, span)));
    let (path, range) = match located {
        Some((file, span)) => (file.path.clone(), position::range(file, span)),
        None => (manifest.to_path_buf(), Range::default()),
    };
    found
        .entry(path)
        .or_default()
        .push(diagnostic(range, severity, message));
}

fn diagnostic(range: Range, severity: DiagnosticSeverity, message: &str) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(severity),
        source: Some(SOURCE.to_owned()),
        message: message.to_owned(),
        ..Diagnostic::default()
    }
}

/// The file a span-less load failure is about, when the error names one.
fn anchor_of(error: &LoadError) -> Option<PathBuf> {
    match error {
        LoadError::Read { path, .. }
        | LoadError::Manifest { path, .. }
        | LoadError::Version { path, .. } => Some(path.clone()),
        LoadError::Values(values) => Some(match values {
            ValuesError::Read { path, .. }
            | ValuesError::Toml { path, .. }
            | ValuesError::InvalidKey { path, .. } => path.clone(),
            // The second definition is the surprising one; the first stands.
            ValuesError::DuplicateKey { second, .. } => second.clone(),
        }),
        LoadError::Evidence(evidence) => Some(match evidence {
            EvidenceError::Unreadable { path, .. }
            | EvidenceError::Malformed { path, .. }
            | EvidenceError::UnsupportedVersion { path, .. }
            | EvidenceError::Invalid { path, .. } => path.clone(),
        }),
        // Directory-shape problems have no file an editor could open; the
        // manifest that implies the layout is the anchor.
        LoadError::MissingArgumentDir { .. }
        | LoadError::UnsupportedSubdirectory { .. }
        | LoadError::Invalid { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inka_core::storage::DiskText;

    const MANIFEST: &str = concat!(
        "[project]\nname = \"t\"\n\n",
        "[phases]\norder = [\"P0\"]\ncurrent = \"P0\"\n\n",
        "[values]\nfiles = []\n",
    );

    fn project_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        for (relative, text) in files {
            std::fs::write(temp.path().join(relative), text).expect("argument file");
        }
        temp
    }

    #[test]
    fn a_clean_project_yields_no_diagnostics() {
        // Arrange
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        assert!(found.is_empty(), "expected no findings, got {found:?}");
    }

    #[test]
    fn a_project_of_another_version_is_an_error_on_the_manifest() {
        // Arrange: the manifest names a version no inka is.
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);
        let manifest = temp.path().join("inka.toml");
        std::fs::write(
            &manifest,
            MANIFEST.replace("name = \"t\"", "name = \"t\"\ninka-version = \"0.0.0\""),
        )
        .expect("manifest");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: one finding, on `inka.toml`, and none on the argument this
        // inka did not compute.
        assert_eq!(found.len(), 1, "{found:?}");
        let diagnostics = found.get(&manifest).expect("a finding on inka.toml");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, Some(DiagnosticSeverity::ERROR));
        assert!(
            diagnostics[0]
                .message
                .contains("the project uses inka 0.0.0")
        );
    }

    #[test]
    fn an_undefined_reference_is_an_error_on_its_own_range() {
        // Arrange: `supporters: ghost` points at nothing.
        let text = "objective root {\n  ```\n  ok\n  ```\n  supporters: ghost\n}\n";
        let temp = project_with(&[("argument/a.inka", text)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: anchored to `ghost` on line 4 (zero-based), with severity
        // and source filled in.
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let ghost = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("undefined reference `ghost`"))
            .expect("undefined-reference finding");
        assert_eq!(ghost.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(ghost.source.as_deref(), Some(SOURCE));
        assert_eq!(ghost.range.start.line, 4);
        assert_eq!(ghost.range.start.character, 14);
        assert_eq!(ghost.range.end.character, 19);
    }

    #[test]
    fn children_is_a_warning_on_the_keyword_naming_supporters() {
        // Arrange: the earlier name of `supporters:`, which still loads.
        let text = "objective root {\n  ```\n  ok\n  ```\n  children: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n";
        let temp = project_with(&[("argument/a.inka", text)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: the one finding, a warning over `children` on line 4.
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let [warning] = diagnostics.as_slice() else {
            panic!("expected one finding, got {diagnostics:?}");
        };
        assert_eq!(warning.severity, Some(DiagnosticSeverity::WARNING));
        assert!(
            warning.message.contains("`supporters:`"),
            "{}",
            warning.message
        );
        assert_eq!(warning.range.start.line, 4);
        assert_eq!(warning.range.start.character, 2);
        assert_eq!(warning.range.end.character, 10);
    }

    /// An objective with a counterclaim hung from it.
    const WITH_A_DEFEATER: &str = "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n  defeaters: doubt\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n\nfiat doubt {\n  ```\n  no\n  ```\n}\n";

    #[test]
    fn defeaters_is_an_error_on_the_keyword_in_a_project_of_format_1() {
        // Arrange
        let temp = project_with(&[("argument/a.inka", WITH_A_DEFEATER)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let [error] = diagnostics.as_slice() else {
            panic!("expected one finding, got {diagnostics:?}");
        };
        assert_eq!(error.severity, Some(DiagnosticSeverity::ERROR));
        assert!(error.message.contains("format 2"), "{}", error.message);
        assert_eq!(error.range.start.line, 5);
        assert_eq!(error.range.start.character, 2);
        assert_eq!(error.range.end.character, 11);
    }

    #[test]
    fn defeaters_yield_no_diagnostics_in_a_project_of_format_2() {
        // Arrange
        let temp = project_with(&[("argument/a.inka", WITH_A_DEFEATER)]);
        std::fs::write(
            temp.path().join("inka.toml"),
            MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
        )
        .expect("manifest");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: the note on the format is about the project, and is not
        // mapped to a file.
        assert!(found.is_empty(), "expected no findings, got {found:?}");
    }

    #[test]
    fn a_node_on_both_sides_is_an_error_on_its_id() {
        // Arrange: `leaf` supports the objective and argues against it.
        let text = WITH_A_DEFEATER.replace("defeaters: doubt", "defeaters: leaf");
        let temp = project_with(&[("argument/a.inka", &text)]);
        std::fs::write(
            temp.path().join("inka.toml"),
            MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
        )
        .expect("manifest");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: on the id of `fiat leaf {`, line 8.
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let both = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("reachable on both sides"))
            .expect("a both-sides finding");
        assert_eq!(both.severity, Some(DiagnosticSeverity::ERROR));
        assert!(both.message.starts_with("`leaf`"), "{}", both.message);
        assert_eq!(both.range.start.line, 8);
        assert_eq!(both.range.start.character, 5);
    }

    #[test]
    fn a_side_conflict_beside_an_undefined_reference_yields_both_findings() {
        // Arrange: `leaf` in both lists of the objective, and `ghost`, which
        // no block defines, among its supporters.
        let text = WITH_A_DEFEATER
            .replace("supporters: leaf", "supporters: leaf, ghost")
            .replace("defeaters: doubt", "defeaters: leaf");
        let temp = project_with(&[("argument/a.inka", &text)]);
        std::fs::write(
            temp.path().join("inka.toml"),
            MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
        )
        .expect("manifest");

        // Act: the analysis an editor asks for on every change.
        let found = analyze(temp.path(), &DiskText);

        // Assert: both are answered; describing the conflict does not ask
        // for the block that is not there.
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let messages: Vec<&str> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Some(DiagnosticSeverity::ERROR))
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(
            messages
                .iter()
                .any(|m| m.contains("undefined reference `ghost`"))
        );
        assert!(
            messages
                .iter()
                .any(|m| m.starts_with("`leaf` is reachable on both sides"))
        );
    }

    #[test]
    fn an_unreachable_block_is_a_warning() {
        // Arrange
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n\nfiat orphan {\n  ```\n  floats\n  ```\n}\n",
        )]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic.severity == Some(DiagnosticSeverity::WARNING)
                    && diagnostic.message.contains("unreachable")
            }),
            "expected an unreachable warning, got {diagnostics:?}"
        );
    }

    #[test]
    fn a_spanless_project_problem_anchors_to_the_manifest() {
        // Arrange: a parseable project with no objective block at all.
        let temp = project_with(&[("argument/a.inka", "fiat leaf {\n  ```\n  ok\n  ```\n}\n")]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let manifest = temp.path().join("inka.toml");
        let diagnostics = found.get(&manifest).expect("findings on inka.toml");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains("no objective block found")),
            "expected the missing-objective finding, got {diagnostics:?}"
        );
        assert_eq!(diagnostics[0].range, Range::default());
    }

    #[test]
    fn a_broken_manifest_anchors_its_error_to_the_manifest_file() {
        // Arrange
        let temp = project_with(&[("argument/a.inka", "fiat leaf {\n  ```\n  ok\n  ```\n}\n")]);
        std::fs::write(temp.path().join("inka.toml"), "not toml [").expect("break manifest");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let manifest = temp.path().join("inka.toml");
        let diagnostics = found.get(&manifest).expect("findings on inka.toml");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, Some(DiagnosticSeverity::ERROR));
    }
}

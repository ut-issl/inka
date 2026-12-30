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
use inka_core::policy;
use inka_core::project::{LoadError, load_project_with, policy_files};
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
    // Load-stage warnings are not mapped: one is about the project as a
    // whole and has no range in an argument file to attach to. `inka check`
    // reports it.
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
            let path = anchor_of(&error).unwrap_or(manifest.clone());
            found.entry(path).or_default().push(diagnostic(
                Range::default(),
                DiagnosticSeverity::ERROR,
                &error.to_string(),
            ));
        }
    }
    policy_syntax(root, reader, &manifest, &mut found);
    found
}

/// The syntax errors of each policy file in the project root, at their
/// positions. The policy a project names is also read and
/// checked with the project; this pass finds the syntax errors of every
/// policy file, named or not, and a broken argument does not hide them.
fn policy_syntax(
    root: &Path,
    reader: &dyn ReadText,
    manifest: &Path,
    found: &mut HashMap<PathBuf, Vec<Diagnostic>>,
) {
    let paths = match policy_files(root, reader) {
        Ok(paths) => paths,
        Err(error) => {
            let path = anchor_of(&error).unwrap_or(manifest.to_path_buf());
            found.entry(path).or_default().push(diagnostic(
                Range::default(),
                DiagnosticSeverity::ERROR,
                &error.to_string(),
            ));
            return;
        }
    };
    for path in paths {
        let text = match reader.read_text(&path) {
            Ok(text) => text,
            Err(error) => {
                found.entry(path).or_default().push(diagnostic(
                    Range::default(),
                    DiagnosticSeverity::ERROR,
                    &error.to_string(),
                ));
                continue;
            }
        };
        let mut source_map = SourceMap::new();
        let file_id = source_map.add_file(path.clone(), text);
        let file = source_map.file(file_id).expect("the file was just added");
        for error in policy::parse(file_id, &file.text).errors {
            let Some(span) = error.span else { continue };
            let diagnostic = diagnostic(
                position::range(file, span),
                DiagnosticSeverity::ERROR,
                &error.message,
            );
            // The policy a project names is read when it loads,
            // and its syntax errors may be among the load's already.
            let on_file = found.entry(path.clone()).or_default();
            if !on_file.contains(&diagnostic) {
                on_file.push(diagnostic);
            }
        }
    }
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
        | LoadError::AliasedArgumentFile { path }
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

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n";

    fn project_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
        std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
        for (relative, text) in files {
            std::fs::write(temp.path().join(relative), text).expect("argument file");
        }
        temp
    }

    #[cfg(unix)]
    #[test]
    fn two_argument_files_that_lead_to_one_file_are_an_error_on_the_second() {
        // Arrange: `one/a.inka` and `two/a.inka` both lead to `shared.inka`.
        let temp = project_with(&[("argument/root.inka", "fiat r {\n  ```\n  ok\n  ```\n}\n")]);
        let shared = temp.path().join("shared.inka");
        std::fs::write(&shared, "fiat a {\n  ```\n  ok\n  ```\n}\n").expect("shared file");
        let argument = temp.path().join("argument");
        for namespace in ["one", "two"] {
            std::fs::create_dir_all(argument.join(namespace)).expect("a directory");
            std::os::unix::fs::symlink(&shared, argument.join(namespace).join("a.inka"))
                .expect("a link");
        }

        // Act: through the reader the server analyzes with.
        let found = analyze(temp.path(), &crate::state::Overlays::default());

        // Assert: one error, on the second file in the sorted walk, and none
        // on the manifest.
        let second = argument.join("two").join("a.inka");
        assert_eq!(found.len(), 1, "{found:?}");
        let diagnostics = found.get(&second).expect("a finding on two/a.inka");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].severity, Some(DiagnosticSeverity::ERROR));
        assert!(
            diagnostics[0]
                .message
                .contains("an argument file is reached twice through a link"),
            "{}",
            diagnostics[0].message
        );
    }

    const ROOTED: &str = "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\n";

    #[test]
    fn what_the_check_finds_about_an_item_is_an_error_at_its_position() {
        // Arrange: a reference to no item, and a figure whose file is
        // missing.
        let text = format!(
            "{ROOTED}fiat leaf {{\n  ```\n  See {{@missing}} and {{@f}}\n  ```\n}}\n\n\
             figure f {{\n  ```\n  x\n  ```\n  name: \"F\"\n  file: \"f.png\"\n}}\n"
        );
        let temp = project_with(&[("argument/a.inka", &text)]);

        // Act
        let found = analyze(temp.path(), &crate::state::Overlays::default());

        // Assert
        let diagnostics = found
            .get(&temp.path().join("argument/a.inka"))
            .expect("findings on the argument file");
        let at: Vec<(u32, u32, &str)> = diagnostics
            .iter()
            .map(|diagnostic| {
                assert_eq!(diagnostic.severity, Some(DiagnosticSeverity::ERROR));
                (
                    diagnostic.range.start.line,
                    diagnostic.range.start.character,
                    diagnostic.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            at,
            [
                (9, 6, "undefined item `missing`"),
                (18, 8, "the file of the figure is missing: `f.png`"),
            ]
        );
    }

    #[test]
    fn a_reference_to_a_node_a_cycle_and_a_shared_id_are_errors_at_their_positions() {
        // Arrange: `{@root}` names a node; `a` and `b` refer to each other;
        // `leaf` is a node and a term.
        let text = format!(
            "{ROOTED}fiat leaf {{\n  ```\n  See {{@root}} and {{@a}}\n  ```\n}}\n\n\
             term a {{\n  ```\n  As {{@b}}\n  ```\n  name: \"A\"\n}}\n\n\
             term b {{\n  ```\n  As {{@a}}\n  ```\n  name: \"B\"\n}}\n\n\
             term leaf {{\n  ```\n  x\n  ```\n  name: \"L\"\n}}\n"
        );
        let temp = project_with(&[("argument/a.inka", &text)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let diagnostics = found
            .get(&temp.path().join("argument/a.inka"))
            .expect("findings on the argument file");
        let mut at: Vec<(u32, u32, &str)> = diagnostics
            .iter()
            .map(|diagnostic| {
                assert_eq!(diagnostic.severity, Some(DiagnosticSeverity::ERROR));
                (
                    diagnostic.range.start.line,
                    diagnostic.range.start.character,
                    diagnostic.message.as_str(),
                )
            })
            .collect();
        at.sort_unstable();
        assert_eq!(
            at,
            [
                (
                    9,
                    6,
                    "`root` is a node, not an item: `{@id}` refers to a term, a figure or a table"
                ),
                (13, 5, "cycle of references between items: a → b → a"),
                (27, 5, "duplicate id `leaf`"),
            ]
        );
    }

    #[test]
    fn an_item_nothing_refers_to_is_a_warning_at_its_id() {
        // Arrange
        let text = format!(
            "{ROOTED}fiat leaf {{\n  ```\n  ok\n  ```\n}}\n\n\
             term spare {{\n  ```\n  x\n  ```\n  name: \"Spare\"\n}}\n"
        );
        let temp = project_with(&[("argument/a.inka", &text)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let diagnostics = found
            .get(&temp.path().join("argument/a.inka"))
            .expect("a finding on the argument file");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(diagnostics[0].range.start.line, 13);
        assert_eq!(diagnostics[0].range.start.character, 5);
        assert!(
            diagnostics[0]
                .message
                .contains("term `spare` is not referred to"),
            "{}",
            diagnostics[0].message
        );
    }

    #[test]
    fn a_policy_syntax_error_is_reported_beside_an_argument_that_does_not_load() {
        // Arrange: an argument file with a syntax error, and a broken policy.
        let temp = project_with(&[("argument/a.inka", "fiat {\n")]);
        let policy = temp.path().join("project.inkapolicy");
        std::fs::write(&policy, "accept * {\n    require: any(\n}\n").expect("policy");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: an error on each file.
        let argument = temp.path().join("argument/a.inka");
        assert!(
            found.get(&argument).is_some_and(|found| !found.is_empty()),
            "{found:?}"
        );
        let errors = found.get(&policy).expect("a finding on the policy");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(errors[0].range.start.line, 2);
    }

    #[test]
    fn a_policy_that_cannot_be_read_does_not_hide_the_next_one() {
        // Arrange: `a.inkapolicy` is not UTF-8; `b.inkapolicy` is broken.
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);
        let unreadable = temp.path().join("a.inkapolicy");
        std::fs::write(&unreadable, [0xff, 0xfe]).expect("non-UTF-8 policy");
        let broken = temp.path().join("b.inkapolicy");
        std::fs::write(&broken, "role chief {\n").expect("broken policy");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: the read error on the first, the syntax error on the second.
        let read = found.get(&unreadable).expect("a finding on a.inkapolicy");
        assert!(read[0].message.contains("UTF-8"), "{}", read[0].message);
        assert_eq!(found.get(&broken).map(Vec::len), Some(1), "{found:?}");
    }

    #[test]
    fn a_policy_part_no_one_could_replace_is_an_error_on_the_policy_file() {
        // Arrange: a project whose policy asks for a member of an
        // empty role before any part can change.
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);
        std::fs::write(
            temp.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("the manifest");
        let policy = temp.path().join("project.inkapolicy");
        std::fs::write(
            &policy,
            "role chief { }\n\naccept policy {\n    require: role(chief)\n}\n",
        )
        .expect("policy");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: the error is on the heading of the rule, in the policy file.
        let on_policy = found.get(&policy).expect("a finding on the policy");
        let errors: Vec<&Diagnostic> = on_policy
            .iter()
            .filter(|found| found.severity == Some(DiagnosticSeverity::ERROR))
            .collect();
        assert_eq!(errors.len(), 1, "{on_policy:?}");
        assert!(
            errors[0].message.contains("can never be met"),
            "{}",
            errors[0].message
        );
        assert_eq!(errors[0].range.start.line, 2);
    }

    #[test]
    fn the_policy_a_project_names_is_reported_once() {
        // Arrange: the load reads the policy and reports its error, which the
        // pass over the root's policy files finds again.
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);
        std::fs::write(
            temp.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("manifest");
        let policy = temp.path().join("project.inkapolicy");
        std::fs::write(&policy, "phases { design\ncurrent design\n").expect("policy");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert
        let errors = found.get(&policy).expect("a finding on the policy");
        assert_eq!(errors.len(), 1, "{errors:?}");
    }

    #[test]
    fn a_finding_of_the_policy_check_is_published_on_the_policy_at_its_range() {
        // Arrange: a project whose policy parses, and asks for a
        // role it does not declare.
        let temp = project_with(&[(
            "argument/a.inka",
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n",
        )]);
        std::fs::write(
            temp.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
             [policy]\nfile = \"project.inkapolicy\"\n",
        )
        .expect("manifest");
        let policy = temp.path().join("project.inkapolicy");
        std::fs::write(&policy, "accept * {\n    require: role(chief)\n}\n").expect("policy");

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: an error over `role(chief)`, on the second line.
        let errors = found.get(&policy).expect("a finding on the policy");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(
            errors[0].message,
            "unknown role `chief` in `role(chief)`; the policy declares no role"
        );
        assert_eq!(
            (errors[0].range.start, errors[0].range.end),
            (
                lsp_types::Position::new(1, 13),
                lsp_types::Position::new(1, 24)
            )
        );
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
    fn an_unknown_property_is_an_error_on_its_name() {
        // Arrange
        let text = "objective root {\n  ```\n  ok\n  ```\n  members: leaf\n}\n\nfiat leaf {\n  ```\n  ok\n  ```\n}\n";
        let temp = project_with(&[("argument/a.inka", text)]);

        // Act
        let found = analyze(temp.path(), &DiskText);

        // Assert: an error over `members` on line 4.
        let path = temp.path().join("argument/a.inka");
        let diagnostics = found.get(&path).expect("findings on a.inka");
        let error = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.message.contains("members"))
            .unwrap_or_else(|| panic!("an error on `members`: {diagnostics:?}"));
        assert_eq!(error.severity, Some(DiagnosticSeverity::ERROR));
        assert_eq!(error.message, "unknown property `members`");
        assert_eq!(error.range.start.line, 4);
        assert_eq!(error.range.start.character, 2);
        assert_eq!(error.range.end.character, 9);
    }
}

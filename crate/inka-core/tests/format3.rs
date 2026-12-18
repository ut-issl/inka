//! Format 3 as far as it is built: a project names it, reads the policy that
//! `[policy]` names, and takes its phases from the policy
//! (`docs/en/design/policy-language.md`). It hashes under the hash v3; its
//! records are still those of format 2.

use std::fs;

use inka_core::argument::load_argument;
use inka_core::graph;
use inka_core::project::load_project;
use inka_core::recording::Operation;
use inka_core::review::DecideError;

mod common;
use common::format2::{Project, fiat, good};

/// The manifest of a project of format 3, with `[policy]` when `policy` is
/// given.
fn manifest(policy: Option<&str>) -> String {
    let policy = policy.map_or_else(String::new, |file| {
        format!("\n[policy]\nfile = \"{file}\"\n")
    });
    format!(
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n[evidence]\n\
         files = [\"evidence.json\"]\n{policy}"
    )
}

/// A project of format 3 with `argument` and, when given, the policy `text`
/// in `project.inkapolicy`.
fn format_3(argument: &[String], policy: Option<&str>) -> Project {
    let project = Project::new(argument);
    let dir = project.dir.path();
    fs::write(
        dir.join("inka.toml"),
        manifest(policy.map(|_| "project.inkapolicy")),
    )
    .expect("the manifest writes");
    if let Some(text) = policy {
        fs::write(dir.join("project.inkapolicy"), text).expect("the policy writes");
    }
    project
}

fn root_with(supporter: &str) -> String {
    format!(
        "objective root {{\n    ```\n    the claim\n    ```\n    supporters: {supporter}\n}}\n\n"
    )
}

fn leaf_until(phase: &str) -> String {
    format!("fiat leaf {{\n    ```\n    the leaf\n    ```\n    until: {phase}\n}}\n\n")
}

#[test]
fn the_phases_of_the_policy_are_the_phases_of_the_project() {
    // Arrange: `leaf` is due by `design`, the current phase of the policy.
    let policy = "phases { design, test }\ncurrent design\n";
    let mut project = format_3(&[root_with("leaf"), leaf_until("design")], Some(policy));

    // Act: accepted in `design`, then the policy moves to `test`.
    project.accept_all("alice");
    let before = project.evaluate();
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        "phases { design, test }\ncurrent test\n",
    )
    .expect("the policy writes");
    let after = project.evaluate();

    // Assert: the record names the phase of the policy, and the deadline
    // expires by the order of the policy.
    assert!(
        project
            .records()
            .iter()
            .all(|record| record.phase() == "design")
    );
    assert_eq!(good(&before), ["leaf", "root"]);
    assert!(!good(&after).contains(&"leaf"), "{:?}", good(&after));
}

#[test]
fn an_until_names_a_phase_of_the_policy() {
    // Arrange: `flight` is not a phase of the policy.
    let policy = "phases { design, test }\ncurrent design\n";
    let project = format_3(&[root_with("leaf"), leaf_until("flight")], Some(policy));

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let errors = graph::check(&loaded).errors;

    // Assert
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].message.contains(
            "unknown phase `flight` in `until:`; the `phases` of the policy lists `design`, `test`"
        ),
        "{}",
        errors[0].message
    );
}

#[test]
fn an_until_is_an_error_in_a_project_of_format_3_without_a_policy() {
    // Arrange
    let project = format_3(&[root_with("leaf"), leaf_until("design")], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let errors = graph::check(&loaded).errors;

    // Assert: at the phase name, saying where phases come from.
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].span.is_some());
    assert!(
        errors[0].message.contains("the project has none")
            && errors[0].message.contains("in the policy"),
        "{}",
        errors[0].message
    );
}

#[test]
fn phases_in_the_manifest_of_format_3_are_an_error() {
    // Arrange
    let project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    let path = project.dir.path().join("inka.toml");
    let text = fs::read_to_string(&path).expect("the manifest reads");
    fs::write(
        &path,
        format!("{text}\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n"),
    )
    .expect("the manifest writes");

    // Act
    let rejected = load_argument(project.dir.path()).expect_err("[phases] is refused");

    // Assert
    let messages: Vec<&str> = rejected
        .diagnostics
        .errors
        .iter()
        .map(|error| error.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("[phases] is not read in format 3")),
        "{messages:?}"
    );
}

#[test]
fn the_errors_of_the_phases_of_a_policy_are_shown_in_the_policy() {
    // Arrange: `current` names no phase, and `test` is listed twice.
    let policy = "phases { design, test, test }\ncurrent flight\n";
    let project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], Some(policy));

    // Act
    let rejected = load_argument(project.dir.path()).expect_err("the policy is refused");

    // Assert: both, at their places in the policy file.
    let policy_path = project.dir.path().join("project.inkapolicy");
    let mut found: Vec<(String, &str)> = rejected
        .diagnostics
        .errors
        .iter()
        .map(|error| {
            let span = error.span.expect("anchored");
            let file = rejected.source_map.file(span.file_id).expect("a file");
            assert_eq!(file.path, policy_path);
            (
                file.text[span.start..span.end].to_owned(),
                error.message.as_str(),
            )
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (
                "flight".to_owned(),
                "`current flight` names no phase of `phases`"
            ),
            ("test".to_owned(), "`phases` lists `test` more than once"),
        ]
    );
}

#[test]
fn a_syntax_error_in_the_policy_keeps_the_project_from_loading() {
    // Arrange
    let project = format_3(
        &[root_with("leaf"), fiat("leaf", "the leaf")],
        Some("phases { design\ncurrent design\n"),
    );

    // Act & Assert
    let rejected = load_argument(project.dir.path()).expect_err("the policy does not parse");
    let policy_path = project.dir.path().join("project.inkapolicy");
    let on_policy = rejected.diagnostics.errors.iter().filter(|error| {
        error
            .span
            .and_then(|span| rejected.source_map.file(span.file_id))
            .is_some_and(|file| file.path == policy_path)
    });
    assert_eq!(on_policy.count(), 1, "{:?}", rejected.diagnostics.errors);
}

#[test]
fn a_project_of_format_3_without_a_policy_needs_one_acceptance_of_anyone() {
    // Arrange: accepted while the project has a policy with phases, since a
    // project without phases cannot record yet; then the policy is dropped.
    let mut project = format_3(
        &[root_with("leaf"), fiat("leaf", "the leaf")],
        Some("phases { design }\ncurrent design\n"),
    );
    project.accept("alice", "leaf");
    project.accept("bob", "root");
    fs::write(project.dir.path().join("inka.toml"), manifest(None)).expect("the manifest writes");

    // Act
    let evaluation = project.evaluate();

    // Assert: one acceptance of anyone is enough for each node.
    assert_eq!(good(&evaluation), ["leaf", "root"]);
}

#[test]
fn nothing_is_recorded_in_a_project_of_format_3_without_phases() {
    // Arrange
    let mut project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);

    // Act
    let refused = project.apply(
        "alice",
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
    );

    // Assert
    let Err(error) = refused else {
        panic!("recorded without a phase: {refused:?}");
    };
    assert!(matches!(error, DecideError::NoPhase), "{error}");
    assert!(
        error
            .to_string()
            .contains("declare `phases` and `current` in the policy")
    );
    assert_eq!(project.records().len(), 0);
}

#[test]
fn check_says_that_format_3_is_experimental() {
    // Arrange
    let project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let warnings = graph::check(&loaded).warnings;

    // Assert
    assert!(
        warnings
            .iter()
            .any(|warning| warning.message.starts_with("format 3 is experimental")),
        "{warnings:?}"
    );
}

#[test]
fn check_reports_a_tag_written_twice_on_one_block() {
    // Arrange
    let leaf = "fiat leaf #eps #eps {\n    ```\n    the leaf\n    ```\n}\n\n".to_owned();
    let project = format_3(&[root_with("leaf"), leaf], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let errors = graph::check(&loaded).errors;

    // Assert
    let messages: Vec<&str> = errors.iter().map(|error| error.message.as_str()).collect();
    assert_eq!(messages, ["duplicate tag `#eps`"]);
}

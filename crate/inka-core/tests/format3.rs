//! Format 3, the only format: a project names no format, reads the policy
//! that `[policy]` names, and takes its phases from the policy
//! (`docs/en/design/policy-language.md`). It hashes under the hash v3, and
//! records the record v3. What format 2 had — the key `format`, `[phases]`
//! in the manifest, the record v2 — is an error that says how to move.

use std::fs;

use inka_core::argument::load_argument;
use inka_core::graph;
use inka_core::project::load_project;

mod common;
use common::format3::{Project, fiat, good};

/// The manifest of a project, with `[policy]` when `policy` is given.
fn manifest(policy: Option<&str>) -> String {
    let policy = policy.map_or_else(String::new, |file| {
        format!("\n[policy]\nfile = \"{file}\"\n")
    });
    format!(
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n[evidence]\n\
         files = [\"evidence.json\"]\n{policy}"
    )
}

/// A project with `argument` and, when given, the policy `text` in
/// `project.inkapolicy`.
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
            .all(|record| record.phase() == Some("design"))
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
fn an_until_is_an_error_in_a_project_without_a_policy() {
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

/// The messages a project that does not load is rejected with.
fn rejected_with(project: &Project) -> Vec<String> {
    let rejected = load_argument(project.dir.path()).expect_err("the project is refused");
    (rejected.diagnostics.errors.iter())
        .map(|error| error.message.clone())
        .collect()
}

#[test]
fn phases_in_the_manifest_are_an_error_that_says_how_to_move() {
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
    let messages = rejected_with(&project);

    // Assert
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].ends_with(inka_core::manifest::PHASES_MOVED),
        "{messages:?}"
    );
}

#[test]
fn a_named_format_is_an_error_whichever_it_is() {
    for (format, said) in [
        (1, inka_core::manifest::FORMAT_1_MOVED),
        (2, inka_core::manifest::FORMAT_2_MOVED),
        (3, inka_core::manifest::FORMAT_3_NAMED),
    ] {
        // Arrange
        let project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
        let path = project.dir.path().join("inka.toml");
        let text = fs::read_to_string(&path).expect("the manifest reads");
        fs::write(
            &path,
            text.replace(
                "name = \"t\"\n",
                &format!("name = \"t\"\nformat = {format}\n"),
            ),
        )
        .expect("the manifest writes");

        // Act
        let messages = rejected_with(&project);

        // Assert: the project does not load, and the one error says what
        // to do.
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains(said), "{messages:?}");
    }
}

#[test]
fn check_says_that_a_stored_view_of_format_2_is_to_be_removed() {
    // Arrange: a stored view of the hash v3, and the same view as format 2
    // stored it, without `tags`, under the hash v2 of its content.
    let mut project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    let written = project.accept("alice", "leaf");
    let views = project.store().join(inka_core::records::VIEWS_DIR);
    let of_v3 = inka_core::records::load_view(&project.store(), written.view_hash())
        .expect("the view reads")
        .expect("the view is stored");
    let of_v2 = inka_core::hash::StoredView {
        tags: None,
        ..of_v3
    };
    let hash = of_v2
        .view_hash()
        .expect("a view of the hash v2")
        .to_string();
    let name = format!("{}.json", hash.trim_start_matches("sha256:"));
    fs::write(
        views.join(&name),
        serde_json::to_string(&of_v2).expect("the view serializes"),
    )
    .expect("the view writes");

    // Act
    let found = inka_core::records::check(project.dir.path(), inka_core::manifest::Format::V3);

    // Assert: the view of format 2 alone, by its file.
    let messages: Vec<&str> = (found.errors.iter())
        .map(|error| error.message.as_str())
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(&name), "{messages:?}");
    assert!(
        messages[0].ends_with(inka_core::manifest::VIEW_V2_MOVED),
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
    // Arrange
    let mut project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    project.accept("alice", "leaf");
    project.accept("bob", "root");

    // Act
    let evaluation = project.evaluate();

    // Assert: one acceptance of anyone is enough for each node.
    assert_eq!(good(&evaluation), ["leaf", "root"]);
}

#[test]
fn a_record_in_a_project_of_format_3_without_phases_names_no_phase() {
    // Arrange: one project without a policy, one whose policy declares no
    // phases.
    let without_policy = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    let without_phases = format_3(
        &[root_with("leaf"), fiat("leaf", "the leaf")],
        Some("role chief { alice }\n"),
    );

    for mut project in [without_policy, without_phases] {
        // Act
        let record = project.accept("alice", "leaf");

        // Assert: a record v3 with no phase, as the store reads it back.
        assert_eq!(record.version(), 3);
        assert_eq!(record.phase(), None);
        assert_eq!(project.records(), [record]);
    }
}

#[test]
fn check_does_not_say_that_format_3_is_experimental() {
    // Arrange
    let project = format_3(&[root_with("leaf"), fiat("leaf", "the leaf")], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let warnings = graph::check(&loaded).warnings;

    // Assert: nothing is said of the format, the only one there is.
    assert_eq!(warnings, []);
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

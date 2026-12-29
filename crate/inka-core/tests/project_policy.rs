//! What a project takes from its policy: it reads the policy that
//! `[policy]` names, and takes its phases from it
//! (`docs/en/design/policy-language.md`). A project without a policy has no
//! phases.

use std::fs;

use inka_core::argument::load_argument;
use inka_core::graph;
use inka_core::project::{load_project, load_project_with};
use inka_core::storage::{DiskText, Entry, ReadText};

mod common;
use common::project::{Project, fiat, good};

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
fn project_with(argument: &[String], policy: Option<&str>) -> Project {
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
    let mut project = project_with(&[root_with("leaf"), leaf_until("design")], Some(policy));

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
    let project = project_with(&[root_with("leaf"), leaf_until("flight")], Some(policy));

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
    let project = project_with(&[root_with("leaf"), leaf_until("design")], None);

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
fn a_manifest_with_a_table_or_a_key_it_does_not_have_is_refused() {
    for (find, put, named) in [
        (
            "[values]",
            "[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]",
            "unknown field `phases`",
        ),
        (
            "name = \"t\"\n",
            "name = \"t\"\nformat = 2\n",
            "unknown field `format`",
        ),
    ] {
        // Arrange
        let project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
        let path = project.dir.path().join("inka.toml");
        let text = fs::read_to_string(&path).expect("the manifest reads");
        fs::write(&path, text.replace(find, put)).expect("the manifest writes");

        // Act
        let messages = rejected_with(&project);

        // Assert: the project does not load, and the one error names what
        // the manifest does not have.
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains(named), "{messages:?}");
    }
}

#[test]
fn check_says_that_a_stored_view_without_tags_is_not_a_stored_view() {
    // Arrange: a stored view, and the same view without `tags`, under the
    // name of a hash.
    let mut project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    let written = project.accept("alice", "leaf");
    let views = project.store().join(inka_core::records::VIEWS_DIR);
    let stored = inka_core::records::load_view(&project.store(), written.view_hash())
        .expect("the view reads")
        .expect("the view is stored");
    let mut without = serde_json::to_value(&stored).expect("the view serializes");
    without
        .as_object_mut()
        .expect("an object")
        .remove("tags")
        .expect("a stored view has `tags`");
    let name = format!("{}.json", "5".repeat(64));
    fs::write(views.join(&name), without.to_string()).expect("the view writes");

    // Act
    let found = inka_core::records::check(project.dir.path());

    // Assert: that file alone.
    let messages: Vec<&str> = (found.errors.iter())
        .map(|error| error.message.as_str())
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(&name), "{messages:?}");
    assert!(
        messages[0].contains("is not a stored local view: missing field `tags`"),
        "{messages:?}"
    );
}

#[test]
fn check_says_that_a_stored_view_without_the_keys_of_the_items_is_not_a_stored_view() {
    for key in ["items", "references"] {
        // Arrange: a stored view, and the same view without the key, under
        // the name of a hash.
        let mut project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
        let written = project.accept("alice", "leaf");
        let views = project.store().join(inka_core::records::VIEWS_DIR);
        let stored = inka_core::records::load_view(&project.store(), written.view_hash())
            .expect("the view reads")
            .expect("the view is stored");
        let mut without = serde_json::to_value(&stored).expect("the view serializes");
        without
            .as_object_mut()
            .expect("an object")
            .remove(key)
            .expect("a stored view has the key");
        let name = format!("{}.json", "5".repeat(64));
        fs::write(views.join(&name), without.to_string()).expect("the view writes");

        // Act
        let found = inka_core::records::check(project.dir.path());

        // Assert: that file alone.
        let messages: Vec<&str> = (found.errors.iter())
            .map(|error| error.message.as_str())
            .collect();
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains(&name), "{messages:?}");
        assert!(
            messages[0].contains(&format!(
                "is not a stored local view: missing field `{key}`"
            )),
            "{messages:?}"
        );
    }
}

#[test]
fn the_errors_of_the_phases_of_a_policy_are_shown_in_the_policy() {
    // Arrange: `current` names no phase, and `test` is listed twice.
    let policy = "phases { design, test, test }\ncurrent flight\n";
    let project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], Some(policy));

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
fn a_policy_file_that_is_not_one_file_beside_the_records_keeps_the_project_from_loading() {
    // Arrange: a project whose policy is also there under `records/`, and
    // which has a directory `policy/`.
    let policy = "phases { design, test }\ncurrent design\n";
    let project = project_with(&[root_with("leaf"), leaf_until("design")], Some(policy));
    let dir = project.dir.path();
    fs::create_dir_all(dir.join("records")).expect("the directory creates");
    fs::write(dir.join("records/project.inkapolicy"), policy).expect("the policy writes");
    fs::create_dir_all(dir.join("policy")).expect("the directory creates");
    fs::create_dir_all(dir.join("sub")).expect("the directory creates");
    let absolute = dir.join("project.inkapolicy");
    let absolute = absolute.to_str().expect("a path in UTF-8");
    let loaded_naming = |file: &str| {
        // A literal string: a path of Windows is written with `\`.
        let manifest = manifest(None) + &format!("\n[policy]\nfile = '{file}'\n");
        fs::write(dir.join("inka.toml"), manifest).expect("the manifest writes");
        // An error of the manifest is said with the manifest, and is
        // given here without it.
        let of_the_manifest = format!("invalid {}: ", dir.join("inka.toml").display());
        load_project(dir).result.map(|_| ()).map_err(|error| {
            let said = error.to_string();
            match said.strip_prefix(&of_the_manifest) {
                Some(reason) => reason.to_owned(),
                None => said,
            }
        })
    };
    let beside_the_records = "the check against the history reads the policy file of a commit \
                              as one file beside the records";

    // Act & Assert: each is an error of the manifest, which names the path
    // and says why.
    assert_eq!(
        loaded_naming("records/project.inkapolicy"),
        Err(format!(
            "policy.file `records/project.inkapolicy` is under `records/`: \
             {beside_the_records}, and with the policy file among the records, one missing \
             file would leave the record lines unchecked; name a file outside `records/`"
        ))
    );
    for through_a_parent in ["sub/../project.inkapolicy", "../project.inkapolicy"] {
        assert_eq!(
            loaded_naming(through_a_parent),
            Err(format!(
                "policy.file `{through_a_parent}` has a `..` component: {beside_the_records}, \
                 and a name that `..` steps back over is read with everything under it, so one \
                 file missing there would leave the versions of the policy unchecked; name the \
                 file by its path from the project directory, without `..`"
            ))
        );
    }
    for directory in ["policy", "."] {
        assert_eq!(
            loaded_naming(directory),
            Err(format!(
                "policy.file `{directory}` is a directory: {beside_the_records}, and a \
                 directory is read with everything under it, so one file missing there would \
                 leave the versions of the policy unchecked; name the policy file itself"
            ))
        );
    }
    assert_eq!(
        loaded_naming(absolute),
        Err(format!(
            "policy.file `{absolute}` is an absolute path: the check against the history reads \
             the policy file from the commits of the project, by its path from the project \
             directory; name the file by that path"
        ))
    );
    // A file that is not there is the error it was, of the file.
    let missing = loaded_naming("gone.inkapolicy").expect_err("no such file");
    assert!(missing.starts_with("failed to read "), "{missing}");

    // An ordinary path loads, in a directory too.
    fs::write(dir.join("policy/project.inkapolicy"), policy).expect("the policy writes");
    assert_eq!(loaded_naming("project.inkapolicy"), Ok(()));
    assert_eq!(loaded_naming("./project.inkapolicy"), Ok(()));
    assert_eq!(loaded_naming("policy/project.inkapolicy"), Ok(()));
}

/// The disk, but for one directory that can be neither opened nor listed,
/// as one the process has no permission on.
struct Closed(std::path::PathBuf);

impl ReadText for Closed {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        if path == self.0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        DiskText.read(path)
    }

    fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<Entry>> {
        if dir == self.0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        DiskText.list(dir)
    }
}

#[test]
fn a_policy_file_that_is_a_directory_that_cannot_be_listed_is_refused_as_a_directory() {
    // Arrange: the manifest names a directory, which does not open and
    // does not list.
    let policy = "phases { design, test }\ncurrent design\n";
    let project = project_with(&[root_with("leaf"), leaf_until("design")], Some(policy));
    let dir = project.dir.path();
    fs::create_dir(dir.join("policy")).expect("the directory creates");
    fs::write(dir.join("inka.toml"), manifest(Some("policy"))).expect("the manifest writes");

    // Act
    let error = load_project_with(dir, &Closed(dir.join("policy")))
        .result
        .expect_err("a directory is no policy file");

    // Assert: the listing of the project says that it is a directory.
    let said = error.to_string();
    assert!(
        said.contains("inka.toml: policy.file `policy` is a directory: "),
        "{said}"
    );
}

#[test]
fn a_syntax_error_in_the_policy_keeps_the_project_from_loading() {
    // Arrange
    let project = project_with(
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
fn a_project_without_a_policy_needs_one_acceptance_of_anyone() {
    // Arrange
    let mut project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    project.accept("alice", "leaf");
    project.accept("bob", "root");

    // Act
    let evaluation = project.evaluate();

    // Assert: one acceptance of anyone is enough for each node.
    assert_eq!(good(&evaluation), ["leaf", "root"]);
}

#[test]
fn a_record_in_a_project_without_phases_names_no_phase() {
    // Arrange: one project without a policy, one whose policy declares no
    // phases.
    let without_policy = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);
    let without_phases = project_with(
        &[root_with("leaf"), fiat("leaf", "the leaf")],
        Some("role chief { alice }\n"),
    );

    for mut project in [without_policy, without_phases] {
        // Act
        let record = project.accept("alice", "leaf");

        // Assert: a record with no phase, as the store reads it back.
        assert_eq!(record.phase(), None);
        assert_eq!(project.records(), [record]);
    }
}

#[test]
fn check_warns_of_nothing_in_a_project_without_a_policy() {
    // Arrange
    let project = project_with(&[root_with("leaf"), fiat("leaf", "the leaf")], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let warnings = graph::check(&loaded).warnings;

    // Assert
    assert_eq!(warnings, []);
}

#[test]
fn check_reports_a_tag_written_twice_on_one_block() {
    // Arrange
    let leaf = "fiat leaf #eps #eps {\n    ```\n    the leaf\n    ```\n}\n\n".to_owned();
    let project = project_with(&[root_with("leaf"), leaf], None);

    // Act
    let loaded = load_project(project.dir.path())
        .result
        .expect("the project loads");
    let errors = graph::check(&loaded).errors;

    // Assert
    let messages: Vec<&str> = errors.iter().map(|error| error.message.as_str()).collect();
    assert_eq!(messages, ["duplicate tag `#eps`"]);
}

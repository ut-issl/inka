//! Subprocess tests for `inka check`: exit status and rendered output against
//! the checked-in fixtures.
//!
//! Broken fixtures are run with the fixture directory as the working directory
//! and `.` as the path argument, so the paths ariadne prints are relative and
//! stable across machines — a precondition for the snapshot below.

use assert_cmd::Command;
use predicates::prelude::*;

mod common;
use common::{local_fixture, workspace_fixture};

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    // No key of the person running the tests signs what they record.
    command.env(
        "INKA_CONFIG_DIR",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
    );
    command
}

#[test]
fn dogfood_project_checks_clean_with_no_output() {
    // Arrange & Act & Assert: the dogfood closing condition — a clean run with
    // exit 0 and nothing written to either stream.
    inka()
        .arg("check")
        .arg(workspace_fixture("dogfood"))
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn aocs_project_checks_clean() {
    inka()
        .arg("check")
        .arg(workspace_fixture("aocs"))
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn path_defaults_to_the_current_directory() {
    // Arrange & Act & Assert: `check` with no path argument checks the cwd.
    inka()
        .current_dir(workspace_fixture("dogfood"))
        .arg("check")
        .assert()
        .success()
        .stderr("");
}

#[test]
fn undefined_reference_fails_and_renders_a_snippet() {
    // Act
    let assert = inka()
        .current_dir(local_fixture("undefined-reference"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert: freeze the rendered snippet so display drift is caught.
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn an_undeclared_until_phase_fails_and_renders_a_snippet() {
    // Act: `until: P9` names a phase the manifest's order does not list.
    let assert = inka()
        .current_dir(local_fixture("unknown-until"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert: freeze the snippet pointing at the phase name.
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn unreachable_node_is_a_warning_and_still_exits_zero() {
    // Assert: a warning-only project is well-formed, so the exit status is 0
    // even though a diagnostic is printed.
    inka()
        .current_dir(local_fixture("unreachable"))
        .args(["check", "."])
        .assert()
        .success()
        .stderr(predicate::str::contains("unreachable"));
}

#[test]
fn errors_and_warnings_interleave_in_source_order() {
    // Act: the fixture combines a build error with independently detectable
    // shape findings. The early unreachable warning must still render first
    // despite being the lesser finding — order follows the source, not lane or
    // validation stage.
    let assert = inka()
        .current_dir(local_fixture("mixed"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert: freeze the interleaved rendering so ordering drift is caught.
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn a_project_naming_a_format_is_refused_and_told_what_to_do() {
    for (format, said) in [
        (1, inka_core::manifest::FORMAT_1_MOVED),
        (2, inka_core::manifest::FORMAT_2_MOVED),
        (3, inka_core::manifest::FORMAT_3_NAMED),
    ] {
        // Arrange: a project that names a format. Format 3 is the only one,
        // and a manifest does not name it.
        let dir = scratch(Some(format), &two_blocks("supporters"));

        // Act & Assert: one error, which says what to do, from every
        // command that reads the manifest.
        for command in ["check", "eval", "fmt"] {
            inka()
                .arg(command)
                .arg(dir.path())
                .assert()
                .failure()
                .code(1)
                .stdout("")
                .stderr(predicate::str::contains(said))
                .stderr(predicate::str::contains(
                    "https://www.space.t.u-tokyo.ac.jp/inka/migrating-to-format-3/",
                ));
        }
        inka()
            .args(["review", "--list", "--as", "alice", "--path"])
            .arg(dir.path())
            .assert()
            .failure()
            .stdout("")
            .stderr(predicate::str::contains(said));
    }
}

#[test]
fn phases_in_the_manifest_are_refused_and_told_how_to_move() {
    // Arrange: `[phases]`, where a project of format 2 declared its phases.
    let dir = scratch(None, &two_blocks("supporters"));
    let manifest = dir.path().join("inka.toml");
    let text = std::fs::read_to_string(&manifest).expect("read inka.toml");
    std::fs::write(
        &manifest,
        format!("{text}\n[phases]\norder = [\"P0\"]\ncurrent = \"P0\"\n"),
    )
    .expect("write inka.toml");

    // Act & Assert: one error, which says where the phases are declared
    // now and that the policy is to be accepted.
    for command in ["check", "eval", "fmt"] {
        inka()
            .arg(command)
            .arg(dir.path())
            .assert()
            .failure()
            .code(1)
            .stdout("")
            .stderr(predicate::str::contains(inka_core::manifest::PHASES_MOVED))
            .stderr(predicate::str::contains("`inka review --policy`"));
    }
}

#[test]
fn a_project_checks_clean_with_no_output() {
    inka()
        .current_dir(local_fixture("clean"))
        .args(["check", "."])
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn a_project_whose_phases_are_in_its_policy_checks_with_no_word_of_its_format() {
    // Arrange: written to a temporary directory, as CI formats every tracked
    // project; the phases come from the policy.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write inka.toml");
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        "phases { P0, P1 }\ncurrent P0\n",
    )
    .expect("write the policy");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters: a\n}\n\n\
         fiat a {\n    ```\n    a leaf\n    ```\n    until: P1\n}\n",
    )
    .expect("write the argument");

    // Act & Assert: the `until:` names a phase of the policy, so there is
    // no finding, and nothing says that the format is experimental.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn a_project_of_format_3_reports_its_policy_findings_at_their_places_in_the_policy() {
    // Arrange: the policy asks for a role it does not declare, and selects
    // nodes by a tag no node carries.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write inka.toml");
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        "role chief { dave }\n\naccept * #powr {\n    require: role(chef)\n}\n",
    )
    .expect("write the policy");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        two_blocks("supporters"),
    )
    .expect("write the argument");

    // Act
    let output = inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "."])
        .assert()
        .failure()
        .code(1)
        .get_output()
        .stderr
        .clone();

    // Assert: the error fails the check, and each finding names the policy
    // file, the line and the column in its own report.
    let stderr = String::from_utf8(output).expect("the report is text");
    for (heading, place) in [
        (
            "Error: unknown role `chef` in `role(chef)`; the policy declares `chief`",
            "./project.inkapolicy:4:14",
        ),
        (
            "Warning: no node carries the tag `#powr`",
            "./project.inkapolicy:3:10",
        ),
        (
            "Warning: no rule asks for role `chief`",
            "./project.inkapolicy:1:6",
        ),
    ] {
        assert_eq!(
            place_of(&stderr, heading),
            Some(common::with_native_separators(place)),
            "{stderr}"
        );
    }
}

/// The `file:line:column` the report that opens with `heading` points at:
/// the bracketed place on the line after the heading.
fn place_of(stderr: &str, heading: &str) -> Option<String> {
    let mut lines = stderr.lines();
    lines.find(|line| *line == heading)?;
    let place = lines.next()?;
    let inside = place.split_once('[')?.1.rsplit_once(']')?.0.trim();
    Some(inside.to_owned())
}

#[test]
fn a_policy_part_no_one_could_replace_fails_the_check_at_its_rule() {
    // Arrange: the rule on `current` asks for two chiefs, and the one chief
    // is named by `id(...)`, so is one reviewer.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write inka.toml");
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        "role chief { id(github:1) }\n\nphases { P0, P1 }\n\ncurrent P0\n\n\
         accept policy current {\n    require: role(chief, 2)\n}\n",
    )
    .expect("write the policy");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        two_blocks("supporters"),
    )
    .expect("write the argument");

    // Act & Assert: the error fails the check, at the heading of the rule.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "the rule `accept policy current` can never be met, so no later version of the \
             policy could change `current`: `role(chief, 2)` asks for 2 reviewers of role \
             `chief`, which can be held by 1 only: its one member is named by `id(...)`",
        ))
        .stderr(predicate::str::contains(common::with_native_separators(
            "./project.inkapolicy:7:1",
        )));
}

#[test]
fn single_points_warns_of_a_policy_part_that_hangs_on_one_person() {
    // Arrange: `dave` is the one chief, and the chief accepts the policy.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write inka.toml");
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        "role chief { dave }\n\naccept * {\n    require: role(chief)\n}\n\n\
         accept policy {\n    require: role(chief)\n}\n",
    )
    .expect("write the policy");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        two_blocks("supporters"),
    )
    .expect("write the argument");
    let warning = "the rule `accept policy` could not be met without `dave`, so a later version \
                   could change any part of the policy only with them";

    // Act & Assert: without the option, nothing is said of it.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "."])
        .assert()
        .success()
        .stderr(predicate::str::contains("could not be met without").not());
    // With it, a warning at the heading of the rule, and the check passes.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "--single-points", "."])
        .assert()
        .success()
        .stderr(predicate::str::contains(warning))
        .stderr(predicate::str::contains(common::with_native_separators(
            "./project.inkapolicy:7:1",
        )));
}

#[test]
fn single_points_reads_a_rule_on_nodes_for_the_nodes_of_its_side() {
    // Arrange: of the two fiat nodes, `leaf` on the pro side carries
    // `#power`, which `power-lead` is in charge of, and `doubt` on the con
    // side carries no tag.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("write inka.toml");
    std::fs::write(
        dir.path().join("project.inkapolicy"),
        "role power-lead for #power { alice, bob }\n\n\
         accept fiat * {\n    require: owner(node)\n}\n\n\
         resolved fiat * {\n    require: owner(node)\n}\n",
    )
    .expect("write the policy");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(
        dir.path().join("argument/main.inka"),
        "objective root {\n  ```\n  r\n  ```\n  supporters: leaf\n  defeaters: doubt\n}\n\n\
         fiat leaf #power {\n  ```\n  l\n  ```\n}\n\n\
         fiat doubt {\n  ```\n  d\n  ```\n}\n",
    )
    .expect("write the argument");

    // Act & Assert: the `resolved` rule is read for `doubt` alone, whose
    // owner no one is; the `accept` rule for `leaf`, which has one. The
    // check fails for another reason: no hold registers the defeater.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "--single-points", "."])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "defeater `doubt` is not registered",
        ))
        .stderr(predicate::str::contains(
            "no set of reviewers can meet the rule `resolved fiat *`: `owner(node)` asks for a \
             member of a role in charge of a tag of a node the rule selects, and there is none",
        ))
        .stderr(predicate::str::contains("the rule `accept fiat *`").not());
}

/// A project written to a temporary directory, not checked in: its argument
/// is one `inka fmt --check` would list or `inka check` would warn about, and
/// CI formats every tracked project. `format` of `None` leaves the key out.
fn scratch(format: Option<u8>, argument: &str) -> tempfile::TempDir {
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    let format = format.map_or_else(String::new, |format| format!("format = {format}\n"));
    std::fs::write(
        dir.path().join("inka.toml"),
        format!(
            "[project]\nname = \"demo\"\n{format}\n\
             [values]\nfiles = []\n"
        ),
    )
    .expect("write inka.toml");
    std::fs::create_dir(dir.path().join("argument")).expect("create argument/");
    std::fs::write(dir.path().join("argument/main.inka"), argument).expect("write the argument");
    dir
}

/// An objective resting on one fiat, with the list under `keyword`.
fn two_blocks(keyword: &str) -> String {
    format!(
        "objective root {{\n    ```\n    the root claim\n    ```\n    {keyword}: a\n}}\n\n\
         fiat a {{\n    ```\n    a supported leaf\n    ```\n}}\n"
    )
}

#[test]
fn an_argument_written_with_children_fails_the_check_naming_supporters() {
    // Arrange: `children:`, the earlier name of `supporters:`.
    let dir = scratch(None, &two_blocks("children"));

    // Act & Assert: refused, and told what to write instead, at the keyword.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "`children:` is no longer read: write `supporters:`",
        ))
        // Where the error points, in the separators of the machine: a
        // diagnostic names the file as the operating system writes it.
        .stderr(predicate::str::contains(common::with_native_separators(
            "./argument/main.inka:5:5",
        )));
}

#[test]
fn an_argument_written_with_supporters_checks_clean() {
    // Arrange: a manifest names no format.
    let dir = scratch(None, &two_blocks("supporters"));

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");
}

#[test]
fn defeaters_on_a_block_of_every_mode_are_taken_and_are_to_be_registered() {
    // Assert: the fixture hangs a counterclaim from an objective, a
    // structure, a bind and a fiat, and lists one block as a supporter in
    // one place and as a defeater in another, on the pro side both times.
    // The argument itself has no finding. The fixture has no records, so
    // each of its defeaters is named as one no hold registers, and nothing
    // else is printed but the note on the format.
    let unregistered = [
        "drag_model_valid",
        "drag_underestimated",
        "leak_rate_unknown",
        "margin_covers_solar_maximum",
        "test_at_room_temperature",
        "valve_sticks",
    ]
    .map(|id| {
        format!(
            "error: defeater `{id}` is not registered: no hold names it; start `inka review` \
             to register it\n"
        )
    })
    .concat();
    inka()
        .current_dir(local_fixture("defeaters"))
        .args(["check", "."])
        .assert()
        .code(1)
        .stdout("")
        .stderr(unregistered);
}

/// A root with a bind as its supporter and a bind as its defeater, and a
/// second defeater that rests on a bind and is answered by one.
const BINDS: &str = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: shown\n    defeaters:\n        contrary,\n        doubt\n}\n\n\
     bind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n\n\
     bind contrary {\n    ```\n    a test shows the contrary\n    ```\n    test: \"t::contrary\"\n}\n\n\
     structure doubt {\n    ```\n    the claim is too strong\n    ```\n    supporters: ground\n    defeaters: answer\n}\n\n\
     bind ground {\n    ```\n    a test shows the ground\n    ```\n    test: \"t::ground\"\n}\n\n\
     bind answer {\n    ```\n    a test answers the doubt\n    ```\n    test: \"t::answer\"\n}\n";

/// Delivers passing evidence for each of `tests` to the project at `dir`.
fn deliver(dir: &std::path::Path, tests: &[&str]) {
    let tests: Vec<String> = tests
        .iter()
        .map(|test| {
            format!(
                r#"{{"id":"{test}","body":"assert it","executions":[{{"case":"default","outcome":"pass"}}]}}"#
            )
        })
        .collect();
    std::fs::write(
        dir.join("evidence.json"),
        format!(
            r#"{{"v":1,"provenance":{{"capsula_run_id":"r","source_revision":"s"}},"tests":[{}]}}"#,
            tests.join(",")
        ),
    )
    .expect("write the evidence");
    let manifest = dir.join("inka.toml");
    let text = std::fs::read_to_string(&manifest).expect("read inka.toml");
    if !text.contains("[evidence]") {
        std::fs::write(
            &manifest,
            format!("{text}\n[evidence]\nfiles = [\"evidence.json\"]\n"),
        )
        .expect("write inka.toml");
    }
}

#[test]
fn a_bind_without_evidence_is_no_error_on_the_con_side_nor_under_defeaters() {
    // Arrange: no evidence is imported for any of the four binds.
    let dir = scratch(None, BINDS);

    // Act
    let output = inka()
        .current_dir(dir.path())
        .args(["check", "."])
        .output()
        .expect("inka runs");
    let said = String::from_utf8(output.stderr).expect("UTF-8");

    // Assert: no bind is an error for its evidence. The defeaters, those
    // without evidence among them, are hashed and are named as not
    // registered, like every other defeater.
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(!said.contains("cannot be reviewed yet"), "{said}");
    for id in ["answer", "contrary", "doubt"] {
        assert!(
            said.contains(&format!("defeater `{id}` is not registered")),
            "{id}: {said}"
        );
    }
    assert!(!said.contains("`shown`"), "{said}");

    // A hold on each registers it, also on a bind without its evidence,
    // and the project then checks. An accept of such a bind is refused.
    for id in ["contrary", "doubt", "answer"] {
        inka()
            .current_dir(dir.path())
            .args(["review", "--path", ".", "--as", "alice", id, "--hold"])
            .args(["--comment", "registered from source"])
            .assert()
            .success();
    }
    inka()
        .current_dir(dir.path())
        .args(["check", "."])
        .assert()
        .success();
    inka()
        .current_dir(dir.path())
        .args([
            "review", "--path", ".", "--as", "alice", "shown", "--accept",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`shown` takes no accept now: the project imports no test evidence: nothing provides `t::shown`",
        ));
    // The counterclaim can be dismissed, with a reason; the bind that
    // supports the root cannot.
    inka()
        .current_dir(dir.path())
        .args([
            "review",
            "--path",
            ".",
            "--as",
            "bob",
            "contrary",
            "--dismiss",
        ])
        .args(["--comment", "the evidence cannot be gathered"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "recorded dismiss of bind:contrary",
        ));
    inka()
        .current_dir(dir.path())
        .args(["review", "--path", ".", "--as", "bob", "shown", "--dismiss"])
        .args(["--comment", "cannot be gathered"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "`shown` cannot be dismissed: a dismissal sets aside a bind of the con side whose \
             evidence is not imported, and `shown` is on the pro side",
        ));

    // The evaluation says what is not established, and why.
    inka()
        .current_dir(dir.path())
        .args(["eval", "."])
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "bind:shown: the project imports no test evidence: nothing provides `t::shown`",
        ))
        .stdout(predicate::str::contains(
            "bind:contrary: on hold by ? alice on the command line, placed on bind:contrary: registered from source",
        ));
}

#[test]
fn a_bind_whose_evidence_is_imported_is_left_to_the_registration_check() {
    // Arrange: evidence for the three binds the rule is about; the bind
    // that supports the root still has none.
    let dir = scratch(None, BINDS);
    deliver(dir.path(), &["t::contrary", "t::ground", "t::answer"]);

    // Act & Assert: no bind is unfinished any more. Those listed under
    // `defeaters:` can take a hold now, and are named as not registered.
    let output = inka()
        .current_dir(dir.path())
        .args(["check", "."])
        .output()
        .expect("inka runs");
    let said = String::from_utf8(output.stderr).expect("UTF-8");
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(!said.contains("cannot be reviewed yet"), "{said}");
    for id in ["answer", "contrary", "doubt"] {
        assert!(
            said.contains(&format!("defeater `{id}` is not registered")),
            "{id}: {said}"
        );
    }
    assert!(!said.contains("`shown`"), "{said}");

    // The project imports evidence, which lacks the test of `shown`: that is
    // what is said, and not that it imports none.
    let lacks = "no imported test evidence provides `t::shown`";
    inka()
        .current_dir(dir.path())
        .args(["eval", "."])
        .assert()
        .code(1)
        .stdout(predicate::str::contains(format!("bind:shown: {lacks}")))
        .stdout(predicate::str::contains("imports no test evidence").not());
    inka()
        .current_dir(dir.path())
        .args(["review", "--path", ".", "--as", "alice", "--list"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "evidence not there: {lacks}"
        )));
    inka()
        .current_dir(dir.path())
        .args([
            "review", "--path", ".", "--as", "alice", "shown", "--accept",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!(
            "`shown` takes no accept now: {lacks}"
        )));
}

#[test]
fn a_bind_without_evidence_that_only_supports_a_claim_checks() {
    let supported = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: shown\n}\n\n\
                     bind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n";
    // Arrange & Act & Assert: the check passes, and it is the evaluation
    // that says the bind is not established.
    let dir = scratch(None, supported);
    inka()
        .current_dir(dir.path())
        .args(["check", "."])
        .assert()
        .success()
        .stderr(predicate::str::contains("cannot be reviewed yet").not());
    inka()
        .current_dir(dir.path())
        .args(["eval", "."])
        .assert()
        .code(1)
        .stdout(predicate::str::contains(
            "bind:shown: the project imports no test evidence: nothing provides `t::shown`",
        ));
}

#[test]
fn a_node_reachable_on_both_sides_fails_and_renders_a_snippet() {
    // Act: `shared` supports the objective and argues against one of the
    // objective's supporters.
    let assert = inka()
        .current_dir(local_fixture("both-sides"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert: freeze the snippet naming the block, and only that block.
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn a_side_conflict_beside_an_undefined_reference_reports_both_and_does_not_panic() {
    // Arrange: `root` names `x` in both lists and, before it, `ghost`,
    // which no block defines.
    let dir = scratch(
        None,
        "objective root {\n    ```\n    the root claim\n    ```\n    supporters:\n        x,\n        \
         ghost\n    defeaters: x\n}\n\n\
         fiat x {\n    ```\n    named twice\n    ```\n}\n",
    );

    // Act & Assert: both findings, and the exit status of a failed check,
    // not of a crash.
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("undefined reference `ghost`"))
        .stderr(predicate::str::contains(
            "`x` is reachable on both sides: on the pro side as a supporter of the \
             pro-side `root`, and on the con side as a defeater of the pro-side `root`",
        ))
        .stderr(predicate::str::contains("panicked").not());
}

#[test]
fn a_cycle_through_a_defeaters_edge_fails_and_renders_a_snippet() {
    // Act: two blocks that list each other as defeaters.
    let assert = inka()
        .current_dir(local_fixture("defeater-cycle"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn an_undefined_defeater_fails_the_way_an_undefined_supporter_does() {
    // Act
    let assert = inka()
        .current_dir(local_fixture("undefined-defeater"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1);

    // Assert: the message of `undefined_reference_fails_and_renders_a_snippet`,
    // pointing into the other list.
    let stderr = String::from_utf8(assert.get_output().stderr.clone())
        .expect("diagnostic output should be valid UTF-8");
    insta::assert_snapshot!(common::with_forward_slashes(&stderr));
}

#[test]
fn an_unknown_format_fails_the_check_naming_the_value() {
    // Arrange: written to a temporary directory, not checked in. CI formats
    // every tracked project, and one whose manifest is rejected must fail it.
    let dir = tempfile::TempDir::new().expect("create a temp dir");
    std::fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"demo\"\nformat = 4\n\n\
         [values]\nfiles = []\n",
    )
    .expect("write inka.toml");

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("unknown project format 4"))
        .stderr(predicate::str::contains(
            "format 3 is the only format, and inka.toml does not name it",
        ));
}

#[test]
fn missing_objective_reports_an_unanchored_error() {
    inka()
        .current_dir(local_fixture("no-objective"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("no objective block found"));
}

#[test]
fn an_invalid_evidence_file_fails_the_check() {
    // Act & Assert: the same input error `eval` reports, so a project with a
    // broken `[evidence]` file never passes `check` only to fail at `eval`.
    inka()
        .current_dir(local_fixture("broken-evidence"))
        .args(["check", "."])
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("test evidence"));
}

#[test]
fn missing_manifest_reports_a_structural_error() {
    // Arrange: a directory that exists but holds no inka.toml.
    let without_manifest = local_fixture("no-objective").join("argument");

    // Act & Assert
    inka()
        .arg("check")
        .arg(without_manifest)
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("inka.toml"));
}

#[test]
fn no_subcommand_is_a_usage_error() {
    // clap rejects a missing subcommand with its own exit code 2.
    inka().assert().failure().code(2);
}

/// The ANSI Control Sequence Introducer that every colour escape begins with.
const ANSI_ESCAPE: &str = "\u{1b}[";

#[test]
fn color_always_emits_ansi_even_when_piped() {
    // A subprocess pipe is not a terminal, so only `--color always` forces the
    // coloured path here.
    inka()
        .current_dir(local_fixture("undefined-reference"))
        .args(["check", "--color", "always", "."])
        .assert()
        .failure()
        .stderr(predicate::str::contains(ANSI_ESCAPE));
}

#[test]
fn color_never_suppresses_ansi() {
    inka()
        .current_dir(local_fixture("undefined-reference"))
        .args(["check", "--color", "never", "."])
        .assert()
        .failure()
        .stderr(predicate::str::contains(ANSI_ESCAPE).not());
}

#[test]
fn explicit_color_overrides_no_color_env() {
    // An explicit `--color always` wins over a `NO_COLOR` request.
    inka()
        .current_dir(local_fixture("undefined-reference"))
        .env("NO_COLOR", "1")
        .args(["check", "--color", "always", "."])
        .assert()
        .failure()
        .stderr(predicate::str::contains(ANSI_ESCAPE));
}

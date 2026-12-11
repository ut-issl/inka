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
    Command::cargo_bin("inka").expect("the inka binary should build")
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
fn a_project_naming_format_1_checks_clean_with_no_output() {
    // Assert: naming the default changes nothing, so no diagnostic is printed.
    inka()
        .current_dir(local_fixture("format-1"))
        .args(["check", "."])
        .assert()
        .success()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::is_empty());
}

#[test]
fn a_project_of_format_2_is_read_and_told_the_format_is_experimental() {
    // Assert: the project loads and passes, with the warning on the way.
    inka()
        .current_dir(local_fixture("format-2"))
        .args(["check", "."])
        .assert()
        .success()
        .stderr(predicate::str::contains("project format 2 is experimental"));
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
             [phases]\norder = [\"P0\"]\ncurrent = \"P0\"\n\n[values]\nfiles = []\n"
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
fn an_argument_written_with_children_still_checks_with_a_warning_naming_supporters() {
    // Arrange
    let dir = scratch(None, &two_blocks("children"));

    // Act & Assert: accepted, and told what the property is called now.
    inka()
        .current_dir(dir.path())
        .args(["--color", "never", "check", "."])
        .assert()
        .success()
        .stdout("")
        .stderr(predicate::str::contains("Warning"))
        .stderr(predicate::str::contains(
            "`children:` is now written `supporters:`",
        ))
        // Where the warning points, in the separators of the machine: a
        // diagnostic names the file as the operating system writes it.
        .stderr(predicate::str::contains(common::with_native_separators(
            "./argument/main.inka:5:5",
        )));
}

#[test]
fn an_argument_written_with_supporters_checks_clean_under_either_format() {
    // Arrange
    let format_1 = scratch(None, &two_blocks("supporters"));
    let format_2 = scratch(Some(2), &two_blocks("supporters"));

    // Act & Assert: nothing but the note every project of format 2 gets.
    inka()
        .arg("check")
        .arg(format_1.path())
        .assert()
        .success()
        .stdout("")
        .stderr("");
    inka()
        .arg("check")
        .arg(format_2.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("children").not())
        .stderr(predicate::str::contains("project format 2 is experimental"));
}

#[test]
fn children_is_warned_about_under_format_2_as_well() {
    // Arrange
    let dir = scratch(Some(2), &two_blocks("children"));

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "`children:` is now written `supporters:`",
        ));
}

#[test]
fn a_block_with_both_supporters_and_children_fails_the_check() {
    // Arrange
    let argument =
        two_blocks("supporters").replace("supporters: a", "supporters: a\n    children: a");
    let dir = scratch(None, &argument);

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "a block cannot have both `supporters:` and `children:`",
        ));
}

#[test]
fn defeaters_in_a_project_of_format_1_fails_the_check_naming_the_format() {
    // Arrange: the argument of the `defeaters` fixture, in a project that
    // names no format.
    let argument = std::fs::read_to_string(local_fixture("defeaters").join("argument/main.inka"))
        .expect("read the fixture");
    let dir = scratch(None, &argument);

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains(
            "`defeaters:` belongs to project format 2",
        ));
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
        .stderr(format!(
            "{unregistered}warning: project format 2 is experimental: what inka does under it \
             changes between releases until the format is complete\n"
        ));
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
    let dir = scratch(Some(2), BINDS);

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
            "bind:contrary: on hold by alice, placed on bind:contrary: registered from source",
        ));
}

#[test]
fn a_bind_whose_evidence_is_imported_is_left_to_the_registration_check() {
    // Arrange: evidence for the three binds the rule is about; the bind
    // that supports the root still has none.
    let dir = scratch(Some(2), BINDS);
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
fn a_bind_without_evidence_that_only_supports_a_claim_checks_under_either_format() {
    let supported = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: shown\n}\n\n\
                     bind shown {\n    ```\n    a test shows it\n    ```\n    test: \"t::shown\"\n}\n";
    for format in [Some(2), None] {
        // Arrange & Act & Assert: the check passes, and it is the
        // evaluation that says the bind is not established.
        let dir = scratch(format, supported);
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
}

#[test]
fn the_check_of_a_project_of_format_1_does_not_read_its_approvals() {
    // Arrange: a project of format 1 whose store holds a file that is no
    // record file at all.
    let supported = "objective root {\n    ```\n    the root claim\n    ```\n    supporters: leaf\n}\n\n\
                     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";
    for format in [None, Some(1)] {
        let dir = scratch(format, supported);
        std::fs::create_dir(dir.path().join("approvals")).expect("create approvals/");
        std::fs::write(dir.path().join("approvals/alice.jsonl"), "not a record\n")
            .expect("write the file");

        // Act & Assert: a project of format 1 has no defeaters to look
        // for in its records, and the check says nothing of the store, as
        // it never did. The evaluation is what reads it.
        inka()
            .current_dir(dir.path())
            .args(["check", "."])
            .assert()
            .success()
            .stdout("")
            .stderr("");
        inka()
            .current_dir(dir.path())
            .args(["eval", "."])
            .assert()
            .failure();
    }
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
        Some(2),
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
        "[project]\nname = \"demo\"\nformat = 3\n\n\
         [phases]\norder = [\"P0\"]\ncurrent = \"P0\"\n\n[values]\nfiles = []\n",
    )
    .expect("write inka.toml");

    // Act & Assert
    inka()
        .arg("check")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("unknown project format 3"))
        .stderr(predicate::str::contains("formats 1 and 2"));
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

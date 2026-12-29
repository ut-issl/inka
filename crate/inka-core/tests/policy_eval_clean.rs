//! `eval-clean` (`docs/en/design/policy-language.md` → `eval-clean`): a
//! rule on the part `current` of a policy that asks that the evaluation
//! passed when the acceptance of a new `current` was recorded.
//!
//! - At recording, an acceptance of `current` that names such a version is
//!   written only while the argument passes the evaluation under that
//!   version, and nothing is written otherwise.
//! - At evaluation, a recorded acceptance counts as recorded: a later edit
//!   of the argument does not take the phase back.
//! - Against the history, the step that adds such an acceptance is held to
//!   it: the commit is evaluated as the recording evaluates the working
//!   tree.
//!
//! Each test writes a project as a reviewer would. The tests of the history
//! take what the project holds at each point as a commit, and give the
//! commits to a storage in memory as its history.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use inka_core::history::{What, check, check_since};
use inka_core::identity::Issuers;
use inka_core::policy::formal::{MissingPart, missing_part};
use inka_core::policy::review::review;
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Label};
use inka_core::record::part::{Part, PartFields, PartRecord};
use inka_core::recording::{PartOperation, Refusal, Replaced};
use inka_core::records;
use inka_core::review::DecideError;
use inka_core::storage::{Committed, InMemory, Parent, Range, Step, WorkingTree};

mod common;
use common::project::Project;

/// `root` rests on `cell`.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
}

fiat cell {
    ```
    the cell
    ```
}
";

/// The first version: `carol` is the chief, who accepts every part of the
/// policy, and the phase advances only after a clean evaluation.
const FIRST: &str = "\
role chief { carol }
phases { draft, pdr }
current draft

accept policy {
    require: role(chief)
}

accept policy current {
    require: eval-clean and role(chief)
}
";

/// A project with `ARGUMENT`, whose policy `policy` is formal as a first
/// version. No node is accepted yet.
fn founded_with(policy: &str) -> Project {
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, policy);
    project.found_policy("founder");
    project
}

fn founded() -> Project {
    founded_with(FIRST)
}

/// Writes the policy file of `project`.
fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
}

/// `policy` with the phase advanced to `pdr`.
fn advanced(policy: &str) -> String {
    policy.replace("current draft", "current pdr")
}

/// An acceptance of the part `part`.
fn accept(part: &str) -> PartOperation {
    PartOperation::Accept {
        part: part.to_owned(),
        comment: None,
    }
}

/// Every file under `directory`, with its content.
fn files_under(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn below(directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(directory).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                below(&path, files);
            } else {
                let content = fs::read(&path).expect("the file reads");
                files.insert(path, content);
            }
        }
    }
    let mut files = BTreeMap::new();
    below(directory, &mut files);
    files
}

/// What the acceptances of the part `current` of the policy in the file
/// lack to replace the version `replaced`, as the review of the policy
/// says it.
fn missing_of_current(
    project: &Project,
    replaced: inka_core::hash::ViewHash,
) -> Option<MissingPart> {
    let found = review(
        &project.argument(),
        &project.all_records(),
        Replaced::Version(replaced),
        None,
    )
    .expect("the policy is reviewed");
    (found.parts.into_iter())
        .find(|part| part.part == "current")
        .and_then(|part| part.missing)
}

#[test]
fn a_new_current_is_refused_while_the_evaluation_fails_and_recorded_once_it_passes() {
    // Arrange: the first version is formal, and no node is accepted. The
    // phase is advanced in the file.
    let mut project = founded();
    let first = project.policy_version();
    write(&project, &advanced(FIRST));
    let store = files_under(&project.store());

    // Act: the chief accepts the new `current` while the evaluation fails.
    let refused = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect_err("the evaluation fails");
    let after_the_refusal = files_under(&project.store());

    // Assert: refused for the rule, with what is not established in the
    // words of `inka eval`, and nothing is written.
    assert!(
        matches!(
            &refused,
            DecideError::Refused(Refusal::EvalNotClean { version, .. }) if *version == first
        ),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "the acceptance of `current` is not recorded: a rule of the version {first}, which \
             it replaces, asks for a clean evaluation (`eval-clean`), and the evaluation under \
             that version does not pass: established 0/2; blame: fiat:cell: no acceptance \
             covers the current content; objective:root: no acceptance covers the current \
             content"
        )
    );
    assert_eq!(after_the_refusal, store, "a refusal writes nothing");
    assert!(project.evaluate().policy_not_formal.is_some());

    // Act: the argument is accepted, and the chief accepts again.
    project.accept("alice", "cell");
    project.accept("alice", "root");
    let recorded = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect("the evaluation passes");

    // Assert: recorded to replace the first version, and the new version
    // is formal.
    assert_eq!(recorded.policy_version(), Some(first));
    let evaluation = project.evaluate();
    assert_eq!(evaluation.policy_not_formal, None);
    assert!(evaluation.is_clean());
}

#[test]
fn an_edit_after_the_phase_advanced_does_not_make_the_policy_not_formal() {
    // Arrange: the phase advanced on a clean evaluation.
    let mut project = founded();
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    project.accept_part("carol", "current", Replaced::Version(first));
    assert!(project.evaluate().is_clean());

    // Act: the argument is edited, and no longer evaluates clean.
    project.write(&[ARGUMENT.replace("the cell", "another cell")]);
    let evaluation = project.evaluate();

    // Assert: the argument is not established, and the policy stays
    // formal: the acceptance counts as it was recorded.
    assert!(!evaluation.is_clean());
    assert_eq!(common::project::blamed(&evaluation), ["cell", "root"]);
    assert_eq!(evaluation.policy_not_formal, None);
}

#[test]
fn the_other_predicates_of_the_requirement_keep_their_meaning() {
    // Arrange: the evaluation passes, and the phase is advanced in the
    // file.
    let mut project = founded();
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    let before = missing_of_current(&project, first);

    // Act: someone who is not the chief accepts `current`.
    project.accept_part("mallory", "current", Replaced::Version(first));
    let by_another = missing_of_current(&project, first);
    let not_formal = project.evaluate().policy_not_formal.is_some();
    // Then the chief does.
    project.accept_part("carol", "current", Replaced::Version(first));
    let by_the_chief = missing_of_current(&project, first);

    // Assert: with no acceptance, `eval-clean` is among what is missing,
    // and the review says so; an acceptance by anyone answers it, and
    // `role(chief)` is still asked of both rules on the part.
    let rules = vec![
        "accept policy current".to_owned(),
        "accept policy".to_owned(),
    ];
    let before = before.expect("acceptances are missing");
    assert_eq!(
        before,
        MissingPart {
            part: "current".to_owned(),
            rules: rules.clone(),
            eval_clean: true,
        }
    );
    assert_eq!(
        missing_part(&before),
        "current: the acceptances do not meet the rule `accept policy current` of that \
         version; the acceptances do not meet the rule `accept policy` of that version; \
         `eval-clean` is not met: no acceptance of it is recorded yet, and one is recorded \
         only while the evaluation passes"
    );
    assert_eq!(
        by_another,
        Some(MissingPart {
            part: "current".to_owned(),
            rules,
            eval_clean: false,
        })
    );
    assert!(not_formal);
    assert_eq!(by_the_chief, None);
    assert_eq!(project.evaluate().policy_not_formal, None);
}

#[test]
fn the_evaluation_is_made_under_the_rules_of_the_version_replaced() {
    // Arrange: the first version asks the chief for every fiat. The
    // proposed version drops that rule and advances the phase, and `cell`
    // has an acceptance of someone else: the argument would pass under the
    // proposed rules, and does not under those in force.
    let strict = format!("{FIRST}\naccept fiat * {{\n    require: role(chief)\n}}\n");
    let mut project = founded_with(&strict);
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));

    // Act
    let refused = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect_err("the rules in force are not met");
    // The chief accepts `cell`, under the proposed version: the record
    // names a version that is not formal, and holds no role.
    project.accept("carol", "cell");
    let still = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect_err("a record under the proposed version holds no role");

    // Assert
    let said = |refused: &DecideError| refused.to_string();
    assert!(
        said(&refused).ends_with(
            "does not pass: established 0/2; blame: fiat:cell: the acceptances do not meet \
             the rule `accept fiat *` of the policy"
        ),
        "{refused}"
    );
    assert_eq!(said(&still), said(&refused));
}

#[test]
fn a_hold_an_abstain_and_an_acceptance_of_another_part_are_not_held_to_it() {
    // Arrange: no node is accepted, so the evaluation fails. The proposed
    // version advances the phase and adds a chief.
    let mut project = founded();
    let first = project.policy_version();
    write(
        &project,
        &advanced(FIRST).replace("{ carol }", "{ carol, dave }"),
    );
    let replaced = Replaced::Version(first);

    // Act
    let role = project.apply_on_part("carol", accept("role:chief"), replaced);
    let abstain = project.apply_on_part(
        "dave",
        PartOperation::Abstain {
            part: "current".to_owned(),
            comment: None,
        },
        replaced,
    );
    let hold = project.apply_on_part(
        "erin",
        PartOperation::Hold {
            part: "current".to_owned(),
            comment: Some("not yet".to_owned()),
        },
        replaced,
    );
    let current = project.apply_on_part("carol", accept("current"), replaced);

    // Assert: `eval-clean` is asked of an acceptance of `current`.
    assert!(role.is_ok(), "{role:?}");
    assert!(abstain.is_ok(), "{abstain:?}");
    assert!(hold.is_ok(), "{hold:?}");
    assert!(
        matches!(
            current,
            Err(DecideError::Refused(Refusal::EvalNotClean { .. }))
        ),
        "{current:?}"
    );
}

#[test]
fn a_first_version_and_a_version_that_does_not_ask_hold_an_acceptance_to_nothing() {
    // Arrange / Act: the first version itself asks `eval-clean`, and is
    // founded under no policy while no node is accepted.
    let asking = founded();
    // A version that does not ask it is replaced while the evaluation
    // fails.
    let plain = FIRST.replace("eval-clean and role(chief)", "role(chief)");
    let mut project = founded_with(&plain);
    let first = project.policy_version();
    write(&project, &advanced(&plain));
    let recorded = project.apply_on_part("carol", accept("current"), Replaced::Version(first));

    // Assert
    assert_eq!(asking.evaluate().policy_not_formal, None);
    assert!(!asking.evaluate().is_clean());
    assert!(recorded.is_ok(), "{recorded:?}");
    assert_eq!(project.evaluate().policy_not_formal, None);
}

#[test]
fn eval_clean_asked_of_other_parts_is_met_by_nothing() {
    // Arrange: a version whose rule on every part asks `eval-clean`, which
    // `inka check` rejects, is formal as a first version. The argument
    // passes the evaluation.
    let everywhere = FIRST.replace(
        "accept policy {\n    require: role(chief)\n}",
        "accept policy {\n    require: eval-clean\n}",
    );
    let mut project = founded_with(&everywhere);
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(
        &project,
        &everywhere.replace("{ carol }", "{ carol, dave }"),
    );

    // Act: the changed part is accepted.
    project.accept_part("carol", "role:chief", Replaced::Version(first));
    let not_formal = project.evaluate().policy_not_formal.expect("not formal");

    // Assert: the acceptance does not answer `eval-clean` there.
    assert_eq!(
        not_formal.replacing[0].missing,
        [MissingPart {
            part: "role:chief".to_owned(),
            rules: vec!["accept policy".to_owned()],
            eval_clean: false,
        }]
    );
}

#[test]
fn a_rule_that_asks_eval_clean_selects_the_part_current_and_changes_no_requirement_of_a_node() {
    // Arrange: the rule on `current` is added to a version without it.
    let plain = FIRST.replace(
        "\naccept policy current {\n    require: eval-clean and role(chief)\n}\n",
        "",
    );
    let project = founded_with(&plain);
    let first = project.policy_version();
    write(&project, FIRST);
    let argument = project.argument();

    // Act: what the rules change, and the review of the changed parts.
    let effects = inka_core::policy::effect::of_change(
        &argument.view,
        argument.policy.as_ref().expect("a policy"),
        &project.all_records(),
        Some(first),
    )
    .expect("the effects are computed");
    let added: Vec<_> = (effects.iter())
        .filter(|effect| effect.change == inka_core::policy::effect::RuleChange::Added)
        .collect();
    let found = review(
        &argument,
        &project.all_records(),
        Replaced::Version(first),
        None,
    )
    .expect("the policy is reviewed");
    let rule = (found.parts.iter())
        .find(|part| part.part == "rule:accept policy current")
        .expect("the rule is a changed part");

    // Assert: the rule selects the part `current` of its own version and
    // no node, and is shown in its canonical form. The version replaced
    // does not ask `eval-clean`, so nothing of it is missing for the rule.
    assert_eq!(added.len(), 1, "{effects:?}");
    assert_eq!(added[0].part, "rule:accept policy current");
    assert_eq!(added[0].selects, Vec::<String>::new());
    assert_eq!(added[0].selects_parts, ["current"]);
    assert!(added[0].changed.is_empty(), "{:?}", added[0].changed);
    assert_eq!(
        rule.after,
        "accept policy current {\n    require: eval-clean and role(chief, 1)\n}\n"
    );
    assert_eq!(
        rule.missing.as_ref().map(|missing| missing.eval_clean),
        Some(false)
    );
}

#[test]
fn the_version_in_the_file_is_read_from_the_file_when_the_store_lacks_its_copy() {
    // Arrange: the first version, which asks `eval-clean`, is formal, and
    // its stored copy is gone, as a write that failed leaves a record on a
    // part without its version. No node is accepted.
    let mut project = founded();
    let first = project.policy_version();
    let copies = files_under(&project.store().join("policies"));
    let [copy] = copies.keys().collect::<Vec<_>>()[..] else {
        panic!("one stored version: {:?}", copies.keys());
    };
    fs::remove_file(copy).expect("the copy is removed");
    let before = files_under(&project.store());

    // Act: an acceptance of `current` on the formal version, which names
    // that version itself, while the evaluation fails and once it passes.
    let refused = project.apply_on_part("carol", accept("current"), Replaced::None);
    let after_the_refusal = files_under(&project.store());
    project.accept("alice", "cell");
    project.accept("alice", "root");
    let recorded = project.apply_on_part("carol", accept("current"), Replaced::None);

    // Assert: held to the evaluation all the same, with nothing written;
    // then recorded, and the copy is put back by the same write.
    assert!(
        matches!(
            &refused,
            Err(DecideError::Refused(Refusal::EvalNotClean { version, .. })) if *version == first
        ),
        "{refused:?}"
    );
    assert_eq!(after_the_refusal, before, "a refusal writes nothing");
    let recorded = recorded.expect("the evaluation passes");
    assert_eq!(recorded.policy_version(), Some(first));
    assert!(copy.is_file(), "the copy is restored");
}

#[test]
fn eval_clean_is_found_under_or_and_in_a_nested_expression() {
    for requirement in [
        "any(1) or eval-clean",
        "role(chief) and (any(2) or eval-clean)",
    ] {
        // Arrange: no node is accepted, and the phase is advanced.
        let policy = FIRST.replace("eval-clean and role(chief)", requirement);
        let mut project = founded_with(&policy);
        let first = project.policy_version();
        write(&project, &advanced(&policy));
        let before = files_under(&project.store());

        // Act
        let refused = project.apply_on_part("carol", accept("current"), Replaced::Version(first));
        let after_the_refusal = files_under(&project.store());
        project.accept("alice", "cell");
        project.accept("alice", "root");
        let recorded = project.apply_on_part("carol", accept("current"), Replaced::Version(first));

        // Assert
        assert!(
            matches!(
                refused,
                Err(DecideError::Refused(Refusal::EvalNotClean { .. }))
            ),
            "{requirement}: {refused:?}"
        );
        assert_eq!(after_the_refusal, before, "{requirement}");
        assert!(recorded.is_ok(), "{requirement}: {recorded:?}");
        assert_eq!(project.evaluate().policy_not_formal, None, "{requirement}");
    }
}

/// `ARGUMENT`, and beside it `side`, which rests on `spare`.
fn with_a_side() -> String {
    format!(
        "{ARGUMENT}\nobjective side {{\n    ```\n    another claim\n    ```\n    supporters: spare\n}}\n\n\
         fiat spare {{\n    ```\n    a spare\n    ```\n}}\n"
    )
}

/// A project whose every node is established under the first version,
/// with a hold of `erin` that fails the overall result: it was placed on
/// `spare`, and `spare` is gone with the node that listed it.
fn with_a_hold_that_fails() -> Project {
    let mut project = founded();
    project.write(&[with_a_side()]);
    project.hold("erin", "spare", "not this one");
    project.write(&[ARGUMENT.to_owned()]);
    project.accept("alice", "cell");
    project.accept("alice", "root");
    project
}

/// The second version of the tests of `until:`: it declares the phase
/// `cdr`, which the first does not, and advances to `pdr`.
fn with_cdr() -> String {
    advanced(FIRST).replace("{ draft, pdr }", "{ draft, pdr, cdr }")
}

/// `ARGUMENT` with `cell` provisional until `cdr`.
fn until_cdr() -> String {
    ARGUMENT.replace(
        "    the cell\n    ```\n",
        "    the cell\n    ```\n    until: cdr\n",
    )
}

#[test]
fn a_hold_that_fails_the_overall_result_refuses_the_acceptance_though_every_node_is_established() {
    // Arrange
    let mut project = with_a_hold_that_fails();
    let first = project.policy_version();
    write(&project, &advanced(FIRST));
    let before = files_under(&project.store());

    // Act
    let refused = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect_err("a hold fails the overall result");

    // Assert: the count is whole, and the hold is what is said.
    let said = refused.to_string();
    assert!(
        said.contains(
            "does not pass: established 2/2; holds that fail the overall result: sha256:"
        ) && said.ends_with(
            " on fiat:spare: what listed its node is gone, and the climb from it is lost at side"
        ),
        "{said}"
    );
    assert_eq!(files_under(&project.store()), before);
}

#[test]
fn an_evaluation_that_cannot_run_under_the_version_replaced_refuses_the_acceptance() {
    // Arrange: the nodes are accepted. The proposed version declares
    // `cdr`, and `cell` is then made provisional until `cdr`, a phase the
    // version replaced does not declare.
    let mut project = founded();
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &with_cdr());
    project.write(&[until_cdr()]);
    let before = files_under(&project.store());

    // Act
    let refused = project
        .apply_on_part("carol", accept("current"), Replaced::Version(first))
        .expect_err("the evaluation cannot run");

    // Assert: the reason the evaluation gives, in one line.
    assert!(
        refused.to_string().ends_with(
            "does not pass: `cell` names until:cdr, which the `phases` of the policy does not \
             list"
        ),
        "{refused}"
    );
    assert_eq!(files_under(&project.store()), before);
}

#[test]
fn an_argument_that_does_not_load_refuses_the_acceptance_until_it_is_put_right() {
    // Arrange: the evaluation would pass. The reviewer is built on the
    // project as it loads, and the argument is broken before the decision
    // is applied.
    let mut project = founded();
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    let argument = project.argument();
    let store = project.store();
    let before = files_under(&store);
    // Each attempt reads through a storage of its own, as a front end
    // that is asked again reads the project again.
    let decide = |storage: &WorkingTree, at: &str| {
        let reviewer = inka_core::review::Reviewer {
            storage,
            records_dir: &store,
            approver: "carol",
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: Issuers::shipped(),
            device: None,
        };
        inka_core::recording::apply_on_part(
            &reviewer,
            accept("current"),
            Replaced::Version(first),
            at.parse().expect("a timestamp"),
        )
    };

    // Act
    let (one, other) = (
        WorkingTree::new(project.dir.path()),
        WorkingTree::new(project.dir.path()),
    );
    project.write(&["objective root {\n".to_owned()]);
    let refused = decide(&one, "2026-12-08T10:00:00Z").expect_err("the argument does not load");
    let after_the_refusal = files_under(&store);
    project.write(&[ARGUMENT.to_owned()]);
    let recorded = decide(&other, "2026-12-08T10:01:00Z");

    // Assert: refused as an evaluation that does not pass, with what the
    // loader says, and nothing written; recorded once the argument reads.
    let DecideError::Refused(Refusal::EvalNotClean { version, lines }) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(*version, first);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("the argument does not load: "),
        "{lines:?}"
    );
    assert_eq!(after_the_refusal, before);
    assert!(recorded.is_ok(), "{recorded:?}");
}

// ---------------------------------------------------- against the history

/// The files of one commit, each by the path the core forms for it.
type Files = BTreeMap<PathBuf, Vec<u8>>;

/// Everything `project` holds now, as a commit holds it.
fn commit(project: &Project) -> Files {
    files_under(project.dir.path())
}

/// An acceptance of the part `current` of the policy in the file by
/// `reviewer` that names the version `names`, written past the rules of
/// recording: by hand, or by a tool that does not evaluate.
fn accept_current_by_hand(project: &Project, reviewer: &str, names: inka_core::hash::ViewHash) {
    let policy = project.argument().policy_canonical.expect("a policy");
    let view_hash = (policy.parts.iter())
        .find(|part| part.name == "current")
        .expect("the part")
        .hash;
    let timestamp: Timestamp = "2026-12-07T23:00:00Z".parse().expect("a timestamp");
    let record = PartRecord::new(PartFields {
        part: Part::Current,
        view_hash,
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: reviewer.to_owned(),
        timestamp,
        phase: Some("pdr".to_owned()),
        until: None,
        policy_hash: Some(names.to_string()),
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    records::record_on_parts(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        (policy.version, &policy.text),
        &[record],
    )
    .expect("the record is written");
}

/// One commit as the history gives it.
#[derive(Clone, Default)]
struct Snapshot {
    files: Files,
    links: BTreeSet<PathBuf>,
}

impl Snapshot {
    fn of(files: &Files) -> Self {
        Self {
            files: files.clone(),
            links: BTreeSet::new(),
        }
    }

    /// The commit with a symbolic link where it has the file at `path`.
    fn and_linking(mut self, path: &Path) -> Self {
        self.files.remove(path).expect("the commit has the file");
        self.links.insert(path.to_owned());
        self
    }

    /// The commit without the file at `path`.
    fn and_without(mut self, path: &Path) -> Self {
        self.files.remove(path).expect("the commit has the file");
        self
    }

    /// The commit with `content` in the file at `path`.
    fn and_with(mut self, path: &Path, content: &str) -> Self {
        self.files.insert(path.to_owned(), content.into());
        self
    }
}

fn parent(id: &str, commit: &Snapshot) -> Parent {
    Parent {
        id: id.to_owned(),
        full_id: String::new(),
        files: commit.files.clone(),
        links: commit.links.clone(),
        submodules: BTreeSet::new(),
    }
}

/// What the check of `HEAD` finds of the commit `head`, whose parent is
/// `before`, named `bbbbbbb`: each finding as it is said, with whether it
/// says that the step was not checked.
fn one_step(project: &Project, head: &Snapshot, before: &Snapshot) -> Vec<(String, bool)> {
    let storage = InMemory::new();
    for (path, content) in &head.files {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: "ccccccc".to_owned(),
        full_id: String::new(),
        head: head.files.clone(),
        links: head.links.clone(),
        submodules: BTreeSet::new(),
        parents: vec![parent("bbbbbbb", before)],
    }));
    check(project.dir.path(), &storage, Issuers::shipped())
        .expect("the history is read")
        .iter()
        .map(|missing| {
            (
                said(project, &missing.to_string()),
                missing.what.is_not_checked(),
            )
        })
        .collect()
}

/// What `--since` finds of the commits `steps`, oldest first, each held
/// against the one before it, the first against `base`, named `aaaaaaa`.
fn over(project: &Project, base: &Snapshot, steps: &[(&str, &Snapshot)]) -> Vec<(String, What)> {
    let (last, held) = steps.last().expect("a step");
    let storage = InMemory::new();
    storage.set_history(Ok(Committed {
        id: (*last).to_owned(),
        head: held.files.clone(),
        links: held.links.clone(),
        ..Committed::default()
    }));
    let mut before = ("aaaaaaa", base);
    let mut range = Vec::new();
    for (id, held) in steps {
        range.push(Step {
            id: (*id).to_owned(),
            committed: Committed {
                id: (*id).to_owned(),
                full_id: String::new(),
                head: held.files.clone(),
                links: held.links.clone(),
                submodules: BTreeSet::new(),
                parents: vec![parent(before.0, before.1)],
            },
        });
        before = (id, held);
    }
    storage.set_range(Ok(Range {
        since: "aaaaaaa".to_owned(),
        head: (*last).to_owned(),
        steps: range,
    }));
    check_since(project.dir.path(), &storage, Issuers::shipped(), "base")
        .expect("the range is read")
        .removed
        .iter()
        .map(|removed| (said(project, &removed.to_string()), removed.what.clone()))
        .collect()
}

/// A finding with the paths from the project directory, written with `/`.
fn said(project: &Project, finding: &str) -> String {
    finding
        .replace(&format!("{}", project.dir.path().display()), "")
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned()
}

/// What is said of the acceptance in line `line` of the file of `carol`
/// that `commit` adds while its argument does not pass the evaluation.
fn not_clean(line: usize, commit: &str, summary: &str) -> String {
    format!(
        "records/carol.jsonl: line {line}, which {commit} adds, is an acceptance of the part \
         `current` of the policy under a version whose rule asks for a clean evaluation \
         (`eval-clean`), and the argument of {commit} does not pass the evaluation under that \
         version ({summary}): such an acceptance is recorded only while the evaluation passes"
    )
}

#[test]
fn a_commit_that_adds_such_an_acceptance_while_it_does_not_evaluate_clean_fails_its_step() {
    // Arrange: the first version is formal, and no node is accepted. A
    // commit advances the phase with an acceptance of the chief written by
    // hand; the next one changes nothing of the records.
    let project = founded();
    let first = project.policy_version();
    let base = Snapshot::of(&commit(&project));
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let added = Snapshot::of(&commit(&project));
    // The evaluation trusts the record: the version is formal.
    assert_eq!(project.evaluate().policy_not_formal, None);
    fs::write(project.dir.path().join("note.txt"), "a note\n").expect("the note writes");
    let after = Snapshot::of(&commit(&project));

    // Act
    let by_eval = one_step(&project, &added, &base);
    let later = one_step(&project, &after, &added);
    let since = over(&project, &base, &[("bbbbbbb", &added), ("ccccccc", &after)]);

    // Assert: the step that adds the acceptance fails, and no step after
    // it; the line is named with its file, its number and its commit.
    assert_eq!(by_eval, [(not_clean(1, "HEAD", "established 0/2"), false)]);
    assert_eq!(later, []);
    assert_eq!(
        since,
        [(
            not_clean(1, "commit bbbbbbb", "established 0/2"),
            What::NotClean {
                line: 1,
                summary: "established 0/2".to_owned()
            }
        )]
    );
}

#[test]
fn a_commit_that_evaluates_clean_passes_whoever_wrote_the_acceptance() {
    // Arrange: the nodes are accepted in the commit that advances the
    // phase, with an acceptance written by hand in one project and one
    // recorded by the tool in another.
    let mut by_hand = founded();
    let first = by_hand.policy_version();
    let base = Snapshot::of(&commit(&by_hand));
    by_hand.accept("alice", "cell");
    by_hand.accept("alice", "root");
    let mut recorded = by_hand.fork();
    write(&by_hand, &advanced(FIRST));
    accept_current_by_hand(&by_hand, "carol", first);
    let added = Snapshot::of(&commit(&by_hand));
    let recorded_base = Snapshot::of(&commit(&recorded));
    write(&recorded, &advanced(FIRST));
    recorded.accept_part("carol", "current", Replaced::Version(first));
    let recorded_added = Snapshot::of(&commit(&recorded));

    // Act
    let by_eval = one_step(&by_hand, &added, &base);
    let since = over(&by_hand, &base, &[("bbbbbbb", &added)]);
    let of_the_tool = one_step(&recorded, &recorded_added, &recorded_base);

    // Assert
    assert_eq!(by_eval, []);
    assert_eq!(since, []);
    assert_eq!(of_the_tool, []);
}

#[test]
fn a_commit_whose_argument_has_a_figure_is_evaluated_with_the_image_of_the_commit() {
    // Arrange: the argument refers to a figure whose image is outside
    // `argument/`. The nodes are accepted in the commit that advances the
    // phase, with an acceptance of the chief written by hand.
    let mut project = founded();
    let first = project.policy_version();
    fs::create_dir(project.dir.path().join("figures")).expect("the directory creates");
    let image = project.dir.path().join("figures/cell.svg");
    fs::write(
        &image,
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>",
    )
    .expect("the image writes");
    let argument = ARGUMENT.replace("    the cell\n", "    the cell of {@cell_figure}\n")
        + "\nfigure cell_figure {\n    ```\n    The cell.\n    ```\n    name: \"Figure 1\"\n    \
           file: \"figures/cell.svg\"\n}\n";
    assert_ne!(argument.matches("{@cell_figure}").count(), 0);
    project.write(&[argument]);
    let base = Snapshot::of(&commit(&project));
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let added = Snapshot::of(&commit(&project));
    let without = added.clone().and_without(&image);

    // Act
    let by_eval = one_step(&project, &added, &base);
    let since = over(&project, &base, &[("bbbbbbb", &added)]);
    let of_none = one_step(&project, &without, &base);

    // Assert: the commit evaluates clean with its image; without it, the
    // step is said not to be checked, for the file that is missing.
    assert_eq!(by_eval, []);
    assert_eq!(since, []);
    assert_eq!(
        of_none,
        [(
            "records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part \
             `current` of the policy under a version whose rule asks for a clean evaluation \
             (`eval-clean`), and HEAD cannot be evaluated (what it holds does not load as a \
             project: the file of the figure is missing: `figures/cell.svg`), so the acceptance \
             was not checked against the history"
                .to_owned(),
            true
        )]
    );
}

/// A reader of the history `inner` holds that notes what is asked of a
/// commit: the paths read whole, and the paths read within a limit, with
/// the limit.
struct Noting<'a> {
    inner: &'a InMemory,
    whole: std::cell::RefCell<Vec<PathBuf>>,
    within: std::cell::RefCell<Vec<(PathBuf, usize)>>,
}

impl inka_core::storage::ReadText for Noting<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        self.inner.list(dir)
    }

    fn committed(
        &self,
        project: &Path,
        paths: &[&Path],
    ) -> Result<Committed, inka_core::storage::Unread> {
        self.inner.committed(project, paths)
    }

    fn tree_at(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
    ) -> Result<inka_core::storage::Tree, inka_core::storage::Unread> {
        (self.whole.borrow_mut()).extend(paths.iter().map(|path| path.to_path_buf()));
        self.inner.tree_at(project, paths, commit)
    }

    fn tree_at_within(
        &self,
        project: &Path,
        paths: &[&Path],
        commit: &str,
        limit: usize,
    ) -> Result<inka_core::storage::Tree, inka_core::storage::Unread> {
        (self.within.borrow_mut()).extend(paths.iter().map(|path| (path.to_path_buf(), limit)));
        self.inner.tree_at_within(project, paths, commit, limit)
    }
}

#[test]
fn a_commit_whose_figure_is_too_large_is_not_checked_and_its_image_is_read_within_the_limit() {
    // Arrange: the image of the figure of the commit that adds the
    // acceptance is one byte larger than an image may be.
    let project = founded();
    let first = project.policy_version();
    let limit = inka_core::items::MAX_IMAGE_BYTES;
    fs::create_dir(project.dir.path().join("figures")).expect("the directory creates");
    // On the disk the image is one the project loads with, so that the
    // acceptance can be written; the commit holds the large one.
    let image = project.dir.path().join("figures/cell.png");
    fs::write(&image, b"\x89PNG\r\n\x1a\n").expect("the image writes");
    let argument = ARGUMENT.replace("    the cell\n", "    the cell of {@cell_figure}\n")
        + "\nfigure cell_figure {\n    ```\n    The cell.\n    ```\n    name: \"Figure 1\"\n    \
           file: \"figures/cell.png\"\n}\n";
    fs::write(project.dir.path().join("argument/a.inka"), &argument).expect("the argument writes");
    let base = Snapshot::of(&commit(&project));
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let added = Snapshot::of(&commit(&project)).and_with(&image, &"0".repeat(limit + 1));
    let storage = InMemory::new();
    for (path, content) in &added.files {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: "ccccccc".to_owned(),
        full_id: String::new(),
        head: added.files.clone(),
        links: added.links.clone(),
        submodules: BTreeSet::new(),
        parents: vec![parent("bbbbbbb", &base)],
    }));
    let reader = Noting {
        inner: &storage,
        whole: std::cell::RefCell::default(),
        within: std::cell::RefCell::default(),
    };

    // Act
    let found: Vec<(String, bool)> = check(project.dir.path(), &reader, Issuers::shipped())
        .expect("the history is read")
        .iter()
        .map(|missing| {
            (
                said(&project, &missing.to_string()),
                missing.what.is_not_checked(),
            )
        })
        .collect();

    // Assert: the step is said not to be checked, for the image that is
    // too large, as the project on the disk is refused for it.
    assert_eq!(
        found,
        [(
            "records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part \
             `current` of the policy under a version whose rule asks for a clean evaluation \
             (`eval-clean`), and HEAD cannot be evaluated (what it holds does not load as a \
             project: the file of the figure is larger than 5 MiB: `figures/cell.png`), so the \
             acceptance was not checked against the history"
                .to_owned(),
            true
        )]
    );
    // The image was asked for within the limit of an image, and never
    // whole: only the argument was.
    assert_eq!(
        *reader.within.borrow(),
        [(PathBuf::from("figures/cell.png"), limit)]
    );
    assert_eq!(*reader.whole.borrow(), [PathBuf::from("argument")]);
}

#[test]
fn a_commit_whose_figure_names_a_directory_is_not_checked_and_nothing_under_it_is_given() {
    // Arrange: in the commit that adds the acceptance, the path the figure
    // names is a directory, with a small file and one larger than an image
    // may be under it.
    let project = founded();
    let first = project.policy_version();
    let limit = inka_core::items::MAX_IMAGE_BYTES;
    fs::create_dir(project.dir.path().join("figures")).expect("the directory creates");
    let image = project.dir.path().join("figures/cell.png");
    fs::write(&image, b"\x89PNG\r\n\x1a\n").expect("the image writes");
    let argument = ARGUMENT.replace("    the cell\n", "    the cell of {@cell_figure}\n")
        + "\nfigure cell_figure {\n    ```\n    The cell.\n    ```\n    name: \"Figure 1\"\n    \
           file: \"figures/cell.png\"\n}\n";
    fs::write(project.dir.path().join("argument/a.inka"), &argument).expect("the argument writes");
    let base = Snapshot::of(&commit(&project));
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let added = Snapshot::of(&commit(&project))
        .and_without(&image)
        .and_with(&image.join("small.png"), "small")
        .and_with(&image.join("deeper/large.png"), &"0".repeat(limit + 1));
    let storage = InMemory::new();
    for (path, content) in &added.files {
        storage.put(path.clone(), content.clone());
    }
    storage.set_history(Ok(Committed {
        id: "ccccccc".to_owned(),
        full_id: String::new(),
        head: added.files.clone(),
        links: added.links.clone(),
        submodules: BTreeSet::new(),
        parents: vec![parent("bbbbbbb", &base)],
    }));
    let reader = Noting {
        inner: &storage,
        whole: std::cell::RefCell::default(),
        within: std::cell::RefCell::default(),
    };

    // Act
    let found: Vec<(String, bool)> = check(project.dir.path(), &reader, Issuers::shipped())
        .expect("the history is read")
        .iter()
        .map(|missing| {
            (
                said(&project, &missing.to_string()),
                missing.what.is_not_checked(),
            )
        })
        .collect();
    let read = inka_core::storage::ReadText::tree_at_within(
        &storage,
        project.dir.path(),
        &[Path::new("figures/cell.png")],
        "ccccccc",
        limit,
    )
    .expect("the commit is read");

    // Assert: the step is not checked, for a figure whose file is a
    // directory, as the project on the disk is refused for it.
    assert_eq!(
        found,
        [(
            "records/carol.jsonl: line 1, which HEAD adds, is an acceptance of the part \
             `current` of the policy under a version whose rule asks for a clean evaluation \
             (`eval-clean`), and HEAD cannot be evaluated (what it holds does not load as a \
             project: the file of the figure cannot be read: `figures/cell.png`: Is a \
             directory), so the acceptance was not checked against the history"
                .to_owned(),
            true
        )]
    );
    // The path was asked for as one file within the limit, and what the
    // reading gives of it is that it is a directory: no file under it, and
    // none named as too long.
    assert_eq!(
        *reader.within.borrow(),
        [(PathBuf::from("figures/cell.png"), limit)]
    );
    assert_eq!(*reader.whole.borrow(), [PathBuf::from("argument")]);
    assert_eq!(read.directories.iter().collect::<Vec<_>>(), [&image]);
    assert!(read.files.is_empty() && read.too_long.is_empty());
}

#[test]
fn a_commit_whose_argument_cannot_be_read_is_reported_as_not_checked() {
    // Arrange: the commit that adds the acceptance holds its argument file
    // as a symbolic link; another holds no argument at all.
    let mut project = founded();
    let first = project.policy_version();
    let base = Snapshot::of(&commit(&project));
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let argument = project.dir.path().join("argument/a.inka");
    let whole = Snapshot::of(&commit(&project));
    let linked = whole.clone().and_linking(&argument);
    let without = whole.clone().and_without(&argument);

    // Act
    let of_the_link = one_step(&project, &linked, &base);
    let of_none = one_step(&project, &without, &base);
    let since = over(&project, &base, &[("bbbbbbb", &linked)]);

    // Assert: said of the line, as a step that was not checked, and never
    // passed over: the working tree, which holds the argument, is not read
    // in the place of the commit.
    let not_checked = |commit: &str, why: &str| {
        format!(
            "records/carol.jsonl: line 1, which {commit} adds, is an acceptance of the part \
             `current` of the policy under a version whose rule asks for a clean evaluation \
             (`eval-clean`), and {commit} cannot be evaluated ({why}), so the acceptance was \
             not checked against the history"
        )
    };
    let link = "it holds a symbolic link or a submodule at `argument/a.inka`, which is not read \
                from a commit";
    assert_eq!(of_the_link, [(not_checked("HEAD", link), true)]);
    assert_eq!(
        of_none,
        [(
            not_checked(
                "HEAD",
                "what it holds does not load as a project: argument directory not found: \
                 /argument"
            ),
            true
        )]
    );
    assert_eq!(
        since
            .iter()
            .map(|(said, _)| said.as_str())
            .collect::<Vec<_>>(),
        [not_checked("commit bbbbbbb", link)]
    );
}

#[test]
fn an_acceptance_of_current_under_a_version_that_does_not_ask_is_not_evaluated() {
    // Arrange: the version replaced has no rule that asks `eval-clean`,
    // and the commit holds its argument as a symbolic link: it is not read.
    let plain = FIRST.replace("eval-clean and role(chief)", "role(chief)");
    let project = founded_with(&plain);
    let first = project.policy_version();
    let base = Snapshot::of(&commit(&project));
    write(&project, &advanced(&plain));
    accept_current_by_hand(&project, "carol", first);
    let added =
        Snapshot::of(&commit(&project)).and_linking(&project.dir.path().join("argument/a.inka"));

    // Act
    let by_eval = one_step(&project, &added, &base);

    // Assert
    assert_eq!(by_eval, []);
}

#[test]
fn an_acceptance_a_parent_holds_written_again_is_not_evaluated_again() {
    // Arrange: someone who is not the chief accepts the new `current`
    // while the evaluation passes, in a commit: the proposed version is
    // not formal yet, so the version it replaces has not been replaced.
    // The next commit edits the argument, which no longer evaluates clean,
    // and writes the same acceptance again on a line of its own; the one
    // after adds an acceptance of another reviewer by hand.
    let mut project = founded();
    let first = project.policy_version();
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    project.accept_part("mallory", "current", Replaced::Version(first));
    let advanced_on = Snapshot::of(&commit(&project));
    project.write(&[ARGUMENT.replace("the cell", "another cell")]);
    let file = project.store().join("mallory.jsonl");
    let lines = fs::read_to_string(&file).expect("the records of mallory");
    let again = lines.lines().last().expect("the acceptance");
    fs::write(&file, format!("{lines}{again}\n")).expect("the line is written again");
    let written_again = Snapshot::of(&commit(&project));
    accept_current_by_hand(&project, "dave", first);
    let with_a_new_one = Snapshot::of(&commit(&project));

    // Act
    let of_the_copy = one_step(&project, &written_again, &advanced_on);
    let of_both = one_step(&project, &with_a_new_one, &advanced_on);
    let since = over(&project, &advanced_on, &[("bbbbbbb", &with_a_new_one)]);

    // Assert: the record an earlier commit added was checked there; the
    // acceptance no parent has is evaluated, and fails.
    let new_one =
        |commit: &str| not_clean(1, commit, "established 0/2").replace("carol.jsonl", "dave.jsonl");
    assert_eq!(of_the_copy, []);
    assert_eq!(of_both, [(new_one("HEAD"), false)]);
    assert_eq!(
        since
            .iter()
            .map(|(said, _)| said.as_str())
            .collect::<Vec<_>>(),
        [new_one("commit bbbbbbb")]
    );
}

#[test]
fn a_commit_that_names_another_version_of_inka_is_evaluated_all_the_same() {
    // Arrange: the commit that adds the acceptance names, in its manifest,
    // a version of inka other than the one that runs, as a commit made
    // before the project raised the version it names. In one history its
    // argument is accepted, in the other it is not.
    let pinned = "[project]\nname = \"t\"\ninka-version = \"0.0.1\"\n\n[values]\nfiles = []\n\n\
                  [policy]\nfile = \"project.inkapolicy\"\n";
    let mut project = founded();
    let manifest = project.dir.path().join("inka.toml");
    let first = project.policy_version();
    let base = Snapshot::of(&commit(&project));
    let failing = project.fork();
    write(&failing, &advanced(FIRST));
    accept_current_by_hand(&failing, "carol", first);
    let failing_added = Snapshot::of(&commit_as_in(&failing, &project)).and_with(&manifest, pinned);
    project.accept("alice", "cell");
    project.accept("alice", "root");
    write(&project, &advanced(FIRST));
    accept_current_by_hand(&project, "carol", first);
    let added = Snapshot::of(&commit(&project)).and_with(&manifest, pinned);

    // Act
    let of_the_failing = one_step(&project, &failing_added, &base);
    let of_the_clean = one_step(&project, &added, &base);
    let since = over(&project, &base, &[("bbbbbbb", &failing_added)]);

    // Assert: the commit is evaluated by the inka that runs, and is not
    // reported as one that was not checked.
    assert_eq!(
        of_the_failing,
        [(not_clean(1, "HEAD", "established 0/2"), false)]
    );
    assert_eq!(of_the_clean, []);
    assert_eq!(
        since
            .iter()
            .map(|(said, _)| said.as_str())
            .collect::<Vec<_>>(),
        [not_clean(1, "commit bbbbbbb", "established 0/2")]
    );
}

/// What `branch` holds now, as a commit of the repository of `project`:
/// by the paths of `project`.
fn commit_as_in(branch: &Project, project: &Project) -> Files {
    commit(branch)
        .into_iter()
        .map(|(path, content)| {
            let below = path.strip_prefix(branch.dir.path()).expect("in the branch");
            (project.dir.path().join(below), content)
        })
        .collect()
}

#[test]
fn a_commit_whose_evaluation_does_not_pass_for_a_hold_or_cannot_run_fails_its_step() {
    // Arrange: one history in which every node is established and a hold
    // fails the overall result, and one in which a node names an `until:`
    // phase the version replaced does not declare. Each advances the phase
    // with an acceptance written by hand.
    let held = with_a_hold_that_fails();
    let first = held.policy_version();
    let held_base = Snapshot::of(&commit(&held));
    write(&held, &advanced(FIRST));
    accept_current_by_hand(&held, "carol", first);
    let held_added = Snapshot::of(&commit(&held));

    let mut provisional = founded();
    provisional.accept("alice", "cell");
    provisional.accept("alice", "root");
    let provisional_base = Snapshot::of(&commit(&provisional));
    write(&provisional, &with_cdr());
    provisional.write(&[until_cdr()]);
    accept_current_by_hand(&provisional, "carol", first);
    let provisional_added = Snapshot::of(&commit(&provisional));

    // Act
    let of_the_hold = one_step(&held, &held_added, &held_base);
    let of_the_phase = one_step(&provisional, &provisional_added, &provisional_base);

    // Assert: each fails, and says in a few words why the evaluation does
    // not pass.
    assert_eq!(
        of_the_hold,
        [(
            not_clean(
                1,
                "HEAD",
                "established 2/2; 1 hold fails the overall result"
            ),
            false
        )]
    );
    assert_eq!(
        of_the_phase,
        [(
            not_clean(
                1,
                "HEAD",
                "`cell` names until:cdr, which the `phases` of the policy does not list"
            ),
            false
        )]
    );
}

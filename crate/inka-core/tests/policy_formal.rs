//! Which versions of the policy are formal
//! (`docs/en/design/policy-language.md` → Reviewing the policy): a version
//! becomes formal by the acceptances of its changed parts, under the rules
//! and with the roles of the version it replaces; the roles of a reviewer
//! are read from the version their record names; and while the policy in
//! the file is not formal, the evaluation says so and the argument is not
//! established.

use std::fs;

use inka_core::eval::{BlameReason, Evaluation};
use inka_core::policy::formal::{
    MissingPart, NotFormal, PartHold, Replacing, missing_part, not_formal_lines,
};
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::record::v3::{NodeFields, Part, PartFields, PartRecord};
use inka_core::recording::{PartOperation, Replaced};
use inka_core::records;
use inka_core::review::{DecideError, Operation};
use inka_core::storage::WorkingTree;

mod common;
use common::format2::{Project, good, reasons};

/// `root` rests on `cell`, a `#power` node.
const ARGUMENT: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
}

fiat cell #power {
    ```
    the cell
    ```
}
";

/// The policy most tests start from: `carol` is the chief, who accepts
/// every part of the policy, and `alice` the lead, who accepts the fiats.
const FIRST: &str = "\
role chief { carol }
role lead { alice }
phases { draft, pdr }
current draft

accept policy {
    require: role(chief)
}

accept fiat * {
    require: role(lead)
}
";

/// A project of format 3 with `ARGUMENT` and the policy `policy`, which no
/// one has accepted.
fn project(policy: &str) -> Project {
    let project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, policy);
    project
}

/// A project whose policy `policy` is formal as a first version, each of
/// its parts accepted by `founder`.
fn founded(policy: &str) -> Project {
    let mut project = project(policy);
    project.found_policy("founder");
    assert_eq!(project.evaluate().policy_not_formal, None);
    project
}

/// Writes the policy file of `project`.
fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
}

/// The hash of the version of the policy in the file.
fn version(project: &Project) -> String {
    let policy = project.argument().policy_canonical.expect("a policy");
    policy.version.to_string()
}

/// What the policy in the file lacks, which is not formal.
fn not_formal(project: &Project) -> NotFormal {
    project
        .evaluate()
        .policy_not_formal
        .expect("the policy in the file is not formal")
}

/// Whether the policy in the file is formal.
fn is_formal(project: &Project) -> bool {
    project.evaluate().policy_not_formal.is_none()
}

/// The parts whose acceptances are missing for the policy in the file to
/// replace the one version it could, each with the rules not met.
fn missing(project: &Project) -> Vec<(String, Vec<String>)> {
    let not_formal = not_formal(project);
    let [replacing] = not_formal.replacing.as_slice() else {
        panic!("one version to replace: {not_formal:?}");
    };
    replacing
        .missing
        .iter()
        .map(|part| (part.part.clone(), part.rules.clone()))
        .collect()
}

/// A part with no acceptance, and no rule on it.
fn unaccepted(part: &str) -> (String, Vec<String>) {
    (part.to_owned(), Vec::new())
}

/// A part whose acceptances do not meet the rule `rule`.
fn unmet(part: &str, rule: &str) -> (String, Vec<String>) {
    (part.to_owned(), vec![rule.to_owned()])
}

/// The rules of the policy the acceptances of the node `id` do not meet.
fn rules_not_met(evaluation: &Evaluation, id: &str) -> Vec<String> {
    reasons(evaluation, id)
        .into_iter()
        .filter_map(|reason| match reason {
            BlameReason::RuleNotMet { rule } => Some(rule),
            _ => None,
        })
        .collect()
}

#[test]
fn a_first_version_is_formal_once_anyone_has_accepted_each_of_its_parts_under_no_policy() {
    // Arrange: a policy that asks the chief for every part, and no record.
    let mut project = project(FIRST);
    let parts = [
        "role:chief",
        "role:lead",
        "phases",
        "current",
        "rule:accept fiat *",
        "rule:accept policy",
        "list",
    ];

    // Act: someone who is not the chief accepts each part, one after the
    // other.
    let before = not_formal(&project);
    let mut left = Vec::new();
    for part in parts {
        left.push(missing(&project).len());
        let record = project.accept_part("erin", part);
        assert_eq!(record.policy_hash(), None, "{part}");
    }

    // Assert: it replaces no version, so `any(1)` is asked of each part,
    // whatever its own rules say; and it is formal with the last one only.
    assert_eq!(
        before,
        NotFormal {
            version: version(&project),
            replacing: vec![Replacing {
                replaces: None,
                missing: parts
                    .iter()
                    .map(|part| MissingPart {
                        part: (*part).to_owned(),
                        rules: Vec::new(),
                    })
                    .collect(),
            }],
            holds: Vec::new(),
        }
    );
    assert_eq!(left, [7, 6, 5, 4, 3, 2, 1]);
    assert!(is_formal(&project));
}

#[test]
fn accepting_the_changed_parts_only_makes_a_new_version_formal() {
    // Arrange: a formal version, and one that changes the role `lead`.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));

    // Act
    let before = not_formal(&project);
    let record = project.accept_part("carol", "role:lead");

    // Assert: the one changed part is asked for, to replace the formal
    // version, under its rule on the policy; the chief's acceptance, which
    // names that version, is enough.
    assert_eq!(
        before.replacing,
        [Replacing {
            replaces: Some(first.clone()),
            missing: vec![MissingPart {
                part: "role:lead".to_owned(),
                rules: vec!["accept policy".to_owned()],
            }],
        }]
    );
    assert_eq!(record.policy_hash(), Some(first.as_str()));
    assert!(is_formal(&project));
}

#[test]
fn acceptances_that_do_not_meet_the_rules_of_the_replaced_version_do_not_make_one_formal() {
    // Arrange: the new version makes `mallory` a chief.
    let mut project = founded(FIRST);
    write(&project, &FIRST.replace("{ carol }", "{ carol, mallory }"));

    // Act: mallory, a chief in the new version alone, accepts the change;
    // then the chief of the replaced version does.
    project.accept_part("mallory", "role:chief");
    let by_the_new_chief = missing(&project);
    project.accept_part("carol", "role:chief");

    // Assert: the roles are those of the replaced version, so a version
    // cannot loosen the terms on which it becomes formal.
    assert_eq!(by_the_new_chief, [unmet("role:chief", "accept policy")]);
    assert!(is_formal(&project));
}

#[test]
fn a_version_whose_list_changed_is_not_formal_until_the_list_is_accepted() {
    // Arrange: a rule is added, which is a new part and changes the list.
    let mut project = founded(FIRST);
    write(
        &project,
        &format!("{FIRST}\naccept objective * {{\n    require: any(1)\n}}\n"),
    );

    // Act
    let added = missing(&project);
    project.accept_part("carol", "rule:accept objective *");
    let without_the_list = missing(&project);
    project.accept_part("carol", "list");
    let with_the_list = is_formal(&project);

    // And a rule is removed, which changes the list alone: loosening the
    // policy cannot go unseen.
    write(&project, FIRST);
    let removed_is_formal = is_formal(&project);
    write(
        &project,
        &FIRST.replace("accept fiat * {\n    require: role(lead)\n}\n", ""),
    );
    let removed = missing(&project);

    // Assert
    assert_eq!(
        added,
        [
            unmet("rule:accept objective *", "accept policy"),
            unmet("list", "accept policy")
        ]
    );
    assert_eq!(without_the_list, [unmet("list", "accept policy")]);
    assert!(with_the_list);
    // The first version is formal already, and stays so when the file
    // holds it again.
    assert!(removed_is_formal);
    assert_eq!(removed, [unmet("list", "accept policy")]);
}

#[test]
fn phases_and_current_are_accepted_as_separate_parts() {
    // Arrange: the chief accepts `current`, and the board `phases`.
    let policy = "\
role chief { carol }
role board { dave }
phases { draft, pdr }
current draft

accept policy current {
    require: role(chief)
}

accept policy phases {
    require: role(board)
}
";
    let mut project = founded(policy);

    // Act: the phase advances, which changes `current` alone.
    let advanced = policy.replace("current draft", "current pdr");
    write(&project, &advanced);
    let to_advance = missing(&project);
    project.accept_part("carol", "current");
    let advanced_is_formal = is_formal(&project);

    // Then a phase is added, which changes `phases` alone: the chief's
    // acceptance is not asked for and does not count, the board's does.
    write(
        &project,
        &advanced.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    let to_add = missing(&project);
    project.accept_part("carol", "phases");
    let by_the_chief = missing(&project);
    project.accept_part("dave", "phases");

    // Assert
    assert_eq!(to_advance, [unmet("current", "accept policy current")]);
    assert!(advanced_is_formal);
    assert_eq!(to_add, [unmet("phases", "accept policy phases")]);
    assert_eq!(by_the_chief, [unmet("phases", "accept policy phases")]);
    assert!(is_formal(&project));
}

#[test]
fn a_rule_on_the_policy_asks_for_the_parts_it_selects_and_any_one_accepts_the_others() {
    // Arrange: only the roles are the chief's to accept.
    let policy = "\
role chief { carol }
phases { draft, pdr }
current draft

accept policy role * {
    require: role(chief)
}
";
    let mut project = founded(policy);
    write(
        &project,
        &policy
            .replace("{ carol }", "{ carol, dave }")
            .replace("current draft", "current pdr"),
    );

    // Act: someone who holds no role accepts both changed parts.
    let before = missing(&project);
    project.accept_part("erin", "role:chief");
    project.accept_part("erin", "current");
    let by_anyone = missing(&project);
    project.accept_part("carol", "role:chief");

    // Assert: with no rule on a part, `any(1)` applies to it.
    assert_eq!(
        before,
        [
            unmet("role:chief", "accept policy role *"),
            unaccepted("current")
        ]
    );
    assert_eq!(by_anyone, [unmet("role:chief", "accept policy role *")]);
    assert!(is_formal(&project));
}

#[test]
fn an_acceptance_that_names_another_version_does_not_count_to_replace_this_one() {
    // Arrange: a policy with no rule on itself. The lead is changed, and
    // that version is formal; then the lead is put back, with the phase
    // advanced.
    let policy = "role lead { alice }\nphases { draft, pdr }\ncurrent draft\n";
    let mut project = founded(policy);
    write(&project, &policy.replace("{ alice }", "{ bob }"));
    project.accept_part("erin", "role:lead");
    let replaced = version(&project);
    write(&project, &policy.replace("current draft", "current pdr"));

    // Act
    let not_formal = not_formal(&project);

    // Assert: the role reads as the first version had it, where the
    // founder accepted it under no policy. To replace the formal version
    // nothing has replaced, it is a changed part, and that acceptance does
    // not name the version.
    assert_eq!(
        not_formal.replacing[0],
        Replacing {
            replaces: Some(replaced),
            missing: vec![
                MissingPart {
                    part: "role:lead".to_owned(),
                    rules: Vec::new(),
                },
                MissingPart {
                    part: "current".to_owned(),
                    rules: Vec::new(),
                },
            ],
        }
    );
}

#[test]
fn an_acceptance_by_someone_who_has_left_a_role_still_counts_for_it() {
    // Arrange: alice, the lead, accepts `cell`; then the policy makes bob
    // the lead in her place, and that version is formal.
    let mut project = founded(FIRST);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead");

    // Act
    let evaluation = project.evaluate();

    // Assert: her record names the version in which she was the lead.
    assert!(evaluation.is_clean(), "{evaluation:?}");
    assert_eq!(good(&evaluation), ["cell", "root"]);
}

#[test]
fn an_acceptance_given_before_joining_a_role_does_not_count_for_it() {
    // Arrange: bob accepts `cell` while alice is the lead; then the policy
    // makes bob the lead, and that version is formal.
    let mut project = founded(FIRST);
    project.accept("bob", "cell");
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead");

    // Act: the acceptance from before, and then one given as the lead.
    let before_joining = project.evaluate();
    project
        .apply(
            "bob",
            inka_core::review::Operation::Accept {
                target: "cell".to_owned(),
                comment: Some("as the lead".to_owned()),
            },
        )
        .expect("a further acceptance that says why is recorded");
    let as_the_lead = project.evaluate();

    // Assert
    assert_eq!(before_joining.policy_not_formal, None);
    assert_eq!(rules_not_met(&before_joining, "cell"), ["accept fiat *"]);
    assert_eq!(rules_not_met(&as_the_lead, "cell"), Vec::<String>::new());
    assert!(good(&as_the_lead).contains(&"cell"));
}

#[test]
fn while_the_policy_is_not_formal_eval_computes_with_it_and_the_argument_is_not_established() {
    // Arrange: every node is accepted, by the lead where the policy asks
    // for one; then the policy in the file drops the rule that does.
    let mut project = founded(FIRST);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    let formal = project.evaluate();
    let edited = FIRST.replace("require: role(lead)", "require: role(chief)");
    write(&project, &edited);

    // Act
    let not_accepted = project.evaluate();

    // Assert: the verdicts are those of the policy in the file, which asks
    // the chief for `cell`; the policy is reported, with the part that
    // lacks acceptances, and the argument is not established for it alone
    // once the nodes are — as when the file asks again for what is given.
    assert!(formal.is_clean());
    assert_eq!(rules_not_met(&not_accepted, "cell"), ["accept fiat *"]);
    assert_eq!(
        missing(&project),
        [unmet("rule:accept fiat *", "accept policy")]
    );
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let nodes_established = project.evaluate();
    assert_eq!(good(&nodes_established), ["cell", "root"]);
    assert_eq!(nodes_established.established_count(), 2);
    assert!(nodes_established.policy_not_formal.is_some());
    assert!(!nodes_established.is_clean());
}

#[test]
fn the_page_carries_what_the_evaluation_says_of_a_policy_that_is_not_formal() {
    // Arrange
    let mut project = founded(FIRST);
    let page_of = |project: &Project| match inka_core::wire::page(
        project.dir.path(),
        None,
        inka_core::identity::Issuers::shipped(),
    ) {
        inka_core::wire::Page::Argument(snapshot) => snapshot,
        inka_core::wire::Page::Rejected(rejection) => panic!("the page reads: {rejection:?}"),
    };

    // Act
    let formal = page_of(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let edited = page_of(&project);
    project.accept_part("carol", "role:lead");
    let accepted = page_of(&project);

    // Assert
    assert_eq!(formal.policy_not_formal, None);
    assert_eq!(edited.policy_not_formal, as_a_front_end_reads_it(&edited));
    assert_eq!(
        edited
            .policy_not_formal
            .as_ref()
            .map(|not_formal| not_formal.replacing[0].missing.len()),
        Some(1)
    );
    assert_eq!(accepted.policy_not_formal, None);
}

/// What the page `snapshot` says of the policy, read back through JSON as
/// a front end reads it.
fn as_a_front_end_reads_it(snapshot: &inka_core::wire::Snapshot) -> Option<NotFormal> {
    let json = serde_json::to_value(snapshot).expect("the page serializes");
    serde_json::from_value(json["policy_not_formal"].clone()).expect("the report reads back")
}

#[test]
fn records_written_while_a_version_is_not_formal_hold_its_roles_once_it_is() {
    // Arrange: the policy in the file makes bob the lead, and is not
    // accepted yet.
    let mut project = founded(FIRST);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    let edited = version(&project);

    // Act: bob accepts `cell` meanwhile; then the version becomes formal.
    let record = project.accept("bob", "cell");
    let meanwhile = project.evaluate();
    project.accept_part("carol", "role:lead");
    let once_formal = project.evaluate();

    // Assert: the record names the version in the file, which gives no
    // role until it is formal.
    assert_eq!(record.policy_hash(), Some(edited.as_str()));
    assert_eq!(rules_not_met(&meanwhile, "cell"), ["accept fiat *"]);
    assert_eq!(once_formal.policy_not_formal, None);
    assert!(good(&once_formal).contains(&"cell"));
}

#[test]
fn a_record_that_names_a_version_that_never_became_formal_holds_no_role() {
    // Arrange: bob accepts `cell` under a version that makes him the lead
    // and that no one accepts; the policy then moves on to another version
    // that makes him the lead, which becomes formal.
    let mut project = founded(FIRST);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept("bob", "cell");
    write(&project, &FIRST.replace("{ alice }", "{ bob, dave }"));
    project.accept_part("carol", "role:lead");

    // Act
    let evaluation = project.evaluate();

    // Assert: he is the lead in the formal version, and his record names
    // the other one.
    assert_eq!(evaluation.policy_not_formal, None);
    assert_eq!(rules_not_met(&evaluation, "cell"), ["accept fiat *"]);
}

#[test]
fn two_versions_that_replace_the_same_one_on_two_branches_are_both_formal() {
    // Arrange: two branches from one formal version; each changes the
    // policy in its own way and has the change accepted.
    let mut main = founded(FIRST);
    let base = version(&main);
    let mut branch = main.fork();
    let on_main = FIRST.replace("{ alice }", "{ alice, bob }");
    let on_the_branch = FIRST.replace("current draft", "current pdr");
    write(&main, &on_main);
    let main_record = main.accept_part("carol", "role:lead");
    write(&branch, &on_the_branch);
    let branch_record = branch.accept_part("carol", "current");

    // Act: the branch is merged, its records and its stored version with
    // it.
    main.merge(&branch);
    let with_main = is_formal(&main);
    write(&main, &on_the_branch);
    let with_the_branch = is_formal(&main);
    write(&main, FIRST);
    let with_the_base = is_formal(&main);
    write(&main, &on_main.replace("current draft", "current pdr"));
    let with_both_changes = is_formal(&main);

    // Assert: both name the version they replace, and neither is before
    // the other; the version they replaced stays formal.
    assert_eq!(main_record.policy_hash(), Some(base.as_str()));
    assert_eq!(branch_record.policy_hash(), Some(base.as_str()));
    assert!(with_main && with_the_branch && with_the_base);
    // The two changes together replace that version as well: each changed
    // part has its acceptances, which name it.
    assert!(with_both_changes);
}

#[test]
fn a_record_on_a_part_names_the_version_replaced_or_the_formal_version_itself() {
    // Arrange: three versions, each formal in its turn.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let to_the_second = project.accept_part("carol", "role:lead");
    let second = version(&project);

    // Act: a third version, and then the second in the file again, which
    // is formal already.
    write(
        &project,
        &FIRST.replace("{ alice }", "{ alice, bob, dave }"),
    );
    let to_the_third = project.accept_part("carol", "role:lead");
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let on_the_second_again = project
        .apply_on_part(
            "erin",
            PartOperation::Abstain {
                part: "role:lead".to_owned(),
                comment: None,
            },
            Replaced::AsRecorded,
        )
        .expect("the abstain is recorded");

    // Assert: the caller names no version; the records say which one is
    // replaced, and a record on a part of a version that is formal already
    // names that version itself.
    assert_eq!(to_the_second.policy_hash(), Some(first.as_str()));
    assert_eq!(to_the_third.policy_hash(), Some(second.as_str()));
    assert_eq!(on_the_second_again.policy_hash(), Some(second.as_str()));
}

#[test]
fn a_restart_becomes_formal_and_records_that_name_earlier_versions_keep_their_roles() {
    // Arrange: alice, the lead, accepted `cell`. The chief, whom every
    // change of the policy asks for, has left; the policy in the file
    // names a new chief and a new lead.
    let mut project = founded(FIRST);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ bob }"),
    );
    let accept_again = |project: &mut Project, part: &str| {
        project
            .apply_on_part(
                "dave",
                PartOperation::Accept {
                    part: part.to_owned(),
                    comment: None,
                },
                Replaced::Restart,
            )
            .expect("the acceptance of a restart is recorded")
    };

    // Act: the changed parts are accepted again under no policy.
    let stuck = missing(&project);
    let first = accept_again(&mut project, "role:chief");
    let half_way = not_formal(&project);
    accept_again(&mut project, "role:lead");
    let evaluation = project.evaluate();

    // Assert: no one can meet the rule of the replaced version; under no
    // policy `any(1)` applies, and the acceptances under no policy of the
    // parts whose text is unchanged, given for the first version, count
    // for the restart as well.
    assert_eq!(
        stuck,
        [
            unmet("role:chief", "accept policy"),
            unmet("role:lead", "accept policy")
        ]
    );
    assert_eq!(first.policy_hash(), None);
    assert_eq!(
        half_way.replacing.last(),
        Some(&Replacing {
            replaces: None,
            missing: vec![MissingPart {
                part: "role:lead".to_owned(),
                rules: Vec::new(),
            }],
        })
    );
    assert_eq!(evaluation.policy_not_formal, None);
    // Alice's record names the first version, in which she was the lead.
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

/// Holds the part `part` of the policy in the file for `reviewer`.
fn hold_part(project: &mut Project, reviewer: &str, part: &str) -> PartRecord {
    project
        .apply_on_part(
            reviewer,
            PartOperation::Hold {
                part: part.to_owned(),
                comment: Some("not yet".to_owned()),
            },
            Replaced::AsRecorded,
        )
        .expect("the hold is recorded")
}

/// Releases the hold on a part `hold` for `reviewer`.
fn release_part(project: &mut Project, reviewer: &str, hold: &PartRecord) {
    project
        .apply_on_part(
            reviewer,
            PartOperation::Release {
                hold: hold.id(),
                comment: Some("settled since".to_owned()),
            },
            Replaced::AsRecorded,
        )
        .expect("the release is recorded");
}

#[test]
fn an_acceptance_taken_back_by_an_abstain_no_longer_counts_for_the_part() {
    // Arrange: two parts change, and the chief accepts the first.
    let mut project = founded(FIRST);
    write(
        &project,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("current draft", "current pdr"),
    );
    project.accept_part("carol", "role:lead");
    let accepted = missing(&project);

    // Act: and then states no judgement on it, before the version is
    // formal; the other part is accepted.
    project
        .apply_on_part(
            "carol",
            PartOperation::Abstain {
                part: "role:lead".to_owned(),
                comment: Some("read again, and not sure".to_owned()),
            },
            Replaced::AsRecorded,
        )
        .expect("the abstain is recorded");
    project.accept_part("carol", "current");

    // Assert: a reviewer's last judgement on a part is the one that counts.
    assert_eq!(accepted, [unmet("current", "accept policy")]);
    assert_eq!(missing(&project), [unmet("role:lead", "accept policy")]);
}

#[test]
fn a_judgement_that_names_another_version_does_not_take_back_an_acceptance_that_names_this_one() {
    // Arrange: the chief accepts the changed part, and the version is
    // formal.
    let mut project = founded(FIRST);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let accept = project.accept_part("carol", "role:lead");
    let formal = version(&project);

    // Act: the chief abstains on the same part afterwards, which names the
    // version in the file, formal by then.
    let abstain = project
        .apply_on_part(
            "carol",
            PartOperation::Abstain {
                part: "role:lead".to_owned(),
                comment: Some("read again, and not sure".to_owned()),
            },
            Replaced::AsRecorded,
        )
        .expect("the abstain is recorded");

    // Assert: a version that is formal is not unmade by a later judgement.
    assert_ne!(accept.policy_hash(), abstain.policy_hash());
    assert_eq!(abstain.policy_hash(), Some(formal.as_str()));
    assert!(is_formal(&project));
}

#[test]
fn a_hold_on_a_part_keeps_the_version_from_being_formal_until_any_one_release() {
    // Arrange: the changed part is held while the version is not formal,
    // and then accepted by the chief.
    let mut project = founded(FIRST);
    let replaced = version(&project);
    write(&project, &FIRST.replace("current draft", "current pdr"));
    let hold = hold_part(&mut project, "erin", "current");
    project.accept_part("carol", "current");

    // Act
    let stopped = not_formal(&project);
    release_part(&mut project, "frank", &hold);

    // Assert: the hold names the version being replaced, which does not
    // have the part as it reads now. No acceptance is missing, and the
    // hold is reported; `hold` and `release` rules select nodes, so
    // anyone's release ends it.
    assert_eq!(hold.policy_hash(), Some(replaced.as_str()));
    assert_eq!(stopped.replacing.len(), 1);
    assert_eq!(stopped.replacing[0].missing, []);
    let [reported] = stopped.holds.as_slice() else {
        panic!("one hold in force: {stopped:?}");
    };
    assert_eq!(
        (reported.id.as_str(), reported.part.as_str()),
        (hold.id().to_string().as_str(), "current")
    );
    assert_eq!(reported.by.reviewer, "erin");
    assert_eq!(reported.comment, "not yet");
    assert!(is_formal(&project));
}

#[test]
fn a_version_that_is_formal_already_stays_formal_under_a_hold_which_eval_reports() {
    // Arrange: every node is accepted under a formal version.
    let mut project = founded(FIRST);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    let formal = version(&project);

    // Act: a part of that version is held.
    let hold = hold_part(&mut project, "erin", "role:lead");
    let evaluation = project.evaluate();

    // Assert: the hold names the version, which was formal when it was
    // written; the version stays formal and the argument established, and
    // the hold is reported.
    assert_eq!(hold.policy_hash(), Some(formal.as_str()));
    assert_eq!(evaluation.policy_not_formal, None);
    assert!(evaluation.is_clean(), "{evaluation:?}");
    let on_parts: Vec<&str> = evaluation
        .policy_holds
        .iter()
        .map(|hold| hold.part.as_str())
        .collect();
    assert_eq!(on_parts, ["role:lead"]);
    assert_eq!(
        inka_core::policy::formal::formal_holds_lines(&evaluation.policy_holds),
        [
            "the policy stays formal, with parts on hold:",
            "  role:lead: on hold by ? erin in inka review: not yet"
        ]
    );
}

#[test]
fn a_hold_keeps_every_other_version_that_has_the_part_from_being_formal() {
    // Arrange: a part of the formal version is held, in two projects.
    let mut keeping = founded(FIRST);
    let hold = hold_part(&mut keeping, "erin", "role:lead");
    let mut changing = founded(FIRST);
    hold_part(&mut changing, "erin", "role:lead");

    // Act: a version that keeps the held part and changes another, with
    // the change accepted, until the hold is released; and one that
    // changes the held part itself.
    write(&keeping, &FIRST.replace("current draft", "current pdr"));
    keeping.accept_part("carol", "current");
    let stopped = not_formal(&keeping);
    release_part(&mut keeping, "frank", &hold);
    write(&changing, &FIRST.replace("{ alice }", "{ alice, bob }"));
    changing.accept_part("carol", "role:lead");

    // Assert: whether the part changed or not, a version that has it as it
    // is held is stopped, with nothing missing; a hold is on a part with
    // the hash it had, so the version that changes it is not.
    assert_eq!(stopped.replacing[0].missing, []);
    assert_eq!(stopped.holds.len(), 1);
    assert!(is_formal(&keeping));
    assert!(is_formal(&changing));
}

#[test]
fn the_versions_a_held_version_rests_on_stay_formal_and_keep_their_roles() {
    // Arrange: alice, the lead, accepts `cell` under the first version; a
    // second version makes bob the lead and is formal.
    let mut project = founded(FIRST);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead");
    let second = version(&project);

    // Act: `phases`, which both versions have with the same hash, is held
    // under the second.
    let hold = hold_part(&mut project, "erin", "phases");
    let evaluation = project.evaluate();

    // Assert: the first version has the held part too, and the second
    // rests on it: it stays formal, so alice's record, which names it,
    // keeps her role.
    assert_eq!(hold.policy_hash(), Some(second.as_str()));
    assert_eq!(evaluation.policy_not_formal, None);
    assert_eq!(evaluation.policy_holds.len(), 1);
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

#[test]
fn a_bare_fresh_on_a_rule_on_the_policy_is_met_by_nothing_and_fresh_of_a_phase_is_read() {
    // Arrange: `inka check` rejects the first of these policies; the
    // evaluation reads it all the same.
    let bare = "phases { draft, pdr }\ncurrent draft\n\n\
                accept policy {\n    require: any(1)\n    only: fresh\n}\n";
    let of_a_phase = bare.replace("only: fresh", "only: fresh(draft)");

    // Act: under the bare `fresh`, a phase is added, and the acceptance is
    // written in the phase both versions are in. Under `fresh(draft)` the
    // phase advances, so the acceptance of `current` is written in `pdr`,
    // the phase of the version it accepts.
    let mut under_bare = founded(bare);
    write(
        &under_bare,
        &bare.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    under_bare.accept_part("erin", "phases");
    let mut under_a_phase = founded(&of_a_phase);
    write(
        &under_a_phase,
        &of_a_phase.replace("current draft", "current pdr"),
    );
    under_a_phase.accept_part("erin", "current");

    // Assert
    assert_eq!(missing(&under_bare), [unmet("phases", "accept policy")]);
    assert!(is_formal(&under_a_phase));
}

#[test]
fn where_the_policy_could_replace_more_than_one_version_the_reviewer_chooses() {
    // Arrange: two formal versions on two branches, merged, and a version
    // in the file that has the changes of both and one more.
    let mut main = founded(FIRST);
    let base: inka_core::hash::ViewHash = version(&main).parse().expect("a hash");
    let mut branch = main.fork();
    write(&main, &FIRST.replace("{ alice }", "{ alice, bob }"));
    main.accept_part("carol", "role:lead");
    write(&branch, &FIRST.replace("current draft", "current pdr"));
    branch.accept_part("carol", "current");
    main.merge(&branch);
    write(
        &main,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("current draft", "current pdr")
            .replace("{ carol }", "{ carol, dave }"),
    );
    let before = main.all_records();
    let accept = |main: &mut Project, replaced: Replaced| {
        main.apply_on_part(
            "carol",
            PartOperation::Accept {
                part: "role:chief".to_owned(),
                comment: None,
            },
            replaced,
        )
    };
    let unknown: inka_core::hash::ViewHash =
        main.argument().policy_canonical.expect("a policy").version;

    // Act: without a choice, with a version that is not offered, and with
    // the version the two branches parted from.
    let unchosen = accept(&mut main, Replaced::AsRecorded);
    let not_offered = accept(&mut main, Replaced::Version(unknown));
    let untouched = main.all_records() == before;
    let reported = not_formal(&main).replacing;
    let chosen = accept(&mut main, Replaced::Version(base));

    // Assert: the two versions nothing has replaced and the one they both
    // replaced are offered, and nothing in the store chooses.
    let Err(DecideError::ReplacedVersionOpen { versions }) = &unchosen else {
        panic!("the version replaced is open: {unchosen:?}");
    };
    assert_eq!(versions.len(), 3, "{versions:?}");
    assert_eq!(versions[2], base);
    assert!(
        matches!(
            &not_offered,
            Err(DecideError::NotAReplacedVersion { version, versions: offered })
                if *version == unknown && offered == versions
        ),
        "{not_offered:?}"
    );
    assert!(untouched);
    // Each is reported with what is missing to replace it: the new change,
    // and for a branch the part the other branch changed.
    let missing_of: Vec<Vec<String>> = reported
        .iter()
        .map(|replacing| replacing.missing.iter().map(missing_part).collect())
        .collect();
    let of_the_rule = |part: &str| {
        format!("{part}: the acceptances do not meet the rule `accept policy` of that version")
    };
    assert_eq!(missing_of.len(), 3);
    assert_eq!(
        missing_of[0],
        [of_the_rule("role:chief"), of_the_rule("current")]
    );
    assert_eq!(
        missing_of[1],
        [of_the_rule("role:chief"), of_the_rule("role:lead")]
    );
    assert_eq!(missing_of[2], [of_the_rule("role:chief")]);
    assert_eq!(reported[2].replaces, Some(base.to_string()));
    // The acceptance names the version chosen, and with it the version in
    // the file replaces that one.
    let chosen = chosen.expect("the acceptance is recorded");
    assert_eq!(chosen.policy_hash(), Some(base.to_string().as_str()));
    assert!(is_formal(&main));
}

#[test]
fn a_version_cannot_be_named_as_replaced_while_none_is_formal_or_beside_the_one_there_is() {
    // Arrange: a first version, and then a version that replaces it.
    let mut project = project(FIRST);
    let first: inka_core::hash::ViewHash = version(&project).parse().expect("a hash");
    let accept = |project: &mut Project, part: &str, replaced: Replaced| {
        project.apply_on_part(
            "carol",
            PartOperation::Accept {
                part: part.to_owned(),
                comment: None,
            },
            replaced,
        )
    };

    // Act
    let of_a_first_version = accept(&mut project, "list", Replaced::Version(first));
    project.found_policy("founder");
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let second: inka_core::hash::ViewHash = version(&project).parse().expect("a hash");
    let of_itself = accept(&mut project, "role:lead", Replaced::Version(second));
    let of_the_first = accept(&mut project, "role:lead", Replaced::Version(first));

    // Assert
    assert!(
        matches!(
            &of_a_first_version,
            Err(DecideError::NotAReplacedVersion { versions, .. }) if versions.is_empty()
        ),
        "{of_a_first_version:?}"
    );
    assert!(
        matches!(
            &of_itself,
            Err(DecideError::NotAReplacedVersion { versions, .. }) if *versions == [first]
        ),
        "{of_itself:?}"
    );
    let of_the_first = of_the_first.expect("the one version it could replace");
    assert_eq!(of_the_first.policy_hash(), Some(first.to_string().as_str()));
    assert!(is_formal(&project));
}

/// A record on the part `part` of the policy `of`, accepted by `reviewer`
/// to replace `replaces`, written past the rules of recording with the
/// version `of` stored.
fn accept_naming(project: &Project, of: &str, part: &Part, reviewer: &str, replaces: &str) {
    let mut map = inka_core::source::SourceMap::new();
    let file = map.add_file("p.inkapolicy".into(), of.to_owned());
    let parsed = inka_core::policy::parse(file, of);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let canonical = inka_core::policy::canonical::canonical(&parsed.policy);
    let name = part.to_string();
    let view_hash = canonical
        .parts
        .iter()
        .find(|found| found.name == name)
        .expect("the part")
        .hash;
    let timestamp: Timestamp = "2026-12-07T12:00:00Z".parse().expect("a timestamp");
    let record = PartRecord::new(PartFields {
        part: part.clone(),
        view_hash,
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: reviewer.to_owned(),
        timestamp,
        phase: Some("draft".to_owned()),
        until: None,
        policy_hash: Some(replaces.to_owned()),
        frontend: Frontend::Review,
        signature: None,
    })
    .expect("a valid record");
    records::record_on_parts(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        (canonical.version, &canonical.text),
        &[record],
    )
    .expect("the record is written");
}

#[test]
fn versions_whose_acceptances_name_each_other_are_never_formal() {
    // Arrange: two versions that differ in the role `lead`, with no rule
    // on the policy; the acceptance of each names the other as replaced.
    let one = "role lead { alice }\n";
    let other = "role lead { bob }\n";
    let project = project(one);
    let version_of = |text: &str| {
        write(&project, text);
        version(&project)
    };
    let (of_one, of_other) = (version_of(one), version_of(other));
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, one, &lead, "erin", &of_other);
    accept_naming(&project, other, &lead, "frank", &of_one);

    // Act: either version in the file.
    write(&project, one);
    let with_one = project.evaluate().policy_not_formal;
    write(&project, other);
    let with_the_other = project.evaluate().policy_not_formal;

    // Assert: a version is replaced under a formal version, and neither
    // has one to start from.
    assert_eq!(project.all_records().versions().len(), 2);
    assert!(with_one.is_some());
    assert!(with_the_other.is_some());
}

#[test]
fn a_policy_that_is_not_formal_is_said_in_these_lines() {
    // Arrange
    let not_formal = NotFormal {
        version: "sha256:aa".to_owned(),
        replacing: vec![
            Replacing {
                replaces: Some("sha256:bb".to_owned()),
                missing: vec![
                    MissingPart {
                        part: "role:chief".to_owned(),
                        rules: vec![
                            "accept policy".to_owned(),
                            "accept policy role *".to_owned(),
                        ],
                    },
                    MissingPart {
                        part: "current".to_owned(),
                        rules: Vec::new(),
                    },
                ],
            },
            Replacing {
                replaces: None,
                missing: Vec::new(),
            },
        ],
        holds: vec![PartHold {
            id: "sha256:cc".to_owned(),
            part: "list".to_owned(),
            by: inka_core::judge::Judge {
                reviewer: "erin".to_owned(),
                display_name: None,
                frontend: Frontend::Review,
            },
            comment: "a rule is missing".to_owned(),
        }],
    };

    // Act
    let lines = not_formal_lines(&not_formal);

    // Assert
    assert_eq!(
        lines,
        [
            "the policy is not accepted: its version sha256:aa is not formal",
            "  to replace sha256:bb, acceptances are missing of:",
            "    role:chief: the acceptances do not meet the rule `accept policy` of that \
             version; the acceptances do not meet the rule `accept policy role *` of that \
             version",
            "    current: no acceptance",
            "  under no policy: no acceptance is missing",
            "  list: on hold by ? erin in inka review: a rule is missing",
        ]
    );
}

/// `hash`, a `sha256:<hex>` digest, with its hex digits in uppercase: a
/// spelling a record may carry, of the same digest.
fn in_uppercase(hash: &str) -> String {
    let hex = hash.strip_prefix("sha256:").expect("a sha256 digest");
    let spelled = format!("sha256:{}", hex.to_uppercase());
    assert_ne!(spelled, hash, "a digest with a letter among its digits");
    spelled
}

#[test]
fn a_record_that_names_a_formal_version_in_uppercase_hex_keeps_its_role() {
    // Arrange: alice, the lead, accepts `cell` on a branch; the record is
    // written here as she made it, but for the spelling of the version.
    let project = founded(FIRST);
    let formal = version(&project);
    let fields = project
        .fork()
        .accept("alice", "cell")
        .v3_fields()
        .expect("a record v3");
    assert_eq!(fields.policy_hash.as_deref(), Some(formal.as_str()));
    let spelled = in_uppercase(&formal);
    let record = Record::new_v3(NodeFields {
        policy_hash: Some(spelled.clone()),
        ..fields
    })
    .expect("a valid record");
    records::append(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        &record,
    )
    .expect("the record appends");

    // Act
    let evaluation = project.evaluate();

    // Assert: the record keeps its spelling, and names the version all the
    // same: she is the lead of it.
    let [loaded] = project.records().try_into().expect("one record on a node");
    assert_eq!(loaded.policy_hash(), Some(spelled.as_str()));
    assert_eq!(loaded.id(), record.id());
    assert_eq!(rules_not_met(&evaluation, "cell"), Vec::<String>::new());
    assert!(good(&evaluation).contains(&"cell"));
}

#[test]
fn an_acceptance_that_names_the_replaced_version_in_uppercase_hex_makes_the_version_formal() {
    // Arrange: a version that changes the role `lead`, which the chief of
    // the version it replaces has to accept.
    let project = founded(FIRST);
    let replaced = version(&project);
    let edited = FIRST.replace("{ alice }", "{ bob }");
    write(&project, &edited);
    assert_eq!(missing(&project), [unmet("role:lead", "accept policy")]);

    // Act: carol's acceptance spells the replaced version in uppercase.
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, &edited, &lead, "carol", &in_uppercase(&replaced));

    // Assert: it names that version, whose chief she is.
    assert!(is_formal(&project));
}

/// `FIRST` with a rule that lets only the chief release a hold.
const CHIEF_RELEASES: &str = "\
role chief { carol }
role lead { alice }
phases { draft, pdr }
current draft

release * {
    require: role(chief)
}
";

/// Whether the hold `hold` is still listed among the holds in force.
fn in_force(project: &Project, hold: &Record) -> bool {
    let id = hold.id().to_string();
    let evaluation = project.evaluate();
    evaluation.holds.iter().any(|standing| standing.id == id)
}

#[test]
fn a_release_made_after_joining_a_role_counts_though_an_earlier_one_did_not() {
    // Arrange: bob releases a hold only the chief may release, which ends
    // nothing; then a formal version makes him a chief too.
    let mut project = founded(CHIEF_RELEASES);
    let hold = project.hold("dave", "cell", "not shown");
    project.release("bob", &hold);
    let before_joining = in_force(&project, &hold);
    write(
        &project,
        &CHIEF_RELEASES.replace("{ carol }", "{ carol, bob }"),
    );
    project.accept_part("carol", "role:chief");
    let once_a_chief = in_force(&project, &hold);

    // Act: he releases it again, as a chief.
    project.record(
        "bob",
        Operation::Release {
            hold: hold.id(),
            comment: Some("as a chief".to_owned()),
        },
    );

    // Assert: the release from before names the version in which he was
    // not one, and does not keep the later one from counting.
    assert!(before_joining);
    assert!(once_a_chief);
    assert!(!in_force(&project, &hold));
}

#[test]
fn a_release_made_in_a_role_counts_though_a_later_one_was_made_after_leaving_it() {
    // Arrange: bob, a chief, releases a hold; then a formal version takes
    // him out of the role.
    let both = CHIEF_RELEASES.replace("{ carol }", "{ carol, bob }");
    let mut project = founded(&both);
    let hold = project.hold("dave", "cell", "not shown");
    let release = project.release("bob", &hold);
    write(&project, CHIEF_RELEASES);
    project.accept_part("carol", "role:chief");
    let left = version(&project);
    assert!(!in_force(&project, &hold));

    // Act: a second release of his, which names the version he is no chief
    // in, written past the rules of recording: the hold is ended already.
    let fields = release.v3_fields().expect("a record v3");
    let later = Record::new_v3(NodeFields {
        policy_hash: Some(left),
        comment: Some("once more".to_owned()),
        timestamp: "2027-01-01T00:00:00Z".parse().expect("a timestamp"),
        ..fields
    })
    .expect("a valid record");
    records::append(
        &WorkingTree::new(project.dir.path()),
        &project.store(),
        &later,
    )
    .expect("the record appends");

    // Assert: the release he made as a chief still ends the hold.
    assert_eq!(project.records().len(), 3);
    assert!(!in_force(&project, &hold));
}

#[test]
fn a_reviewer_who_released_twice_in_a_role_is_one_holder_of_it() {
    // Arrange: two chiefs are asked for, and bob and carol are chiefs.
    let policy = CHIEF_RELEASES
        .replace("{ carol }", "{ carol, bob }")
        .replace("role(chief)", "role(chief, 2)");
    let mut project = founded(&policy);
    let hold = project.hold("dave", "cell", "not shown");

    // Act: bob twice, then carol.
    project.release("bob", &hold);
    project.record(
        "bob",
        Operation::Release {
            hold: hold.id(),
            comment: Some("still none".to_owned()),
        },
    );
    let bob_twice = in_force(&project, &hold);
    project.release("carol", &hold);

    // Assert
    assert!(bob_twice);
    assert!(!in_force(&project, &hold));
}

/// The versions the policy in the file, which is not formal, could
/// replace, as the evaluation reports them; `None` is no version.
fn candidates(project: &Project) -> Vec<Option<String>> {
    not_formal(project)
        .replacing
        .into_iter()
        .map(|replacing| replacing.replaces)
        .collect()
}

#[test]
fn two_holds_on_one_part_from_two_branches_keep_out_both_versions_until_one_is_released() {
    // Arrange: two branches from one formal version, each with a change
    // that is accepted. On the first, bob, whom its version makes a lead,
    // accepts `cell`. On each, a hold is placed on `phases`, which neither
    // changed: it names the version of its branch.
    let mut main = founded(FIRST);
    let base = version(&main);
    let mut branch = main.fork();
    let on_main = FIRST.replace("{ alice }", "{ alice, bob }");
    let on_the_branch = FIRST.replace("current draft", "current pdr");
    write(&main, &on_main);
    main.accept_part("carol", "role:lead");
    let main_version = version(&main);
    main.accept("bob", "cell");
    let hold_on_main = hold_part(&mut main, "erin", "phases");
    write(&branch, &on_the_branch);
    branch.accept_part("carol", "current");
    let branch_version = version(&branch);
    let hold_on_the_branch = hold_part(&mut branch, "frank", "phases");
    let alone = (is_formal(&main), is_formal(&branch));
    let counted_alone = rules_not_met(&main.evaluate(), "cell");

    // Act: the branch is merged, and then its hold is released.
    main.merge(&branch);
    let merged = not_formal(&main);
    let lines = not_formal_lines(&merged);
    let counted_merged = rules_not_met(&main.evaluate(), "cell");
    write(&main, &on_the_branch);
    let the_branch_merged = not_formal(&main);
    write(&main, FIRST);
    let the_base_merged = is_formal(&main);
    write(&main, &on_main);
    release_part(&mut main, "gina", &hold_on_the_branch);
    let released = main.evaluate();
    write(&main, &on_the_branch);
    let the_branch_released = not_formal(&main);

    // Assert: each hold names the version of its branch, which it leaves
    // formal there.
    assert_eq!(hold_on_main.policy_hash(), Some(main_version.as_str()));
    assert_eq!(
        hold_on_the_branch.policy_hash(),
        Some(branch_version.as_str())
    );
    assert_eq!(alone, (true, true));
    assert_eq!(counted_alone, Vec::<String>::new());
    // Merged, each hold keeps out the version the other names: stopping
    // wins. The version both replaced stays formal. Each version lacks no
    // acceptance to replace that one, and the report names both holds,
    // one of which a release has to end.
    let held = |hold: &PartRecord, reviewer: &str| PartHold {
        id: hold.id().to_string(),
        part: "phases".to_owned(),
        by: inka_core::judge::Judge {
            reviewer: reviewer.to_owned(),
            display_name: None,
            frontend: Frontend::Review,
        },
        comment: "not yet".to_owned(),
    };
    let both = vec![
        held(&hold_on_main, "erin"),
        held(&hold_on_the_branch, "frank"),
    ];
    let replacing_the_base = vec![Replacing {
        replaces: Some(base.clone()),
        missing: Vec::new(),
    }];
    assert_eq!(merged.version, main_version);
    assert_eq!(merged.replacing, replacing_the_base);
    assert_eq!(merged.holds, both);
    assert_eq!(the_branch_merged.version, branch_version);
    assert_eq!(the_branch_merged.replacing, replacing_the_base);
    assert_eq!(the_branch_merged.holds, both);
    assert!(the_base_merged);
    assert_eq!(
        lines,
        [
            format!("the policy is not accepted: its version {main_version} is not formal"),
            format!("  to replace {base}: no acceptance is missing"),
            "  phases: on hold by ? erin in inka review: not yet".to_owned(),
            "  phases: on hold by ? frank in inka review: not yet".to_owned(),
        ]
    );
    // A record that names a version kept out holds no role of it.
    assert_eq!(counted_merged, ["accept fiat *"]);
    // The hold of the branch released, the version the other hold names
    // is formal again, with the roles of the records that name it; that
    // hold is reported, and still keeps out the version of the branch.
    assert_eq!(released.policy_not_formal, None);
    assert_eq!(released.policy_holds, [held(&hold_on_main, "erin")]);
    assert_eq!(rules_not_met(&released, "cell"), Vec::<String>::new());
    assert_eq!(the_branch_released.version, branch_version);
    assert_eq!(the_branch_released.holds, [held(&hold_on_main, "erin")]);
}

/// `FIRST` with bob the lead in place of alice: a second version.
fn second() -> String {
    FIRST.replace("{ alice }", "{ bob }")
}

#[test]
fn taking_a_part_back_as_an_earlier_version_had_it_does_not_turn_the_versions_round() {
    // Arrange: a first version, and a second that changes the role `lead`.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead");
    let of_the_second = version(&project);
    let replaced = project
        .argument()
        .policy_canonical
        .expect("a policy")
        .version;

    // Act: a third version takes the role back as the first had it, and
    // changes `current`; the chief accepts the role, and then `current`.
    let third = FIRST.replace("current draft", "current pdr");
    write(&project, &third);
    let taken_back = project.accept_part("carol", "role:lead");
    let meanwhile = candidates(&project);
    // The policy is edited again before `current` is accepted: a new lead,
    // and the `current` of the first version.
    write(&project, &FIRST.replace("{ alice }", "{ dave }"));
    let offered = candidates(&project);
    let ordinary = project.accept_part("carol", "role:lead");
    let adopted = is_formal(&project);
    // The third version can still be adopted, to replace the second, as
    // the acceptance of its role says: the version adopted since is
    // offered beside it, and the reviewer chooses.
    write(&project, &third);
    project
        .apply_on_part(
            "carol",
            PartOperation::Accept {
                part: "current".to_owned(),
                comment: None,
            },
            Replaced::Version(replaced),
        )
        .expect("the acceptance that names the second version is recorded");

    // Assert: the acceptance of the role taken back names the second
    // version, and is also on a part of the first. It is not read as the
    // first replacing the second, which rests on the first: the second
    // stays the version nothing has replaced, and a record written after
    // it names that version, and not none.
    assert_eq!(taken_back.policy_hash(), Some(of_the_second.as_str()));
    assert_eq!(meanwhile[0], Some(of_the_second.clone()));
    assert_eq!(offered, [Some(of_the_second.clone())]);
    assert_eq!(ordinary.policy_hash(), Some(of_the_second.as_str()));
    assert!(adopted);
    assert!(is_formal(&project));
    assert_ne!(first, of_the_second);
}

#[test]
fn a_record_written_by_hand_that_turns_two_versions_round_changes_nothing() {
    // Arrange: a first version and a second, and an edit of the second
    // that no one has accepted.
    let mut project = founded(FIRST);
    write(&project, &second());
    project.accept_part("carol", "role:lead");
    let of_the_second = version(&project);
    let edited = FIRST.replace("{ alice }", "{ dave }");
    write(&project, &edited);
    let before = not_formal(&project);
    // A hold that names the first version, to see what it lets stay.
    write(&project, FIRST);
    let hold = hold_part(&mut project, "erin", "phases");
    write(&project, &second());
    let kept_out_before = not_formal(&project).holds.len();
    release_part(&mut project, "erin", &hold);

    // Act: the chief of the second version accepts the role `lead` as the
    // first version has it, naming the second: the first would replace
    // the second, which replaced it.
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, FIRST, &lead, "carol", &of_the_second);

    // Assert: both stay formal, and the second is still the one version
    // the edit could replace.
    write(&project, FIRST);
    assert!(is_formal(&project));
    write(&project, &second());
    assert!(is_formal(&project));
    write(&project, &edited);
    assert_eq!(not_formal(&project), before);
    assert_eq!(before.replacing[0].replaces, Some(of_the_second));
    let named = project.accept_part("carol", "role:lead");
    assert_eq!(named.policy_hash(), before.replacing[0].replaces.as_deref());
    // Nor does the second version become one the first rests on: a hold
    // that names the first still keeps the second out.
    write(&project, FIRST);
    hold_part(&mut project, "frank", "phases");
    write(&project, &second());
    assert_eq!(kept_out_before, 1);
    assert_eq!(not_formal(&project).holds.len(), 1);
}

#[test]
fn where_two_versions_replaced_each_other_and_each_is_formal_alone_the_reviewer_chooses() {
    // Arrange: a first version; a second that replaces it, and that is
    // accepted under no policy as well, as a restart; and an acceptance
    // of the role as the first has it, written by hand, that names the
    // second. Each replaces the other, and each is formal without it.
    let mut project = founded(FIRST);
    let first: inka_core::hash::ViewHash = project
        .argument()
        .policy_canonical
        .expect("a policy")
        .version;
    write(&project, &second());
    project.accept_part("carol", "role:lead");
    let of_the_second: inka_core::hash::ViewHash = project
        .argument()
        .policy_canonical
        .expect("a policy")
        .version;
    project
        .apply_on_part(
            "erin",
            PartOperation::Accept {
                part: "role:lead".to_owned(),
                comment: None,
            },
            Replaced::Restart,
        )
        .expect("the restart is recorded");
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, FIRST, &lead, "carol", &of_the_second.to_string());
    write(&project, &FIRST.replace("{ alice }", "{ dave }"));
    let accept = |project: &mut Project, replaced: Replaced| {
        project.apply_on_part(
            "carol",
            PartOperation::Accept {
                part: "role:lead".to_owned(),
                comment: None,
            },
            replaced,
        )
    };

    // Act
    let offered = candidates(&project);
    let unchosen = accept(&mut project, Replaced::AsRecorded);
    let chosen = accept(&mut project, Replaced::Version(first));

    // Assert: no version is found that nothing has replaced, so every
    // formal version is offered, and no record is written that names none.
    assert_eq!(
        offered,
        [
            Some(first.to_string()),
            Some(of_the_second.to_string()),
            None
        ]
    );
    let Err(DecideError::ReplacedVersionOpen { versions }) = &unchosen else {
        panic!("the version replaced is open: {unchosen:?}");
    };
    assert_eq!(versions, &[first, of_the_second]);
    let chosen = chosen.expect("the chosen version is named");
    assert_eq!(chosen.policy_hash(), Some(first.to_string().as_str()));
}

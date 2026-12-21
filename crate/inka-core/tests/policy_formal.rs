//! Which versions of the policy are formal
//! (`docs/en/design/policy-language.md` → Reviewing the policy): a version
//! becomes formal by the acceptances of its changed parts, under the rules
//! and with the roles of the version they name as replaced, which whoever
//! records states and nothing here chooses; the roles of a reviewer
//! are read from the version their record names; and while the policy in
//! the file is not formal, the evaluation says so and the argument is not
//! established.

use std::fs;

use inka_core::eval::{BlameReason, Evaluation};
use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::policy::formal::{
    KeptOutThrough, MissingPart, NotFormal, PartHold, Replacing, not_formal_lines,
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

/// `version`, the hash of a version of the policy, as a record states the
/// version it replaces.
fn stated(version: &str) -> Replaced {
    Replaced::Version(version.parse().expect("a hash"))
}

/// What the policy in the file lacks to replace `replaces`, a formal
/// version, or no version.
fn lacking(replaces: Option<&str>, missing: &[(String, Vec<String>)]) -> Replacing {
    Replacing {
        replaces: replaces.map(str::to_owned),
        formal: true,
        kept_out_by: Vec::new(),
        kept_out_through: Vec::new(),
        missing: missing
            .iter()
            .map(|(part, rules)| MissingPart {
                part: part.clone(),
                rules: rules.clone(),
            })
            .collect(),
    }
}

/// The versions the acceptances of the parts of the policy in the file,
/// which is not formal, name as the one it replaces, as the evaluation
/// reports them; `None` is no version.
fn named(project: &Project) -> Vec<Option<String>> {
    not_formal(project)
        .replacing
        .into_iter()
        .map(|replacing| replacing.replaces)
        .collect()
}

/// The parts whose acceptances are missing for the policy in the file to
/// replace the one version its acceptances name, each with the rules not
/// met.
fn missing(project: &Project) -> Vec<(String, Vec<String>)> {
    let not_formal = not_formal(project);
    let [replacing] = not_formal.replacing.as_slice() else {
        panic!("one version named as replaced: {not_formal:?}");
    };
    replacing
        .missing
        .iter()
        .map(|part| (part.part.clone(), part.rules.clone()))
        .collect()
}

/// The parts whose acceptances are missing for the policy in the file to
/// replace `replaces`, one of the versions its acceptances name, each with
/// the rules not met.
fn missing_to_replace(project: &Project, replaces: &str) -> Vec<(String, Vec<String>)> {
    let not_formal = not_formal(project);
    let replacing = not_formal
        .replacing
        .iter()
        .find(|replacing| replacing.replaces.as_deref() == Some(replaces))
        .unwrap_or_else(|| panic!("{replaces} is named as replaced: {not_formal:?}"));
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
    // other, stating that it replaces no version.
    let before = not_formal(&project);
    let mut left = Vec::new();
    for part in parts {
        let record = project.accept_part("erin", part, Replaced::None);
        assert_eq!(record.policy_hash(), None, "{part}");
        left.push(project.evaluate().policy_not_formal);
    }

    // Assert: before any acceptance, no version is named as replaced, and
    // none is put forward.
    assert_eq!(
        before,
        NotFormal {
            version: version(&project),
            replacing: Vec::new(),
            holds: Vec::new(),
        }
    );
    assert_eq!(
        not_formal_lines(&before)[1],
        "  no acceptance of a part names a version to replace yet"
    );
    // It replaces no version, so `any(1)` is asked of each part, whatever
    // its own rules say; and it is formal with the last one only.
    let unaccepted: Vec<(String, Vec<String>)> =
        parts[1..].iter().map(|part| unaccepted(part)).collect();
    assert_eq!(
        left[0].as_ref().map(|left| left.replacing.clone()),
        Some(vec![lacking(None, &unaccepted)])
    );
    let left: Vec<Option<usize>> = left
        .iter()
        .map(|left| left.as_ref().map(|left| left.replacing[0].missing.len()))
        .collect();
    assert_eq!(
        left,
        [Some(6), Some(5), Some(4), Some(3), Some(2), Some(1), None]
    );
    assert!(is_formal(&project));
}

#[test]
fn accepting_the_changed_parts_only_makes_a_new_version_formal() {
    // Arrange: a formal version, and one that changes the role `lead`.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));

    // Act: someone who is not the chief accepts the change, and then the
    // chief does, each stating the formal version as replaced.
    let unnamed = not_formal(&project);
    project.accept_part("erin", "role:lead", stated(&first));
    let before = not_formal(&project);
    let record = project.accept_part("carol", "role:lead", stated(&first));

    // Assert: until an acceptance names a version, none is reported. Then
    // the one changed part is asked for, to replace the version named,
    // under its rule on the policy; the chief's acceptance, which names
    // that version, is enough.
    assert_eq!(unnamed.replacing, []);
    assert_eq!(
        before.replacing,
        [lacking(
            Some(&first),
            &[unmet("role:lead", "accept policy")]
        )]
    );
    assert_eq!(record.policy_hash(), Some(first.as_str()));
    assert!(is_formal(&project));
}

#[test]
fn acceptances_that_do_not_meet_the_rules_of_the_replaced_version_do_not_make_one_formal() {
    // Arrange: the new version makes `mallory` a chief.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ carol }", "{ carol, mallory }"));

    // Act: mallory, a chief in the new version alone, accepts the change;
    // then the chief of the replaced version does.
    project.accept_part("mallory", "role:chief", stated(&first));
    let by_the_new_chief = missing(&project);
    project.accept_part("carol", "role:chief", stated(&first));

    // Assert: the roles are those of the replaced version, so a version
    // cannot loosen the terms on which it becomes formal.
    assert_eq!(by_the_new_chief, [unmet("role:chief", "accept policy")]);
    assert!(is_formal(&project));
}

#[test]
fn a_version_whose_list_changed_is_not_formal_until_the_list_is_accepted() {
    // Arrange: a rule is added, which is a new part and changes the list.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(
        &project,
        &format!("{FIRST}\naccept objective * {{\n    require: any(1)\n}}\n"),
    );

    // Act: someone who is not the chief accepts the list, which names the
    // version replaced; then the chief accepts both parts.
    project.accept_part("erin", "list", stated(&first));
    let added = missing(&project);
    project.accept_part("carol", "rule:accept objective *", stated(&first));
    let without_the_list = missing(&project);
    project.accept_part("carol", "list", stated(&first));
    let with_the_list = is_formal(&project);

    // And a rule is removed, which changes the list alone: loosening the
    // policy cannot go unseen.
    write(&project, FIRST);
    let removed_is_formal = is_formal(&project);
    write(
        &project,
        &FIRST.replace("accept fiat * {\n    require: role(lead)\n}\n", ""),
    );
    project.accept_part("erin", "list", stated(&first));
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
    let first = version(&project);

    // Act: the phase advances, which changes `current` alone: the board's
    // acceptance does not count, the chief's does.
    let advanced = policy.replace("current draft", "current pdr");
    write(&project, &advanced);
    project.accept_part("dave", "current", stated(&first));
    let to_advance = missing(&project);
    project.accept_part("carol", "current", stated(&first));
    let advanced_is_formal = is_formal(&project);
    let second = version(&project);

    // Then a phase is added, which changes `phases` alone: the chief's
    // acceptance is not asked for and does not count, the board's does.
    write(
        &project,
        &advanced.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    project.accept_part("carol", "phases", stated(&second));
    let by_the_chief = missing_to_replace(&project, &second);
    project.accept_part("dave", "phases", stated(&second));

    // Assert
    assert_eq!(to_advance, [unmet("current", "accept policy current")]);
    assert!(advanced_is_formal);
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
    let first = version(&project);
    write(
        &project,
        &policy
            .replace("{ carol }", "{ carol, dave }")
            .replace("current draft", "current pdr"),
    );

    // Act: someone who holds no role accepts both changed parts.
    project.accept_part("erin", "role:chief", stated(&first));
    let before = missing(&project);
    project.accept_part("erin", "current", stated(&first));
    let by_anyone = missing(&project);
    project.accept_part("carol", "role:chief", stated(&first));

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
    let first = version(&project);
    write(&project, &policy.replace("{ alice }", "{ bob }"));
    project.accept_part("erin", "role:lead", stated(&first));
    let replaced = version(&project);
    write(&project, &policy.replace("current draft", "current pdr"));

    // Act: `current` is accepted, to replace the second version.
    let unnamed = named(&project);
    project.accept_part("erin", "current", stated(&replaced));
    let not_formal = not_formal(&project);

    // Assert: the role reads as the first version had it, where the
    // founder accepted it under no policy. That acceptance is on a part a
    // formal version has, and says nothing of a restart; to replace the
    // second version the role is a changed part, and that acceptance does
    // not name the version.
    assert_eq!(unnamed, []);
    assert_eq!(
        not_formal.replacing,
        [lacking(Some(&replaced), &[unaccepted("role:lead")])]
    );
}

#[test]
fn an_acceptance_by_someone_who_has_left_a_role_still_counts_for_it() {
    // Arrange: alice, the lead, accepts `cell`; then the policy makes bob
    // the lead in her place, and that version is formal.
    let mut project = founded(FIRST);
    let first = version(&project);
    project.accept("alice", "cell");
    project.accept("erin", "root");
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead", stated(&first));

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
    let first = version(&project);
    project.accept("bob", "cell");
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead", stated(&first));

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
    let first = version(&project);
    let edited = FIRST.replace("require: role(lead)", "require: role(chief)");
    write(&project, &edited);

    // Act: and someone who is not the chief accepts the changed rule.
    let not_accepted = project.evaluate();
    project.accept_part("erin", "rule:accept fiat *", stated(&first));

    // Assert: the verdicts are those of the policy in the file, which asks
    // the chief for `cell`; the policy is reported, with the part that
    // lacks acceptances, and the argument is not established for it alone
    // once the nodes are — as when the file asks again for what is given.
    assert!(formal.is_clean());
    assert_eq!(rules_not_met(&not_accepted, "cell"), ["accept fiat *"]);
    assert!(not_accepted.policy_not_formal.is_some());
    assert!(!not_accepted.is_clean());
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
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    project.accept_part("erin", "role:lead", stated(&first));
    let edited = page_of(&project);
    project.accept_part("carol", "role:lead", stated(&first));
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
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    let edited = version(&project);

    // Act: bob accepts `cell` meanwhile; then the version becomes formal.
    let record = project.accept("bob", "cell");
    let meanwhile = project.evaluate();
    project.accept_part("carol", "role:lead", stated(&first));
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
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept("bob", "cell");
    write(&project, &FIRST.replace("{ alice }", "{ bob, dave }"));
    project.accept_part("carol", "role:lead", stated(&first));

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
    let main_record = main.accept_part("carol", "role:lead", stated(&base));
    write(&branch, &on_the_branch);
    let branch_record = branch.accept_part("carol", "current", stated(&base));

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
    let to_the_second = project.accept_part("carol", "role:lead", stated(&first));
    let second = version(&project);

    // Act: a third version, and then the second in the file again, which
    // is formal already: whatever is stated of it.
    write(
        &project,
        &FIRST.replace("{ alice }", "{ alice, bob, dave }"),
    );
    let to_the_third = project.accept_part("carol", "role:lead", stated(&second));
    let third = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let abstain = |project: &mut Project, reviewer: &str, replaced: Replaced| {
        project
            .apply_on_part(
                reviewer,
                PartOperation::Abstain {
                    part: "role:lead".to_owned(),
                    comment: None,
                },
                replaced,
            )
            .expect("the abstain is recorded")
    };
    let stating_none = abstain(&mut project, "erin", Replaced::None);
    let stating_the_first = abstain(&mut project, "frank", stated(&first));
    let stating_the_third = abstain(&mut project, "gina", stated(&third));

    // Assert: a record names the version stated as replaced, and a record
    // on a part of a version that is formal already names that version
    // itself.
    assert_eq!(to_the_second.policy_hash(), Some(first.as_str()));
    assert_eq!(to_the_third.policy_hash(), Some(second.as_str()));
    assert_eq!(stating_none.policy_hash(), Some(second.as_str()));
    assert_eq!(stating_the_first.policy_hash(), Some(second.as_str()));
    assert_eq!(stating_the_third.policy_hash(), Some(second.as_str()));
}

#[test]
fn a_restart_becomes_formal_and_records_that_name_earlier_versions_keep_their_roles() {
    // Arrange: alice, the lead, accepted `cell`. The chief, whom every
    // change of the policy asks for, has left; the policy in the file
    // names a new chief and a new lead.
    let mut project = founded(FIRST);
    let replaced = version(&project);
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
                Replaced::None,
            )
            .expect("the acceptance of a restart is recorded")
    };

    // Act: an acceptance that names the formal version; then the changed
    // parts are accepted again under no policy.
    project.accept_part("erin", "role:chief", stated(&replaced));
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
    let under_no_policy = half_way
        .replacing
        .iter()
        .find(|replacing| replacing.replaces.is_none());
    assert_eq!(
        under_no_policy,
        Some(&lacking(None, &[unaccepted("role:lead")]))
    );
    assert_eq!(evaluation.policy_not_formal, None);
    // Alice's record names the first version, in which she was the lead.
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

/// Holds the part `part` of the policy in the file for `reviewer`, the
/// hold naming the version `replaced` states.
fn hold_part(project: &mut Project, reviewer: &str, part: &str, replaced: Replaced) -> PartRecord {
    project
        .apply_on_part(
            reviewer,
            PartOperation::Hold {
                part: part.to_owned(),
                comment: Some("not yet".to_owned()),
            },
            replaced,
        )
        .expect("the hold is recorded")
}

/// Holds the part `part` of the policy in the file, which is formal, for
/// `reviewer`: the hold names that version itself, and nothing is stated.
fn hold_formal(project: &mut Project, reviewer: &str, part: &str) -> PartRecord {
    assert!(is_formal(project));
    hold_part(project, reviewer, part, Replaced::None)
}

/// Releases the hold on a part `hold` for `reviewer`, the release naming
/// the version `replaced` states.
fn release_part(project: &mut Project, reviewer: &str, hold: &PartRecord, replaced: Replaced) {
    project
        .apply_on_part(
            reviewer,
            PartOperation::Release {
                hold: hold.id(),
                comment: Some("settled since".to_owned()),
            },
            replaced,
        )
        .expect("the release is recorded");
}

#[test]
fn an_acceptance_taken_back_by_an_abstain_no_longer_counts_for_the_part() {
    // Arrange: two parts change, and the chief accepts the first.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(
        &project,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("current draft", "current pdr"),
    );
    project.accept_part("carol", "role:lead", stated(&first));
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
            stated(&first),
        )
        .expect("the abstain is recorded");
    project.accept_part("carol", "current", stated(&first));

    // Assert: a reviewer's last judgement on a part is the one that counts.
    assert_eq!(accepted, [unmet("current", "accept policy")]);
    assert_eq!(missing(&project), [unmet("role:lead", "accept policy")]);
}

#[test]
fn a_judgement_that_names_another_version_does_not_take_back_an_acceptance_that_names_this_one() {
    // Arrange: the chief accepts the changed part, and the version is
    // formal.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let accept = project.accept_part("carol", "role:lead", stated(&first));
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
            stated(&first),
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
    let hold = hold_part(&mut project, "erin", "current", stated(&replaced));
    project.accept_part("carol", "current", stated(&replaced));

    // Act
    let stopped = not_formal(&project);
    release_part(&mut project, "frank", &hold, stated(&replaced));

    // Assert: the hold names the version being replaced, which does not
    // have the part as it reads now. No acceptance is missing, and the
    // hold is reported; `hold` and `release` rules select nodes, so
    // anyone's release ends it.
    assert_eq!(hold.policy_hash(), Some(replaced.as_str()));
    assert_eq!(stopped.replacing, [lacking(Some(&replaced), &[])]);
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
    let hold = hold_formal(&mut project, "erin", "role:lead");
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
    let first = version(&keeping);
    let hold = hold_formal(&mut keeping, "erin", "role:lead");
    let mut changing = founded(FIRST);
    hold_formal(&mut changing, "erin", "role:lead");

    // Act: a version that keeps the held part and changes another, with
    // the change accepted, until the hold is released; and one that
    // changes the held part itself.
    write(&keeping, &FIRST.replace("current draft", "current pdr"));
    keeping.accept_part("carol", "current", stated(&first));
    let stopped = not_formal(&keeping);
    release_part(&mut keeping, "frank", &hold, stated(&first));
    write(&changing, &FIRST.replace("{ alice }", "{ alice, bob }"));
    changing.accept_part("carol", "role:lead", stated(&first));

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
    let first = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    project.accept_part("carol", "role:lead", stated(&first));
    let second = version(&project);

    // Act: `phases`, which both versions have with the same hash, is held
    // under the second.
    let hold = hold_formal(&mut project, "erin", "phases");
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
    let first = version(&under_bare);
    write(
        &under_bare,
        &bare.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    under_bare.accept_part("erin", "phases", stated(&first));
    let mut under_a_phase = founded(&of_a_phase);
    let first = version(&under_a_phase);
    write(
        &under_a_phase,
        &of_a_phase.replace("current draft", "current pdr"),
    );
    under_a_phase.accept_part("erin", "current", stated(&first));

    // Assert
    assert_eq!(missing(&under_bare), [unmet("phases", "accept policy")]);
    assert!(is_formal(&under_a_phase));
}

#[test]
fn signed_on_a_rule_on_the_policy_leaves_out_an_unsigned_acceptance_of_a_part() {
    // Arrange: the parts of the policy are accepted by signed records.
    let rules = "phases { draft, pdr }\ncurrent draft\n\n\
                 accept policy {\n    require: any(1)\n    only: signed\n}\n";
    let mut project = founded(rules);
    let first = version(&project);
    write(
        &project,
        &rules.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );

    // Act: `erin` accepts the changed part unsigned, then signed.
    project.accept_part("erin", "phases", stated(&first));
    let unsigned = missing(&project);
    let device = device("erin", "1001");
    project
        .apply_on_part_signed(
            "erin",
            Some(&device),
            PartOperation::Accept {
                part: "phases".to_owned(),
                comment: None,
            },
            stated(&first),
        )
        .expect("a signed acceptance of the part");

    // Assert
    assert_eq!(unsigned, [unmet("phases", "accept policy")]);
    assert!(is_formal(&project));
}

/// A device of `reviewer`, whose certificate names the account `account`
/// of GitHub.
fn device(reviewer: &str, account: &str) -> Device {
    let key = test_issuer::device_key(4);
    let certificate = test_issuer::Grant {
        reviewer,
        provider: Provider::GitHub,
        account,
        display_name: reviewer,
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs")
}

#[test]
fn a_part_is_accepted_for_a_role_by_the_account_its_id_names() {
    // Arrange: the chief, an account, accepts the parts of the policy.
    let rules = "role chief { id(github:1001) }\nphases { draft, pdr }\ncurrent draft\n\n\
                 accept policy {\n    require: role(chief)\n}\n";
    let mut project = founded(rules);
    let first = version(&project);
    write(
        &project,
        &rules.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    let accept = |project: &mut Project, device: Option<&Device>, reviewer: &str| {
        project
            .apply_on_part_signed(
                reviewer,
                device,
                PartOperation::Accept {
                    part: "phases".to_owned(),
                    comment: None,
                },
                stated(&first),
            )
            .expect("an acceptance of the part");
    };

    // Act: unsigned, then signed by another account, then by the account.
    accept(&mut project, None, "erin");
    let unsigned = missing(&project);
    accept(&mut project, Some(&device("erin", "2002")), "erin");
    let another_account = missing(&project);
    accept(&mut project, Some(&device("renamed", "1001")), "renamed");

    // Assert
    assert_eq!(unsigned, [unmet("phases", "accept policy")]);
    assert_eq!(another_account, [unmet("phases", "accept policy")]);
    assert!(is_formal(&project));
}

#[test]
fn fresh_of_a_phase_not_reached_yet_is_met_by_a_version_that_advances_to_it() {
    // Arrange: a version in `draft` whose every part asks for an
    // acceptance written in `pdr` or later. `inka check` does not call it
    // locked.
    let policy = "phases { draft, pdr }\ncurrent draft\n\n\
                  accept policy {\n    require: any(1)\n    only: fresh(pdr)\n}\n";
    let mut staying = founded(policy);
    let mut advancing = founded(policy);
    let first = version(&staying);

    // Act: one version stays in `draft` and adds a phase, so its
    // acceptance is written in `draft`; another advances `current` to
    // `pdr`, so its acceptance is written in `pdr`, the phase of the
    // version it accepts.
    write(
        &staying,
        &policy.replace("{ draft, pdr }", "{ draft, pdr, cdr }"),
    );
    let in_draft = staying.accept_part("erin", "phases", stated(&first));
    write(&advancing, &policy.replace("current draft", "current pdr"));
    let in_pdr = advancing.accept_part("erin", "current", stated(&first));

    // Assert
    assert_eq!(in_draft.phase(), Some("draft"));
    assert_eq!(missing(&staying), [unmet("phases", "accept policy")]);
    assert_eq!(in_pdr.phase(), Some("pdr"));
    assert!(is_formal(&advancing));
}

#[test]
fn after_two_branches_the_reviewer_states_which_version_is_replaced_and_none_is_chosen() {
    // Arrange: two formal versions on two branches, merged, and a version
    // in the file that has the changes of both and one more.
    let mut main = founded(FIRST);
    let base = version(&main);
    let mut branch = main.fork();
    write(&main, &FIRST.replace("{ alice }", "{ alice, bob }"));
    main.accept_part("carol", "role:lead", stated(&base));
    let of_main = version(&main);
    write(&branch, &FIRST.replace("current draft", "current pdr"));
    branch.accept_part("carol", "current", stated(&base));
    let of_the_branch = version(&branch);
    main.merge(&branch);
    write(
        &main,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("current draft", "current pdr")
            .replace("{ carol }", "{ carol, dave }"),
    );
    let accept = |main: &mut Project, reviewer: &str, replaced: &str| {
        main.accept_part(reviewer, "role:chief", stated(replaced))
    };

    // Act: the new change is accepted to replace the version of each
    // branch, by the chief of each; and then to replace the version the
    // branches parted from.
    let reported_before = named(&main);
    let naming_main = accept(&mut main, "carol", &of_main);
    let after_main = not_formal(&main).replacing;
    let naming_the_branch = accept(&mut main, "dave", &of_the_branch);
    let after_the_branch = named(&main);
    let naming_the_base = accept(&mut main, "erin", &base);
    let by_no_chief = is_formal(&main);
    main.apply_on_part(
        "carol",
        PartOperation::Accept {
            part: "role:chief".to_owned(),
            comment: Some("to replace the version both branches replaced".to_owned()),
        },
        stated(&base),
    )
    .expect("a further acceptance that says why is recorded");

    // Assert: before, the report lists the one version the acceptances of
    // the changed parts name, and neither version of a branch: nothing
    // finds those.
    assert_eq!(reported_before, [Some(base.clone())]);
    // Each record names the version stated. The chief's acceptance meets
    // the rule of the version of main, and the version in the file is
    // still not formal: to replace that one it lacks the acceptance of
    // the part the other branch changed, which names the base.
    assert_eq!(naming_main.policy_hash(), Some(of_main.as_str()));
    assert_eq!(
        after_main,
        [
            lacking(Some(&base), &[unmet("role:chief", "accept policy")]),
            lacking(Some(&of_main), &[unmet("current", "accept policy")]),
        ]
    );
    assert_eq!(
        naming_the_branch.policy_hash(),
        Some(of_the_branch.as_str())
    );
    assert_eq!(
        after_the_branch,
        [Some(base.clone()), Some(of_main), Some(of_the_branch)]
    );
    // Under the base, every changed part has its acceptance once the
    // chief of the base gives the last one.
    assert_eq!(naming_the_base.policy_hash(), Some(base.as_str()));
    assert!(!by_no_chief);
    assert!(is_formal(&main));
}

#[test]
fn a_record_that_states_a_version_that_is_not_formal_is_refused() {
    // Arrange: a first version no one has accepted yet; then it is formal,
    // and a second is in the file. A third version is stored and never
    // formal.
    let mut project = project(FIRST);
    let first = project.policy_version();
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
    let while_none_is_formal = accept(&mut project, "list", Replaced::Version(first));
    project.found_policy("founder");
    let never_formal = FIRST.replace("{ alice }", "{ mallory }");
    write(&project, &never_formal);
    let stored = project.policy_version();
    project.accept("erin", "root");
    project.accept_part("erin", "role:lead", Replaced::Version(first));
    write(&project, &FIRST.replace("{ alice }", "{ alice, bob }"));
    let second = project.policy_version();
    let before = project.all_records();
    let of_itself = accept(&mut project, "role:lead", Replaced::Version(second));
    let of_a_stored_one = accept(&mut project, "role:lead", Replaced::Version(stored));
    let hold_naming_it = project.apply_on_part(
        "carol",
        PartOperation::Hold {
            part: "role:lead".to_owned(),
            comment: Some("not yet".to_owned()),
        },
        Replaced::Version(stored),
    );
    let untouched = project.all_records() == before;
    let of_the_first = accept(&mut project, "role:lead", Replaced::Version(first));

    // Assert: the error names the version stated, and nothing is written.
    let refused = |result: &Result<PartRecord, DecideError>, stated: inka_core::hash::ViewHash| {
        matches!(
            result,
            Err(DecideError::ReplacedVersionNotFormal { version }) if *version == stated
        )
    };
    assert!(
        refused(&while_none_is_formal, first),
        "{while_none_is_formal:?}"
    );
    assert!(refused(&of_itself, second), "{of_itself:?}");
    assert!(refused(&of_a_stored_one, stored), "{of_a_stored_one:?}");
    assert!(refused(&hold_naming_it, stored), "{hold_naming_it:?}");
    assert_eq!(
        of_itself.expect_err("refused").to_string(),
        format!(
            "the policy in the file cannot replace {second}: it is not a formal version of the \
             policy"
        )
    );
    assert!(untouched);
    let of_the_first = of_the_first.expect("a formal version is stated");
    assert_eq!(of_the_first.policy_hash(), Some(first.to_string().as_str()));
    assert!(is_formal(&project));
}

#[test]
fn a_version_is_formal_by_the_rules_of_the_version_its_records_state_and_no_other() {
    // Arrange: carol is the chief of the first version. The second makes
    // dave the chief in her place, and is formal. The policy in the file
    // then changes the lead.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &FIRST.replace("{ carol }", "{ dave }"));
    project.accept_part("carol", "role:chief", stated(&first));
    let second = version(&project);
    let third = FIRST
        .replace("{ carol }", "{ dave }")
        .replace("{ alice }", "{ bob }");
    write(&project, &third);
    let mut elsewhere = project.fork();

    // Act: dave, the chief of the second version alone, accepts the
    // change, stating the first version. The record is written: the
    // version it states is formal, and whether it was the one to state is
    // asked by the check against the history.
    let by_dave = project.accept_part("dave", "role:lead", stated(&first));
    let under_the_first = not_formal(&project).replacing;
    // Then he accepts it again, stating the second.
    project
        .apply_on_part(
            "dave",
            PartOperation::Accept {
                part: "role:lead".to_owned(),
                comment: Some("to replace the second version".to_owned()),
            },
            stated(&second),
        )
        .expect("a further acceptance that says why is recorded");
    // Elsewhere carol, who has left the role, accepts it, stating the
    // first version, in which she was the chief.
    let by_carol = elsewhere.accept_part("carol", "role:lead", stated(&first));

    // Assert: his acceptance names the first version, whose rule asks for
    // its own chief, and counts for nothing to replace it; stating the
    // second, whose chief he is, it makes the version formal.
    assert_eq!(by_dave.policy_hash(), Some(first.as_str()));
    assert_eq!(
        under_the_first,
        [lacking(
            Some(&first),
            &[unmet("role:lead", "accept policy")]
        )]
    );
    assert!(is_formal(&project));
    // Hers meets the rule of the version it states, and the version is
    // formal by it: nothing here says the first was not the one to
    // replace.
    assert_eq!(by_carol.policy_hash(), Some(first.as_str()));
    assert!(is_formal(&elsewhere));
}

#[test]
fn a_version_named_as_replaced_that_a_hold_keeps_out_is_reported_with_the_hold() {
    // Arrange: a first version, a second that changes the lead and is
    // formal, and a third that advances the phase, accepted to replace
    // the second.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);
    let third = second().replace("current draft", "current pdr");
    write(&project, &third);
    project.accept_part("carol", "current", stated(&of_the_second));
    let adopted = is_formal(&project);

    // Act: `current` as the first and the second have it is held, the hold
    // naming the first version: the second is kept out, and the third,
    // which does not have the part so, rests on the second.
    write(&project, FIRST);
    let hold = hold_formal(&mut project, "erin", "current");
    write(&project, &third);
    let reported = not_formal(&project);

    // Assert: the hold is on no part of the version in the file, and is
    // named where it stands in the way. The first version, which the
    // acceptance of the lead names, is reported as any version named is.
    let keeping_it_out = PartHold {
        id: hold.id().to_string(),
        part: "current".to_owned(),
        by: inka_core::judge::Judge {
            reviewer: "erin".to_owned(),
            display_name: None,
            frontend: Frontend::Review,
        },
        comment: "not yet".to_owned(),
    };
    assert!(adopted);
    assert_eq!(
        reported,
        NotFormal {
            version: version(&project),
            replacing: vec![
                lacking(Some(&first), &[unmet("current", "accept policy")]),
                Replacing {
                    replaces: Some(of_the_second.clone()),
                    formal: false,
                    kept_out_by: vec![keeping_it_out],
                    kept_out_through: Vec::new(),
                    missing: Vec::new(),
                },
            ],
            holds: Vec::new(),
        }
    );
    assert_eq!(
        not_formal_lines(&reported)[3..],
        [
            format!("  to replace {of_the_second}: that version is not formal, kept out by:"),
            "    current: on hold by ? erin in inka review: not yet".to_owned(),
        ]
    );
}

/// The hold on a part `hold`, placed by erin in `inka review`, as the
/// evaluation reports it.
fn reported_hold(hold: &PartRecord) -> PartHold {
    PartHold {
        id: hold.id().to_string(),
        part: hold.part().to_string(),
        by: inka_core::judge::Judge {
            reviewer: "erin".to_owned(),
            display_name: None,
            frontend: Frontend::Review,
        },
        comment: "not yet".to_owned(),
    }
}

/// What the policy in the file says of `replaces`, a version its
/// acceptances name as the one replaced.
fn said_of(not_formal: &NotFormal, replaces: &str) -> Replacing {
    not_formal
        .replacing
        .iter()
        .find(|replacing| replacing.replaces.as_deref() == Some(replaces))
        .expect("the version is named as replaced")
        .clone()
}

#[test]
fn a_hold_that_keeps_out_a_version_the_version_named_rests_on_is_reported_through_that_one() {
    // Arrange: a first version, a second that changes the lead, a third
    // that advances the phase and a fourth that adds a chief, each formal
    // and accepted to replace the one before.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);
    let third = second().replace("current draft", "current pdr");
    write(&project, &third);
    project.accept_part("carol", "current", stated(&of_the_second));
    let of_the_third = version(&project);
    let fourth = third.replace("{ carol }", "{ carol, dave }");
    write(&project, &fourth);
    project.accept_part("carol", "role:chief", stated(&of_the_third));
    let adopted = is_formal(&project);

    // Act: `current` as the first and the second have it is held, the hold
    // naming the first version. The second is kept out; the third and the
    // fourth do not have the part so, and rest on the second.
    write(&project, FIRST);
    let hold = hold_formal(&mut project, "erin", "current");
    write(&project, &fourth);
    let reported = not_formal(&project);
    let lines = not_formal_lines(&reported);
    release_part(&mut project, "frank", &hold, stated(&first));
    let released = is_formal(&project);

    // Assert: the hold is on no part of the third version, which the
    // acceptance of the chief names, and is listed under the second, the
    // version it keeps out; of the second itself it is listed as a hold on
    // its own parts. Nothing is on a part of the version in the file.
    assert!(adopted);
    assert_eq!(
        said_of(&reported, &of_the_third),
        Replacing {
            replaces: Some(of_the_third.clone()),
            formal: false,
            kept_out_by: Vec::new(),
            kept_out_through: vec![KeptOutThrough {
                version: of_the_second.clone(),
                holds: vec![reported_hold(&hold)],
            }],
            missing: Vec::new(),
        }
    );
    assert_eq!(
        said_of(&reported, &of_the_second),
        Replacing {
            replaces: Some(of_the_second.clone()),
            formal: false,
            kept_out_by: vec![reported_hold(&hold)],
            kept_out_through: Vec::new(),
            missing: Vec::new(),
        }
    );
    assert_eq!(reported.holds, []);
    let at = lines
        .iter()
        .position(|line| line.starts_with(&format!("  to replace {of_the_third}")))
        .expect("the third version is named");
    assert_eq!(
        lines[at..],
        [
            format!("  to replace {of_the_third}: that version is not formal, kept out by:"),
            format!("    through {of_the_second}, a version it rests on:"),
            "      current: on hold by ? erin in inka review: not yet".to_owned(),
        ]
    );
    // Releasing that hold alone makes the version in the file formal
    // again, with no further acceptance.
    assert!(released);
}

#[test]
fn a_hold_on_a_version_that_a_formal_version_replaced_is_not_reported_through_the_formal_one() {
    // Arrange: a first version and a second that changes the lead. A
    // third advances the phase, its change accepted to replace the second
    // and, on another branch, to replace the first. A fourth adds a chief and a fifth a phase,
    // each accepted to replace the one before.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);
    let third = second().replace("current draft", "current pdr");
    write(&project, &third);
    let mut elsewhere = project.fork();
    project.accept_part("carol", "current", stated(&of_the_second));
    elsewhere.accept_part("carol", "current", stated(&first));
    project.merge(&elsewhere);
    let of_the_third = version(&project);
    let fourth = third.replace("{ carol }", "{ carol, dave }");
    write(&project, &fourth);
    project.accept_part("carol", "role:chief", stated(&of_the_third));
    let of_the_fourth = version(&project);
    let fifth = fourth.replace("{ draft, pdr }", "{ draft, pdr, cdr }");
    write(&project, &fifth);
    project.accept_part("carol", "phases", stated(&of_the_fourth));
    let adopted = is_formal(&project);

    // Act: `current` as the first and the second have it is held, the hold
    // naming the first: the second is kept out, and the third stays formal,
    // replacing the first. On another branch, which adds the same chief to
    // the first version, the chiefs as the fourth and the fifth have them
    // are held, the hold naming the first: both are kept out.
    write(&project, FIRST);
    hold_formal(&mut project, "erin", "current");
    write(&project, &third);
    let the_third_stays = is_formal(&project);
    let mut branch = project.fork();
    write(&branch, &FIRST.replace("{ carol }", "{ carol, dave }"));
    let on_the_chiefs = hold_part(&mut branch, "erin", "role:chief", stated(&first));
    project.merge(&branch);
    write(&project, &fifth);
    let reported = not_formal(&project);

    // Assert: the fourth version rests on the third, which is formal, and
    // on the second through it. What keeps the fourth out is the hold on
    // its own part; the hold that keeps the second out does not, and is
    // not listed under it.
    assert!(adopted);
    assert!(the_third_stays);
    assert_eq!(
        said_of(&reported, &of_the_fourth),
        Replacing {
            replaces: Some(of_the_fourth.clone()),
            formal: false,
            kept_out_by: vec![reported_hold(&on_the_chiefs)],
            kept_out_through: Vec::new(),
            missing: Vec::new(),
        }
    );
    assert_eq!(reported.holds, [reported_hold(&on_the_chiefs)]);
}

/// A record on the part `part` of the policy `of`, accepted by `reviewer`
/// to replace `replaces`, written past the rules of recording with the
/// version `of` stored.
fn accept_naming(project: &Project, of: &str, part: &Part, reviewer: &str, replaces: Option<&str>) {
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
        policy_hash: replaces.map(str::to_owned),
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
    accept_naming(&project, one, &lead, "erin", Some(&of_other));
    accept_naming(&project, other, &lead, "frank", Some(&of_one));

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
    let hold = |id: &str, part: &str, comment: &str| PartHold {
        id: id.to_owned(),
        part: part.to_owned(),
        by: inka_core::judge::Judge {
            reviewer: "erin".to_owned(),
            display_name: None,
            frontend: Frontend::Review,
        },
        comment: comment.to_owned(),
    };
    let not_formal = NotFormal {
        version: "sha256:aa".to_owned(),
        replacing: vec![
            lacking(
                Some("sha256:bb"),
                &[
                    (
                        "role:chief".to_owned(),
                        vec![
                            "accept policy".to_owned(),
                            "accept policy role *".to_owned(),
                        ],
                    ),
                    unaccepted("current"),
                ],
            ),
            lacking(None, &[]),
            Replacing {
                replaces: Some("sha256:dd".to_owned()),
                formal: false,
                kept_out_by: vec![hold("sha256:ee", "phases", "wait for the board")],
                kept_out_through: vec![KeptOutThrough {
                    version: "sha256:99".to_owned(),
                    holds: vec![hold("sha256:98", "current", "not before the review")],
                }],
                missing: Vec::new(),
            },
            Replacing {
                replaces: Some("sha256:ff".to_owned()),
                formal: false,
                kept_out_by: Vec::new(),
                kept_out_through: Vec::new(),
                missing: Vec::new(),
            },
        ],
        holds: vec![hold("sha256:cc", "list", "a rule is missing")],
    };
    let unnamed = NotFormal {
        version: "sha256:aa".to_owned(),
        replacing: Vec::new(),
        holds: Vec::new(),
    };

    // Act
    let lines = not_formal_lines(&not_formal);
    let lines_unnamed = not_formal_lines(&unnamed);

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
            "  to replace sha256:dd: that version is not formal, kept out by:",
            "    phases: on hold by ? erin in inka review: wait for the board",
            "    through sha256:99, a version it rests on:",
            "      current: on hold by ? erin in inka review: not before the review",
            "  to replace sha256:ff: that version is not formal",
            "  list: on hold by ? erin in inka review: a rule is missing",
        ]
    );
    assert_eq!(
        lines_unnamed,
        [
            "the policy is not accepted: its version sha256:aa is not formal",
            "  no acceptance of a part names a version to replace yet",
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
    assert!(!is_formal(&project));

    // Act: carol's acceptance spells the replaced version in uppercase.
    let lead = Part::Role("lead".to_owned());
    accept_naming(
        &project,
        &edited,
        &lead,
        "carol",
        Some(&in_uppercase(&replaced)),
    );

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
    let first = version(&project);
    write(
        &project,
        &CHIEF_RELEASES.replace("{ carol }", "{ carol, bob }"),
    );
    project.accept_part("carol", "role:chief", stated(&first));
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
    let first = version(&project);
    write(&project, CHIEF_RELEASES);
    project.accept_part("carol", "role:chief", stated(&first));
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
    main.accept_part("carol", "role:lead", stated(&base));
    let main_version = version(&main);
    main.accept("bob", "cell");
    let hold_on_main = hold_formal(&mut main, "erin", "phases");
    write(&branch, &on_the_branch);
    branch.accept_part("carol", "current", stated(&base));
    let branch_version = version(&branch);
    let hold_on_the_branch = hold_formal(&mut branch, "frank", "phases");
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
    release_part(&mut main, "gina", &hold_on_the_branch, stated(&base));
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
    let replacing_the_base = vec![lacking(Some(&base), &[])];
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
fn a_part_taken_back_as_an_earlier_version_had_it_is_accepted_to_replace_the_version_stated() {
    // Arrange: a first version, and a second that changes the role `lead`.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);

    // Act: a third version takes the role back as the first had it, and
    // changes `current`; the chief accepts the role, and then `current`,
    // stating the second version.
    let third = FIRST.replace("current draft", "current pdr");
    write(&project, &third);
    let taken_back = project.accept_part("carol", "role:lead", stated(&of_the_second));
    let meanwhile = not_formal(&project).replacing;
    project.accept_part("carol", "current", stated(&of_the_second));
    let adopted = is_formal(&project);
    // A hold that names the first version, to see what it lets stay.
    write(&project, FIRST);
    let the_first_stays = is_formal(&project);
    hold_formal(&mut project, "erin", "phases");
    write(&project, &second());
    let the_second_under_the_hold = not_formal(&project);

    // Assert: the acceptance of the role taken back names the second
    // version. It is also on a part of the first, and neither makes the
    // first replace the second nor is reported as naming no version: what
    // the third lacks is said of the second alone.
    assert_eq!(taken_back.policy_hash(), Some(of_the_second.as_str()));
    assert_eq!(
        meanwhile,
        [lacking(
            Some(&of_the_second),
            &[unmet("current", "accept policy")]
        )]
    );
    assert!(adopted);
    assert!(the_first_stays);
    // The first does not rest on the second for it: a hold that names the
    // first keeps the second out.
    assert_eq!(the_second_under_the_hold.holds.len(), 1);
}

#[test]
fn a_record_written_by_hand_that_turns_two_versions_round_changes_nothing() {
    // Arrange: a first version and a second, and an edit of the second
    // that someone who is not the chief has accepted to replace it.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);
    let edited = FIRST.replace("{ alice }", "{ dave }");
    write(&project, &edited);
    project.accept_part("erin", "role:lead", stated(&of_the_second));
    let before = not_formal(&project);
    // A hold that names the first version, to see what it lets stay.
    write(&project, FIRST);
    let hold = hold_formal(&mut project, "erin", "phases");
    write(&project, &second());
    let kept_out_before = not_formal(&project).holds.len();
    release_part(&mut project, "erin", &hold, stated(&first));

    // Act: the chief of the second version accepts the role `lead` as the
    // first version has it, naming the second: the first would replace
    // the second, which replaced it.
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, FIRST, &lead, "carol", Some(&of_the_second));

    // Assert: both stay formal, and what the edit lacks is as before.
    write(&project, FIRST);
    assert!(is_formal(&project));
    write(&project, &second());
    assert!(is_formal(&project));
    write(&project, &edited);
    assert_eq!(not_formal(&project), before);
    assert_eq!(
        before.replacing,
        [lacking(
            Some(&of_the_second),
            &[unmet("role:lead", "accept policy")]
        )]
    );
    // Nor does the second version become one the first rests on: a hold
    // that names the first still keeps the second out.
    write(&project, FIRST);
    hold_formal(&mut project, "frank", "phases");
    write(&project, &second());
    assert_eq!(kept_out_before, 1);
    assert_eq!(not_formal(&project).holds.len(), 1);
}

#[test]
fn where_formal_versions_name_each_other_beside_an_unrelated_one_nothing_is_chosen() {
    // Arrange: a first version; a second that replaces it, and that an
    // acceptance written by hand also accepts under no policy; an
    // acceptance of the role as the first has it, written by hand, that
    // names the second: each names the other, and each is formal without
    // it. And a third formal version that names neither, accepted under
    // no policy.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let of_the_second = version(&project);
    let lead = Part::Role("lead".to_owned());
    accept_naming(&project, &second(), &lead, "erin", None);
    accept_naming(&project, FIRST, &lead, "carol", Some(&of_the_second));
    write(&project, &FIRST.replace("{ alice }", "{ zed }"));
    project.accept_part("zed", "role:lead", Replaced::None);
    let unrelated = version(&project);
    let all_formal = [FIRST.to_owned(), second()].iter().all(|text| {
        write(&project, text);
        is_formal(&project)
    }) && {
        write(&project, &FIRST.replace("{ alice }", "{ zed }"));
        is_formal(&project)
    };
    write(&project, &FIRST.replace("{ alice }", "{ dave }"));

    // Act: no acceptance of the changed part yet; then one that states
    // each formal version in turn, by someone who is the chief of none;
    // then the chief's, stating the unrelated one.
    let unnamed = not_formal(&project);
    let stating = [&first, &of_the_second, &unrelated];
    let recorded: Vec<PartRecord> = ["erin", "frank", "gina"]
        .iter()
        .zip(stating)
        .map(|(reviewer, version)| project.accept_part(reviewer, "role:lead", stated(version)))
        .collect();
    let reported = not_formal(&project).replacing;
    let by_the_chief = project.accept_part("carol", "role:lead", stated(&unrelated));

    // Assert: three versions are formal, and none is put forward as the
    // one replaced, nor is no version.
    assert!(all_formal);
    assert_eq!(unnamed.replacing, []);
    // Each record names the version stated, and the report lists those,
    // in record order, each with what its own rules still ask.
    let named: Vec<Option<&str>> = recorded.iter().map(PartRecord::policy_hash).collect();
    assert_eq!(
        named,
        [
            Some(first.as_str()),
            Some(of_the_second.as_str()),
            Some(unrelated.as_str())
        ]
    );
    let lacks = [unmet("role:lead", "accept policy")];
    assert_eq!(
        reported,
        [
            lacking(Some(&first), &lacks),
            lacking(Some(&of_the_second), &lacks),
            lacking(Some(&unrelated), &lacks),
        ]
    );
    assert_eq!(by_the_chief.policy_hash(), Some(unrelated.as_str()));
    assert!(is_formal(&project));
}

#[test]
fn a_page_computed_from_the_files_of_a_project_reads_its_formal_policy_as_the_disk_does() {
    use inka_core::files;
    use inka_core::identity::Issuers;
    use inka_core::queue::QueueChoice;
    use inka_core::storage::WorkingTree;

    // Arrange: a first version, and the version in the file, which changes
    // the role `lead` and is formal by an acceptance that names the first:
    // the rule that acceptance is counted under is read from the first,
    // which is in the store alone.
    let mut project = founded(FIRST);
    let first = version(&project);
    write(&project, &second());
    project.accept_part("carol", "role:lead", stated(&first));
    let dir = project.dir.path();
    let stored = format!(
        "records/policies/{}.inkapolicy",
        first.trim_start_matches("sha256:")
    );

    // Act: the files a page under `inka serve` is handed, those a page that
    // reads a listing fetches, and the pages computed from the files, from
    // the files without the stored first version, and on the disk.
    let snapshot = files::snapshot(&WorkingTree::new(dir), dir).expect("the project reads");
    let listed: Vec<String> = walked(dir);
    let wanted = files::wanted(snapshot.get("inka.toml").map(Vec::as_slice), &listed)
        .expect("the names resolve");
    let page_of = |files: &files::Files| {
        let page = files::page(files, None, Issuers::shipped(), &QueueChoice::default())
            .expect("paths inside the project");
        serde_json::to_value(page).expect("a page serializes")
    };
    let of_files = page_of(&snapshot);
    let mut without = snapshot.clone();
    without.remove(&stored);
    let without_the_first = page_of(&without);
    let on_disk =
        inka_core::wire::page_chosen(dir, None, Issuers::shipped(), &QueueChoice::default());

    // Assert: the stored version travels with the records, so the policy
    // is formal for the page as it is for `inka eval`; a page that is not
    // handed it does not read the policy as formal.
    assert!(snapshot.contains_key(&stored), "{:?}", snapshot.keys());
    assert_eq!(wanted, snapshot.keys().cloned().collect::<Vec<_>>());
    assert_eq!(
        of_files,
        serde_json::to_value(&on_disk).expect("a page serializes")
    );
    assert_eq!(of_files["kind"], "argument", "{of_files}");
    assert_eq!(
        of_files.get("policy_not_formal"),
        Some(&serde_json::Value::Null),
        "{of_files}"
    );
    assert_eq!(without_the_first["kind"], "argument", "{without_the_first}");
    assert!(
        without_the_first["policy_not_formal"].is_object(),
        "{without_the_first}"
    );
}

/// A working tree whose listing could not find out what the entries
/// `unknown` picks are: a metadata lookup that was refused.
struct KindsUnknown<'a> {
    tree: WorkingTree,
    unknown: &'a dyn Fn(&std::path::Path) -> bool,
}

impl inka_core::storage::ReadText for KindsUnknown<'_> {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        self.tree.read(path)
    }

    fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        use inka_core::storage::EntryKind;
        let mut entries = self.tree.list(dir)?;
        for entry in &mut entries {
            if (self.unknown)(&entry.path) {
                entry.kind = EntryKind::Uninspected(std::io::ErrorKind::PermissionDenied);
            }
        }
        Ok(entries)
    }
}

#[test]
fn a_stored_version_whose_kind_is_unknown_fails_the_snapshot() {
    use inka_core::files;

    // Arrange: a project whose first version is stored, with a file of
    // another extension and a directory beside it.
    let project = founded(FIRST);
    let dir = project.dir.path();
    let policies = dir.join("records/policies");
    fs::write(policies.join("notes.txt"), "").expect("the note writes");
    fs::create_dir(policies.join("nested")).expect("the directory is made");
    fs::write(policies.join("nested/inner.inkapolicy"), FIRST).expect("the file writes");
    let is_version = |path: &std::path::Path| {
        path.parent() == Some(policies.as_path())
            && path.extension().is_some_and(|found| found == "inkapolicy")
    };
    let beside = |path: &std::path::Path| path.starts_with(&policies) && !is_version(path);

    // Act: the listing cannot say what the stored version is, and then
    // what the entries beside it are.
    let of_the_version = files::snapshot(
        &KindsUnknown {
            tree: WorkingTree::new(dir),
            unknown: &is_version,
        },
        dir,
    );
    let of_the_others = files::snapshot(
        &KindsUnknown {
            tree: WorkingTree::new(dir),
            unknown: &beside,
        },
        dir,
    );

    // Assert: a version that may be there is not passed over, as the
    // project on the disk does not load without it; what the snapshot never
    // reads is left out whatever it is.
    let failure = of_the_version.expect_err("a stored version that cannot be inspected");
    assert!(
        std::path::Path::new(&failure.path).starts_with(&policies)
            && failure.path.ends_with(".inkapolicy"),
        "{failure}"
    );
    let handed = of_the_others.expect("the project reads");
    let stored: Vec<&String> = handed
        .keys()
        .filter(|name| name.starts_with("records/policies/"))
        .collect();
    assert_eq!(stored.len(), 1, "{stored:?}");
}

/// Every file under `dir`, relative to it and written with `/`, as the
/// tree of a commit lists them.
fn walked(dir: &std::path::Path) -> Vec<String> {
    fn below(root: &std::path::Path, dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).expect("the directory lists") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                below(root, &path, found);
            } else {
                let relative = path.strip_prefix(root).expect("under the root");
                found.push(
                    relative
                        .components()
                        .map(|name| name.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    let mut found = Vec::new();
    below(dir, dir, &mut found);
    found.sort();
    found
}

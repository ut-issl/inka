//! The review of the parts of a policy
//! (`docs/en/design/policy-language.md` → Reviewing the policy, Where):
//! which version the store puts forward as the one replaced, and, once one
//! is stated, the parts that changed against it, with what their
//! acceptances lack, the reviewer's own judgement, and what a rule changes.

use std::fs;

use inka_core::counting::Reviewing;
use inka_core::lines::{LineChange, LineDifference};
use inka_core::policy::effect::RuleChange;
use inka_core::policy::formal::MissingPart;
use inka_core::policy::review::{
    Choice, PartChange, PolicyReview, Proposal, ReviewError, proposal, review,
};
use inka_core::record::node::Label;
use inka_core::recording::{PartOperation, Replaced};

mod common;
use common::project::Project;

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

/// `carol` is the chief, who accepts every part of the policy, and `alice`
/// the lead, who accepts the fiats.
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

/// Every part of `FIRST`, in canonical order.
const PARTS: [&str; 7] = [
    "role:chief",
    "role:lead",
    "phases",
    "current",
    "rule:accept fiat *",
    "rule:accept policy",
    "list",
];

/// A project with `ARGUMENT` and the policy `policy`, which no
/// one has accepted.
fn project(policy: &str) -> Project {
    let project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    write(&project, policy);
    project
}

/// A project whose policy `FIRST` is formal as a first version.
fn founded() -> Project {
    let mut project = project(FIRST);
    project.found_policy("founder");
    project
}

fn write(project: &Project, policy: &str) {
    fs::write(project.dir.path().join("project.inkapolicy"), policy).expect("the policy writes");
}

fn version(project: &Project) -> String {
    project.policy_version().to_string()
}

fn stated(version: &str) -> Replaced {
    Replaced::Version(version.parse().expect("a hash"))
}

fn proposed(project: &Project) -> Proposal {
    proposal(&project.argument(), &project.all_records()).expect("the project has a policy")
}

/// The review of the policy of `project` to replace `replaced`, for
/// `reviewer`.
fn reviewed(project: &Project, replaced: Replaced, reviewer: &str) -> PolicyReview {
    review(
        &project.argument(),
        &project.all_records(),
        replaced,
        Some(Reviewing::unsigned(reviewer)),
    )
    .expect("the parts are reviewed")
}

fn names(review: &PolicyReview) -> Vec<&str> {
    review.parts.iter().map(|part| part.part.as_str()).collect()
}

fn unmet(part: &str, rules: &[&str]) -> MissingPart {
    MissingPart {
        part: part.to_owned(),
        rules: rules.iter().map(|rule| (*rule).to_owned()).collect(),
        eval_clean: false,
    }
}

#[test]
fn a_first_version_replaces_no_version_and_lists_every_part_as_added() {
    // Arrange
    let project = project(FIRST);

    // Act
    let proposal = proposed(&project);
    let review = reviewed(&project, Replaced::None, "carol");

    // Assert: no version is formal, so no version is put forward.
    assert_eq!(
        proposal,
        Proposal {
            version: version(&project),
            formal: false,
            named: Vec::new(),
            candidates: Vec::new(),
            any_formal: false,
            proposed: Some(Choice::NoVersion),
        }
    );
    assert!(!review.formal);
    assert_eq!(review.replaced, Some(Choice::NoVersion));
    assert_eq!(names(&review), PARTS);
    for part in &review.parts {
        assert_eq!(part.change, PartChange::Added, "{}", part.part);
        assert_eq!(part.before, None, "{}", part.part);
        assert_eq!(part.missing, Some(unmet(&part.part, &[])), "{}", part.part);
        assert_eq!(part.own, None, "{}", part.part);
    }
    // An added part is compared against nothing: each line is new.
    let LineDifference::Lines { lines } = &review.parts[0].difference else {
        panic!("a short text is compared");
    };
    assert!(lines.iter().all(|line| line.change == LineChange::Added));
    // Every rule is added, and asks something else than the built-in
    // requirement of the node it selects.
    let rule = &review.parts[4];
    assert_eq!(rule.effects.len(), 1);
    assert_eq!(rule.effects[0].change, RuleChange::Added);
    assert_eq!(rule.effects[0].selects, ["cell"]);
    assert_eq!(rule.effects[0].changed.len(), 1);
    assert_eq!(review.parts[0].effects, Vec::new());
}

#[test]
fn a_changed_rule_is_the_one_part_listed_with_its_difference_and_its_effect() {
    // Arrange: a formal version, and an edit of the body of one rule.
    let project = founded();
    let base = version(&project);
    write(&project, &FIRST.replace("role(lead)", "any(2)"));

    // Act
    let proposal = proposed(&project);
    let review = reviewed(&project, stated(&base), "carol");

    // Assert: the one formal version that is not replaced is put forward.
    assert_eq!(proposal.candidates, std::slice::from_ref(&base));
    assert_eq!(proposal.named, []);
    assert!(proposal.any_formal);
    assert_eq!(proposal.proposed, Some(Choice::Version(base.clone())));
    assert_eq!(review.replaced, Some(Choice::Version(base)));
    assert_eq!(names(&review), ["rule:accept fiat *"]);
    let part = &review.parts[0];
    assert_eq!(part.change, PartChange::Changed);
    assert_eq!(
        part.before.as_deref(),
        Some("accept fiat * {\n    require: role(lead, 1)\n}\n")
    );
    assert_eq!(part.after, "accept fiat * {\n    require: any(2)\n}\n");
    let LineDifference::Lines { lines } = &part.difference else {
        panic!("a short text is compared");
    };
    let changes: Vec<LineChange> = lines.iter().map(|line| line.change).collect();
    assert_eq!(
        changes,
        [
            LineChange::Kept,
            LineChange::Removed,
            LineChange::Added,
            LineChange::Kept
        ]
    );
    // The rule of the replaced version on the parts is not met yet.
    assert_eq!(
        part.missing,
        Some(unmet("rule:accept fiat *", &["accept policy"]))
    );
    assert_eq!(part.effects.len(), 1);
    assert_eq!(part.effects[0].change, RuleChange::Changed);
    assert_eq!(part.effects[0].changed[0].id, "cell");
}

#[test]
fn an_added_rule_changes_the_list_and_a_removed_one_is_shown_under_it() {
    // Arrange
    let project = founded();
    let base = version(&project);

    // Act: a rule is added; then, in its place, one is removed.
    let added = format!("{FIRST}\naccept structure * {{\n    require: any(1)\n}}\n");
    write(&project, &added);
    let with_one_more = reviewed(&project, stated(&base), "carol");
    let (kept, _) = FIRST.split_once("accept fiat").expect("the rule");
    write(&project, kept);
    let with_one_less = reviewed(&project, stated(&base), "carol");

    // Assert: the new rule is a part of its own, and the list changed.
    assert_eq!(names(&with_one_more), ["rule:accept structure *", "list"]);
    assert_eq!(with_one_more.parts[0].change, PartChange::Added);
    assert_eq!(with_one_more.parts[1].change, PartChange::Changed);
    assert_eq!(with_one_more.parts[1].effects, Vec::new());
    // A removed rule has no part in the file: the list alone changed, and
    // what the rule asked is shown under it.
    assert_eq!(names(&with_one_less), ["list"]);
    let effects = &with_one_less.parts[0].effects;
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].change, RuleChange::Removed);
    assert_eq!(effects[0].heading, "accept fiat *");
    assert_eq!(effects[0].selects, ["cell"]);
    assert_eq!(effects[0].changed.len(), 1);
    assert_eq!(effects[0].changed[0].after, Vec::new());
}

#[test]
fn a_rule_that_is_the_same_and_asks_something_else_is_shown_under_current() {
    // Arrange: a rule that holds from `pdr` on, in a formal version.
    let timed = FIRST.replace("accept fiat * {", "accept fiat * when phase >= pdr {");
    let mut project = project(&timed);
    project.found_policy("founder");
    let base = version(&project);

    // Act: `current` moves to `pdr`.
    write(&project, &timed.replace("current draft", "current pdr"));
    let review = reviewed(&project, stated(&base), "carol");

    // Assert: `current` is the one part that changed, and the rule whose
    // `when` holds now is shown with it.
    assert_eq!(names(&review), ["current"]);
    let effects = &review.parts[0].effects;
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].change, RuleChange::Same);
    assert_eq!(effects[0].heading, "accept fiat * when phase >= pdr");
    assert_eq!(effects[0].changed[0].before, Vec::new());
    assert_eq!(effects[0].changed[0].after.len(), 1);
}

#[test]
fn a_rule_that_asks_something_else_while_current_is_the_same_is_shown_under_phases() {
    // Arrange: a rule that holds from `pdr` on, in a formal version whose
    // `current` is `draft`, before `pdr`.
    let timed = FIRST.replace("accept fiat * {", "accept fiat * when phase >= pdr {");
    let mut project = project(&timed);
    project.found_policy("founder");
    let base = version(&project);

    // Act: the order of the phases is turned, and `current` stays: `draft`
    // now comes after `pdr`.
    write(
        &project,
        &timed.replace("phases { draft, pdr }", "phases { pdr, draft }"),
    );
    let review = reviewed(&project, stated(&base), "carol");

    // Assert: `phases` is the one part that changed, and the rule whose
    // `when` holds now is shown with it, with the node it now asks of.
    assert_eq!(names(&review), ["phases"]);
    let effects = &review.parts[0].effects;
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].change, RuleChange::Same);
    assert_eq!(effects[0].heading, "accept fiat * when phase >= pdr");
    assert_eq!(effects[0].changed.len(), 1);
    assert_eq!(effects[0].changed[0].id, "cell");
    assert_eq!(effects[0].changed[0].before, Vec::new());
    assert_eq!(effects[0].changed[0].after.len(), 1);
}

#[test]
fn what_a_part_lacks_and_the_reviewers_own_judgement_follow_the_records() {
    // Arrange: two parts changed.
    let mut project = founded();
    let base = version(&project);
    write(
        &project,
        &FIRST
            .replace("{ alice }", "{ alice, bob }")
            .replace("current draft", "current pdr"),
    );
    let before = reviewed(&project, stated(&base), "carol");

    // Act: the chief accepts one of them, and another reviewer holds it.
    project.accept_part("carol", "role:lead", stated(&base));
    project
        .apply_on_part(
            "erin",
            PartOperation::Hold {
                part: "role:lead".to_owned(),
                comment: Some("why bob?".to_owned()),
            },
            stated(&base),
        )
        .expect("the hold is recorded");
    let for_carol = reviewed(&project, stated(&base), "carol");
    let for_erin = reviewed(&project, stated(&base), "erin");
    // A judgement that names another version is not one on this change.
    let under_none = reviewed(&project, Replaced::None, "carol");

    // Assert
    assert_eq!(names(&before), ["role:lead", "current"]);
    assert_eq!(
        before.parts[0].missing,
        Some(unmet("role:lead", &["accept policy"]))
    );
    assert_eq!(before.parts[0].own, None);
    assert_eq!(for_carol.parts[0].missing, None);
    assert_eq!(for_carol.parts[0].own, Some(Label::Accept));
    assert_eq!(
        for_carol.parts[1].missing,
        Some(unmet("current", &["accept policy"]))
    );
    assert_eq!(for_carol.parts[1].own, None);
    assert_eq!(for_erin.parts[0].own, Some(Label::Hold));
    // The hold in force is given with the review, to whoever reads it.
    assert_eq!(for_carol.holds.len(), 1);
    assert_eq!(for_carol.holds[0].part, "role:lead");
    assert_eq!(for_carol.abstained, Vec::<String>::new());
    assert!(for_carol.not_formal.is_some());
    assert_eq!(names(&under_none), PARTS);
    assert_eq!(under_none.parts[1].own, None);
}

#[test]
fn an_abstain_on_a_hold_is_the_reviewers_answer_to_it() {
    // Arrange: a hold on a part of a formal version.
    let mut project = founded();
    let hold = project
        .apply_on_part(
            "erin",
            PartOperation::Hold {
                part: "phases".to_owned(),
                comment: Some("one more phase".to_owned()),
            },
            Replaced::None,
        )
        .expect("the hold is recorded");

    // Act
    project
        .apply_on_part(
            "carol",
            PartOperation::AbstainOnHold {
                hold: hold.id(),
                comment: None,
            },
            Replaced::None,
        )
        .expect("the abstain is recorded");
    let for_carol = reviewed(&project, Replaced::None, "carol");
    let for_alice = reviewed(&project, Replaced::None, "alice");

    // Assert: the version is formal, so no part is listed, and the hold is.
    assert!(for_carol.formal);
    assert_eq!(for_carol.replaced, None);
    assert_eq!(for_carol.parts, Vec::new());
    assert_eq!(for_carol.holds.len(), 1);
    assert_eq!(for_carol.abstained, [hold.id().to_string()]);
    assert_eq!(for_alice.abstained, Vec::<String>::new());
    assert!(proposed(&project).formal);
}

#[test]
fn of_two_candidates_none_is_put_forward_until_an_acceptance_names_one() {
    // Arrange: two formal versions on two branches, merged, and a version
    // in the file that has the changes of both and one more.
    let mut main = founded();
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

    // Act
    let open = proposed(&main);
    main.accept_part("carol", "role:chief", stated(&of_the_branch));
    let named = proposed(&main);
    let against_the_branch = reviewed(&main, stated(&of_the_branch), "carol");

    // Assert: both versions are in force, and the store does not say which
    // the change was made on.
    let mut candidates = open.candidates.clone();
    candidates.sort();
    let mut expected = vec![of_main.clone(), of_the_branch.clone()];
    expected.sort();
    assert_eq!(candidates, expected);
    assert_eq!(open.named, []);
    assert_eq!(open.proposed, None);
    // An acceptance that names one says which.
    assert_eq!(named.named, [Choice::Version(of_the_branch.clone())]);
    assert_eq!(named.proposed, Some(Choice::Version(of_the_branch)));
    assert_eq!(named.candidates.len(), 2);
    // Against the branch, the parts the branch does not have so.
    assert_eq!(names(&against_the_branch), ["role:chief", "role:lead"]);
    assert_eq!(against_the_branch.parts[0].own, Some(Label::Accept));
}

#[test]
fn a_restart_is_never_put_forward() {
    // Arrange: a formal version, and another policy, two parts of which
    // no formal version has, one of them accepted under no policy.
    let mut project = founded();
    let base = version(&project);
    write(
        &project,
        &FIRST
            .replace("{ carol }", "{ dave }")
            .replace("{ alice }", "{ erin }"),
    );
    project.accept_part("dave", "role:chief", Replaced::None);

    // Act
    let proposal = proposed(&project);

    // Assert: the acceptance names no version, which is a restart here,
    // and the choice is left to whoever records.
    assert_eq!(proposal.named, [Choice::NoVersion]);
    assert_eq!(proposal.candidates, [base]);
    assert_eq!(proposal.proposed, None);
}

#[test]
fn a_stated_version_that_is_not_formal_and_a_project_without_a_policy_are_refused() {
    // Arrange: a version that is stored by a record and never became
    // formal, since no chief accepted it; and a hash the store does not
    // have.
    let mut project = founded();
    let base = version(&project);
    write(&project, &FIRST.replace("{ alice }", "{ bob }"));
    let never = version(&project);
    project.accept_part("dave", "role:lead", stated(&base));
    write(&project, &FIRST.replace("{ alice }", "{ erin }"));
    let unknown = format!("sha256:{}", "0".repeat(64));
    let without = Project::new(&[ARGUMENT.to_owned()]);

    // Act
    let refused = |version: &str| {
        review(
            &project.argument(),
            &project.all_records(),
            stated(version),
            None,
        )
    };

    // Assert
    for version in [&never, &unknown] {
        assert_eq!(
            refused(version),
            Err(ReviewError::ReplacedVersionNotFormal {
                version: version.parse().expect("a hash")
            })
        );
    }
    assert_eq!(
        proposal(&without.argument(), &without.all_records()),
        Err(ReviewError::NoPolicy)
    );
    assert_eq!(
        review(
            &without.argument(),
            &without.all_records(),
            Replaced::None,
            None
        ),
        Err(ReviewError::NoPolicy)
    );
}

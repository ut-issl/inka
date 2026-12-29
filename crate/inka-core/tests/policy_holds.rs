//! Holds under the rules of a policy (`docs/en/design/policy-language.md` →
//! Holds): `release` rules say whose releases end a hold, and `hold` rules
//! which holds stop the nodes they select, the registration of a defeater
//! included.

use std::fs;

use inka_core::counting::HoldRuling;
use inka_core::eval::Evaluation;
use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::record::Timestamp;
use inka_core::record::node::{Frontend, Label, Record};
use inka_core::recording;
use inka_core::records::{self, Records};
use inka_core::review::{self, Operation, QueueState, Raise, Reviewer, derive_queue};
use inka_core::sign_again;
use inka_core::storage::WorkingTree;

mod common;
use common::project::{Project, on_hold};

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

/// `ARGUMENT` with `cell` carrying `#thermal` in place of `#power`.
const RETAGGED: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
}

fiat cell #thermal {
    ```
    the cell
    ```
}
";

/// `ARGUMENT` with `doubt` arguing against `root`: a defeater to register.
const ARGUED: &str = "\
objective root {
    ```
    the claim
    ```
    supporters: cell
    defeaters: doubt
}

fiat cell #power {
    ```
    the cell
    ```
}

fiat doubt {
    ```
    the claim is too strong
    ```
}
";

/// The roles and phases every policy here declares: `alice` leads the
/// `#power` nodes, `frank` the `#thermal` ones, and `carol` is the chief.
const DECLARATIONS: &str = "\
role lead for #power { alice }
role thermal for #thermal { frank }
role chief { carol }
phases { draft, pdr }
current pdr
";

/// A project with `argument` and the policy of `DECLARATIONS`
/// and `rules`, made formal as a first version. Nothing is recorded on a
/// node.
fn project(argument: &str, rules: &str) -> Project {
    let mut project = Project::new(&[argument.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        format!("{DECLARATIONS}\n{rules}"),
    )
    .expect("the policy writes");
    project.found_policy("founder");
    project
}

/// A project of `ARGUMENT` and `rules` with every node accepted by `bob`:
/// nothing but the holds a test places stops a node.
fn accepted(rules: &str) -> Project {
    let mut project = project(ARGUMENT, rules);
    project.accept_all("bob");
    project
}

fn device(reviewer: &str, account: &str, seed: u8) -> Device {
    let key = test_issuer::device_key(seed);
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

fn instant(second: u32) -> Timestamp {
    format!("2026-12-07T09:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// `operation`, recorded by `reviewer` signed with `device`.
fn signed(project: &mut Project, device: &Device, operation: Operation, second: u32) -> Record {
    let reviewer = device.signer().reviewer().to_owned();
    let mut written = project
        .apply_signed(&reviewer, Some(device), operation, instant(second))
        .expect("the signed record is written");
    assert_eq!(written.len(), 1);
    written.remove(0)
}

fn release_of(hold: &Record) -> Operation {
    Operation::Release {
        hold: hold.id(),
        comment: Some("no longer an objection".to_owned()),
    }
}

/// Whether the hold `hold` is still listed among the holds in force.
fn in_force(evaluation: &Evaluation, hold: &Record) -> bool {
    let id = hold.id().to_string();
    evaluation.holds.iter().any(|standing| standing.id == id)
}

#[test]
fn under_a_rule_that_allows_only_the_holder_a_release_by_another_leaves_the_hold_in_force() {
    // Arrange
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");

    // Act: dave releases it, then sato.
    project.release("dave", &hold);
    let by_another = project.evaluate();
    project.release("sato", &hold);
    let by_the_holder = project.evaluate();

    // Assert: dave's release is recorded, and ends nothing; sato's, which
    // the release before it does not keep from being recorded, does.
    assert_eq!(on_hold(&by_another), ["cell"]);
    assert!(in_force(&by_another, &hold));
    assert_eq!(on_hold(&by_the_holder), Vec::<&str>::new());
    assert!(!in_force(&by_the_holder, &hold));
    assert!(by_the_holder.is_clean(), "{:?}", by_the_holder.blame);
}

#[test]
fn either_the_owner_of_a_tag_of_the_node_or_of_a_tag_of_the_hold_may_release() {
    // A hold placed on `cell` while it carries `#power`, `cell` then retagged
    // `#thermal`: alice is in charge of a tag of the hold, frank of a tag of
    // the node, and dave of neither.
    let rules = "release * {\n    require: owner(node) or owner(hold)\n}\n";
    for (releaser, ends) in [("alice", true), ("frank", true), ("dave", false)] {
        // Arrange
        let mut project = accepted(rules);
        let hold = project.hold("sato", "cell", "not shown");
        project.write(&[RETAGGED.to_owned()]);

        // Act
        project.release(releaser, &hold);
        let evaluation = project.evaluate();

        // Assert
        assert_eq!(!in_force(&evaluation, &hold), ends, "{releaser}");
    }
}

#[test]
fn held_selects_holds_by_the_tags_they_were_recorded_with() {
    // Arrange: only the chief releases a hold recorded with `#power`; any
    // one release ends another.
    let mut project = accepted("release * held #power {\n    require: role(chief)\n}\n");
    let on_cell = project.hold("sato", "cell", "not shown");
    let on_root = project.hold("sato", "root", "not argued");

    // Act
    project.release("dave", &on_cell);
    project.release("dave", &on_root);
    let by_dave = project.evaluate();
    project.release("carol", &on_cell);
    let by_the_chief = project.evaluate();

    // Assert
    assert!(in_force(&by_dave, &on_cell));
    assert!(!in_force(&by_dave, &on_root));
    assert!(!in_force(&by_the_chief, &on_cell));
}

#[test]
fn the_reviewers_a_release_rule_asks_for_are_counted_apart() {
    // Arrange
    let mut project = accepted("release * {\n    require: any(2)\n}\n");
    let hold = project.hold("sato", "cell", "not shown");

    // Act: dave twice is one reviewer; bob makes two.
    project.release("dave", &hold);
    project.record(
        "DAVE",
        Operation::Release {
            hold: hold.id(),
            comment: Some("still none".to_owned()),
        },
    );
    let one = project.evaluate();
    project.release("bob", &hold);
    let two = project.evaluate();

    // Assert
    assert!(in_force(&one, &hold));
    assert!(!in_force(&two, &hold));
}

#[test]
fn the_filters_of_a_release_rule_leave_out_releases() {
    // Arrange: releases count when signed.
    let mut project = accepted("release * {\n    require: any(1)\n    only: signed\n}\n");
    let hold = project.hold("sato", "cell", "not shown");

    // Act
    project.release("dave", &hold);
    let unsigned = project.evaluate();
    signed(
        &mut project,
        &device("iwata", "1001", 4),
        release_of(&hold),
        1,
    );
    let with_a_signed_one = project.evaluate();

    // Assert
    assert!(in_force(&unsigned, &hold));
    assert!(!in_force(&with_a_signed_one, &hold));
}

#[test]
fn a_reviewer_whose_release_does_not_end_a_hold_is_not_asked_about_it_again() {
    // Arrange
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    project.release("dave", &hold);

    // Act
    let argument = project.argument();
    let records = records::load(&project.store(), Issuers::shipped()).expect("the store loads");
    let undecided = |reviewer: &str| {
        let queue = derive_queue(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
            Some(reviewer),
        )
        .expect("the queue derives");
        queue
            .items
            .iter()
            .find(|item| item.id == "cell")
            .map(|item| match &item.state {
                QueueState::OnHold { undecided, .. } => *undecided,
                other => panic!("cell is on hold, not {other:?}"),
            })
            .expect("cell is in the queue")
    };

    // Assert: dave has dealt with it; bob has not.
    assert!(!undecided("dave"));
    assert!(undecided("bob"));
}

#[test]
fn a_hold_a_hold_rule_leaves_out_stops_nothing() {
    // Arrange: an unsigned hold does not stop a `#power` node.
    let mut project = accepted("hold * #power {\n    only: signed\n}\n");
    project.hold("sato", "cell", "not shown");
    project.hold("sato", "root", "not argued");

    // Act
    let evaluation = project.evaluate();

    // Assert: the hold on `cell` stops nothing, and `cell` can still be
    // accepted; the one on `root`, which no hold rule selects, stops it.
    assert_eq!(on_hold(&evaluation), ["root"]);
    let accepted = project.apply(
        "dave",
        Operation::Accept {
            target: "cell".to_owned(),
            comment: None,
            until: None,
        },
    );
    assert!(accepted.is_ok(), "{accepted:?}");
}

#[test]
fn a_signed_hold_passes_a_hold_rule_that_asks_for_signed_holds() {
    // Arrange
    let mut project = accepted("hold * #power {\n    only: signed\n}\n");
    let iwata = device("iwata", "1001", 4);

    // Act
    signed(
        &mut project,
        &iwata,
        Operation::Hold {
            target: "cell".to_owned(),
            comment: Some("not shown".to_owned()),
        },
        1,
    );
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(on_hold(&evaluation), ["cell"]);
}

#[test]
fn a_hold_counts_only_when_it_passes_every_hold_rule_on_its_node() {
    // Arrange: a hold on `cell` must be signed, and made in the browser.
    let mut project = accepted(
        "hold * #power {\n    only: signed\n}\n\nhold cell {\n    only: frontend(browser)\n}\n",
    );

    // Act: a signed hold made in `inka review` passes the first rule only.
    signed(
        &mut project,
        &device("iwata", "1001", 4),
        Operation::Hold {
            target: "cell".to_owned(),
            comment: Some("not shown".to_owned()),
        },
        1,
    );
    let evaluation = project.evaluate();

    // Assert
    assert_eq!(on_hold(&evaluation), Vec::<&str>::new());
}

#[test]
fn a_defeater_whose_only_holds_are_left_out_is_not_registered() {
    // Arrange: an unsigned hold does not stop `doubt`.
    let mut project = project(ARGUED, "hold doubt {\n    only: signed\n}\n");
    let unregistered = |project: &Project| {
        let argument = project.argument();
        let records = project.all_records();
        let ruling = HoldRuling::of(&argument, &records).expect("the holds read");
        review::unregistered(&ruling, records.on_nodes())
    };

    // Act: erin holds it unsigned, then iwata registers it signed.
    project.hold("erin", "doubt", "too strong");
    let unsigned = unregistered(&project);
    let written = project
        .apply_signed(
            "iwata",
            Some(&device("iwata", "1001", 4)),
            Operation::Register,
            instant(1),
        )
        .expect("the registration is written");
    let signed = unregistered(&project);

    // Assert
    assert_eq!(unsigned, ["doubt"]);
    assert_eq!(written.len(), 1);
    assert_eq!(signed, Vec::<String>::new());
}

#[test]
fn a_session_does_not_write_a_registration_its_hold_rules_leave_out_and_says_why() {
    // Arrange
    let mut project = project(ARGUED, "hold doubt {\n    only: signed\n}\n");

    // Act: erin, unsigned, starts a session.
    let written = project
        .apply("erin", Operation::Register)
        .expect("the start is recorded");
    let skipped = project.unregistrable("erin");

    // Assert: nothing is written, and the rule is named with the filter
    // the hold would not pass.
    assert_eq!(written, Vec::<Record>::new());
    assert_eq!(project.records(), Vec::<Record>::new());
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        skipped[0].to_string(),
        "did not register fiat:doubt from source: a hold of this session would be left out by \
         the rule `hold doubt` (only: signed) of the policy, and would register nothing; a \
         session whose hold the rule keeps registers it"
    );
}

#[test]
fn blame_names_the_release_rules_the_releases_of_a_hold_do_not_meet() {
    // Arrange
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    let before = project.evaluate();

    // Act
    project.release("dave", &hold);
    let after = project.evaluate();

    // Assert: nothing is named while no release refers to the hold.
    let unmet = |evaluation: &Evaluation| -> Vec<Vec<String>> {
        common::project::reasons(evaluation, "cell")
            .into_iter()
            .filter_map(|reason| match reason {
                inka_core::eval::BlameReason::OnHold { unmet, .. } => Some(unmet),
                _ => None,
            })
            .collect()
    };
    assert_eq!(unmet(&before), [Vec::<String>::new()]);
    assert_eq!(unmet(&after), [vec!["release *".to_owned()]]);
    assert_eq!(after.holds[0].unmet, ["release *"]);
}

#[test]
fn a_hold_left_out_is_listed_with_the_nodes_and_rules_that_leave_it_out() {
    // Arrange
    let mut project = accepted("hold * #power {\n    only: signed\n}\n");

    // Act
    project.hold("sato", "cell", "not shown");
    let evaluation = project.evaluate();

    // Assert: listed, in force on `cell`, left out there; not failing.
    let standing = common::project::the_hold(&evaluation);
    assert_eq!(standing.in_force_on, ["cell"]);
    assert_eq!(
        standing.left_out_on,
        [inka_core::eval::LeftOutOn {
            node: "cell".to_owned(),
            rules: vec!["hold * #power".to_owned()],
        }]
    );
    assert!(!standing.fails);
    assert!(evaluation.is_clean(), "{:?}", evaluation.blame);
}

/// The holds of `project` offered to `signer`'s device to be signed again.
fn offered(project: &Project, signer: &Device) -> Vec<Record> {
    let argument = project.argument();
    let records = project.all_records();
    let ruling = HoldRuling::of(&argument, &records).expect("the holds read");
    sign_again::offered(&ruling, records.on_nodes(), signer.signer())
        .into_iter()
        .cloned()
        .collect()
}

#[test]
fn signing_again_offers_a_hold_whose_only_signed_release_a_release_rule_does_not_allow() {
    // Arrange: only the holder releases; suzuki, who did not place it,
    // releases sato's hold signed.
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    signed(
        &mut project,
        &device("suzuki", "2002", 5),
        release_of(&hold),
        1,
    );

    // Act
    let offered = offered(&project, &device("iwata", "1001", 4));

    // Assert
    assert_eq!(offered, [hold]);
}

#[test]
fn signing_again_offers_a_hold_whose_only_signed_release_was_made_in_a_front_end_left_out() {
    // Arrange: releases count when made in the browser; suzuki's signed
    // release was made in `inka review`.
    let mut project =
        accepted("release * {\n    require: any(1)\n    only: frontend(browser)\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    signed(
        &mut project,
        &device("suzuki", "2002", 5),
        release_of(&hold),
        1,
    );

    // Act
    let offered = offered(&project, &device("iwata", "1001", 4));

    // Assert
    assert_eq!(offered, [hold]);
}

#[test]
fn signing_again_does_not_offer_a_hold_its_signed_releases_end() {
    // Arrange: releases count when made in `inka review`.
    let mut project = accepted("release * {\n    require: any(1)\n    only: frontend(review)\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    signed(
        &mut project,
        &device("suzuki", "2002", 5),
        release_of(&hold),
        1,
    );

    // Act
    let offered = offered(&project, &device("iwata", "1001", 4));

    // Assert
    assert_eq!(offered, Vec::<Record>::new());
}

/// `ARGUMENT` with `cell` gone, and `root`, which listed it: `other` rests
/// on `pack`, a `#thermal` fiat of another text, so a hold placed on `cell`
/// is in force on no node.
const REPLACED: &str = "\
objective other {
    ```
    another claim
    ```
    supporters: pack
}

fiat pack #thermal {
    ```
    the pack
    ```
}
";

/// The standing of the hold `hold`, which is still listed.
fn standing<'e>(evaluation: &'e Evaluation, hold: &Record) -> &'e inka_core::eval::HoldStanding {
    let id = hold.id().to_string();
    evaluation
        .holds
        .iter()
        .find(|standing| standing.id == id)
        .unwrap_or_else(|| panic!("the hold {id} is listed: {:?}", evaluation.holds))
}

#[test]
fn a_release_rule_is_on_a_hold_in_force_on_no_node_by_the_node_its_record_describes() {
    // A hold placed on `fiat cell #power`, which is then gone with the node
    // that listed it: the hold is in force on no node. Each selector
    // selects the recorded node by one of its kind, its id and its tags.
    for selector in ["fiat cell", "cell", "* #power", "fiat * #power"] {
        // Arrange: only the chief releases what the selector selects.
        let rules = format!("release {selector} {{\n    require: role(chief)\n}}\n");
        let mut project = accepted(&rules);
        let hold = project.hold("sato", "cell", "not shown");
        project.write(&[REPLACED.to_owned()]);
        assert_eq!(
            standing(&project.evaluate(), &hold).in_force_on,
            Vec::<String>::new(),
            "{selector}"
        );

        // Act: dave, whom the rule does not allow, releases it, then carol.
        project.release("dave", &hold);
        let disallowed = project.evaluate();
        project.release("carol", &hold);
        let allowed = project.evaluate();

        // Assert: the rule is on the hold, so dave's release leaves it,
        // with the rule named, and the chief's ends it.
        assert!(in_force(&disallowed, &hold), "{selector}");
        assert_eq!(
            standing(&disallowed, &hold).unmet,
            [format!("release {selector}")],
            "{selector}"
        );
        assert!(!in_force(&allowed, &hold), "{selector}");
    }
}

#[test]
fn a_release_rule_that_selects_only_nodes_of_the_argument_now_is_not_on_a_hold_in_force_on_none() {
    // The recorded node is `fiat cell #power`; these select `other` or
    // `pack`, nodes the hold is not in force on, by kind, id and tag.
    for selector in ["objective *", "pack", "* #thermal"] {
        // Arrange
        let rules = format!("release {selector} {{\n    require: role(chief)\n}}\n");
        let mut project = accepted(&rules);
        let hold = project.hold("sato", "cell", "not shown");
        project.write(&[REPLACED.to_owned()]);

        // Act
        project.release("dave", &hold);
        let evaluation = project.evaluate();

        // Assert: no `release` rule is on the hold, and any one release
        // ends it.
        assert!(!in_force(&evaluation, &hold), "{selector}");
    }
}

/// `root` rests on `left` and `right`; `left` on `leaf`, and `right` on
/// `other` and, when `twin`, on a fiat of the same text as `leaf`.
fn halves(twin: bool) -> String {
    let (right, more) = if twin {
        (
            "other, twin",
            "\nfiat twin #power {\n    ```\n    taken as given\n    ```\n}\n",
        )
    } else {
        ("other", "")
    };
    format!(
        "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
         structure left {{\n    ```\n    the left half\n    ```\n    supporters: leaf\n}}\n\n\
         structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
         fiat leaf #power {{\n    ```\n    taken as given\n    ```\n}}\n\n\
         fiat other #thermal {{\n    ```\n    something else\n    ```\n}}\n{more}"
    )
}

/// Two reviewers release a hold together.
const TWO_RELEASE: &str = "release * {\n    require: any(2)\n}\n";

#[test]
fn a_session_covers_a_twin_of_a_hold_released_only_in_part() {
    // Arrange: sato's hold on `leaf`, released by dave alone where two
    // reviewers release; then a twin of `leaf` is written under `right`.
    let mut project = project(&halves(false), TWO_RELEASE);
    let hold = project.hold("sato", "leaf", "not shown");
    project.release("dave", &hold);
    project.write(&[halves(true)]);

    // Act: a session of erin's covers what the hold does not reach.
    let written = project
        .apply("erin", Operation::Cover)
        .expect("the session covers");

    // Assert: the hold is not ended, so its twin is covered: one hold of
    // erin's on the twin, which names the hold and the lister.
    assert_eq!(written.len(), 1, "{written:?}");
    let cover = &written[0];
    assert_eq!(cover.label(), Label::Hold);
    assert_eq!(cover.reviewer(), "erin");
    assert_eq!(cover.target().to_string(), "fiat:twin");
    assert_eq!(
        cover.comment(),
        Some(format!("covers {} on structure:right", hold.id()).as_str())
    );
    assert!(project.records().contains(cover));
    // Both holds are in force on both nodes of the text, and nothing is
    // left to cover.
    let evaluation = project.evaluate();
    assert_eq!(standing(&evaluation, &hold).in_force_on, ["leaf", "twin"]);
    assert_eq!(standing(&evaluation, &hold).unmet, ["release *"]);
    assert_eq!(standing(&evaluation, cover).in_force_on, ["leaf", "twin"]);
    assert_eq!(
        project.apply("erin", Operation::Cover).expect("no gap"),
        Vec::<Record>::new()
    );
}

#[test]
fn a_session_covers_nothing_for_a_hold_its_releases_end() {
    // Arrange: as above, with the second release the rule asks for.
    let mut project = project(&halves(false), TWO_RELEASE);
    let hold = project.hold("sato", "leaf", "not shown");
    project.release("dave", &hold);
    project.release("bob", &hold);
    project.write(&[halves(true)]);
    let before = project.records();

    // Act
    let written = project
        .apply("erin", Operation::Cover)
        .expect("the session reads");

    // Assert: an ended hold lands nowhere, and has no place to cover.
    assert_eq!(written, Vec::<Record>::new());
    assert_eq!(project.records(), before);
    assert!(!in_force(&project.evaluate(), &hold));
}

#[test]
fn a_reattachment_whose_release_does_not_end_the_old_hold_leaves_it_beside_the_new_one() {
    // Arrange: sato's hold on `cell`, which is then gone with the node that
    // listed it: the hold fails the overall result. Two reviewers release
    // a hold.
    let mut project = accepted(TWO_RELEASE);
    let old = project.hold("sato", "cell", "not shown");
    project.write(&[REPLACED.to_owned()]);

    // Act: dave reattaches it to `pack`.
    let written = project
        .apply(
            "dave",
            Operation::Reattach {
                hold: old.id(),
                to: "pack".to_owned(),
                comment: None,
            },
        )
        .expect("the reattachment is recorded");

    // Assert: a hold of dave's on `pack` that quotes the old one, and a
    // release of the old one that names it.
    assert_eq!(written.len(), 2, "{written:?}");
    let (new, release) = (&written[0], &written[1]);
    assert_eq!(new.label(), Label::Hold);
    assert_eq!(new.reviewer(), "dave");
    assert_eq!(new.target().to_string(), "fiat:pack");
    assert_eq!(
        new.comment(),
        Some("reattached from the hold of sato on fiat:cell: not shown")
    );
    assert_eq!(release.label(), Label::Release);
    assert_eq!(release.re(), Some(old.id()));
    assert_eq!(
        release.comment(),
        Some(format!("reattached to fiat:pack as {}", new.id()).as_str())
    );
    assert!(
        written
            .iter()
            .all(|record| project.records().contains(record))
    );
    // The release is one of the two the rule needs: the old hold stays in
    // force beside the new one, and still fails the overall result.
    let evaluation = project.evaluate();
    assert_eq!(standing(&evaluation, &old).unmet, ["release *"]);
    assert!(standing(&evaluation, &old).fails);
    assert_eq!(standing(&evaluation, new).in_force_on, ["pack"]);
    assert_eq!(on_hold(&evaluation), ["pack"]);

    // Act: bob records the other release the rule needs.
    project.release("bob", &old);

    // Assert: the old hold is ended, and the new one stands.
    let evaluation = project.evaluate();
    assert!(!in_force(&evaluation, &old));
    assert!(in_force(&evaluation, new));
}

/// Writes the defeater `id` on `cell` from the hold `from`, as `approver`.
fn turn_into_defeater(
    project: &Project,
    approver: &str,
    from: &Record,
    id: &str,
    second: u32,
) -> Result<Vec<Record>, review::DecideError> {
    let argument = project.argument();
    let store = project.store();
    let storage = WorkingTree::new(project.dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: Issuers::shipped(),
        device: None,
    };
    review::apply(
        &reviewer,
        project.dir.path(),
        &argument,
        None,
        Operation::Raise(Raise {
            on: "cell".to_owned(),
            id: id.to_owned(),
            description: "nothing shows the cell".to_owned(),
            until: None,
            from_hold: Some(from.id()),
        }),
        instant(second),
    )
    .map(Records::into_nodes)
}

#[test]
fn a_hold_turned_into_a_defeater_stays_in_force_until_its_releases_meet_the_rule() {
    // Arrange: sato's hold on `cell`, where two reviewers release a hold.
    let mut project = accepted(TWO_RELEASE);
    let old = project.hold("sato", "cell", "not shown");

    // Act: dave turns it into a defeater.
    let written = turn_into_defeater(&project, "dave", &old, "cell_not_shown", 1)
        .expect("the defeater is written");

    // Assert: dave's hold on the defeater, and a release of the old hold
    // that names the defeater.
    assert_eq!(written.len(), 2, "{written:?}");
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].reviewer(), "dave");
    assert_eq!(written[0].target().to_string(), "fiat:cell_not_shown");
    assert_eq!(written[0].comment(), Some("raised in review"));
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(old.id()));
    assert_eq!(
        written[1].comment(),
        Some("turned into defeater cell_not_shown")
    );
    assert!(
        written
            .iter()
            .all(|record| project.records().contains(record))
    );
    // The release is one of the two the rule needs: the old hold is still
    // in force on `cell`, beside the hold on the defeater.
    let evaluation = project.evaluate();
    assert_eq!(standing(&evaluation, &old).in_force_on, ["cell"]);
    assert_eq!(standing(&evaluation, &old).unmet, ["release *"]);
    assert_eq!(
        standing(&evaluation, &written[0]).in_force_on,
        ["cell_not_shown"]
    );

    // Act: bob turns the hold, which is not ended, into another defeater.
    let again = turn_into_defeater(&project, "bob", &old, "cell_not_tested", 2)
        .expect("a hold that is not ended is turned into a defeater");

    // Assert: his release is the second, and the old hold is ended.
    assert_eq!(again.len(), 2, "{again:?}");
    assert_eq!(again[1].re(), Some(old.id()));
    let evaluation = project.evaluate();
    assert!(!in_force(&evaluation, &old));
    assert!(in_force(&evaluation, &again[0]));
}

#[test]
fn a_hold_whose_only_signed_release_the_rules_do_not_allow_is_signed_again() {
    // Arrange: only the holder releases; suzuki, who did not place it,
    // releases sato's unsigned hold signed.
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    signed(
        &mut project,
        &device("suzuki", "2002", 5),
        release_of(&hold),
        1,
    );
    let iwata = device("iwata", "1001", 4);
    let before = project.records();

    // Act: iwata signs the hold again.
    let again = signed(
        &mut project,
        &iwata,
        Operation::SignAgain { hold: hold.id() },
        2,
    );

    // Assert: one signed hold of iwata's that says what the unsigned one
    // says, appended to the records as they were.
    assert_eq!(again.label(), Label::Hold);
    assert_eq!(again.reviewer(), "iwata");
    assert!(again.signature().is_some());
    assert_eq!(again.target(), hold.target());
    assert_eq!(again.view_hash(), hold.view_hash());
    assert_eq!(again.side(), hold.side());
    assert_eq!(again.comment(), hold.comment());
    assert_eq!(again.ancestors(), hold.ancestors());
    assert_eq!(again.tags(), hold.tags());
    assert_eq!(again.re(), None);
    let after = project.records();
    assert_eq!(after.len(), before.len() + 1);
    assert!(before.iter().all(|record| after.contains(record)));
    assert!(after.contains(&again));
    // Both holds are in force on `cell`; the unsigned one still says which
    // rule its release does not meet, and iwata is not offered it again.
    let evaluation = project.evaluate();
    assert_eq!(standing(&evaluation, &hold).in_force_on, ["cell"]);
    assert_eq!(standing(&evaluation, &hold).unmet, ["release *"]);
    assert_eq!(standing(&evaluation, &again).in_force_on, ["cell"]);
    assert_eq!(standing(&evaluation, &again).unmet, Vec::<String>::new());
    assert_eq!(offered(&project, &iwata), Vec::<Record>::new());
}

#[test]
fn the_page_says_that_its_reviewer_released_a_failing_hold_their_release_did_not_end() {
    // Arrange: sato's hold on `cell`, which is then gone with the node that
    // listed it: the hold fails the overall result. Only the holder
    // releases, and dave releases it.
    let mut project = accepted("release * {\n    require: holder\n}\n");
    let hold = project.hold("sato", "cell", "not shown");
    project.write(&[REPLACED.to_owned()]);
    project.release("dave", &hold);
    let failing = |reviewer: Option<&str>| {
        let page = serde_json::to_value(inka_core::wire::page(
            project.dir.path(),
            reviewer,
            Issuers::shipped(),
        ))
        .expect("a page serializes");
        page["failing_holds"].clone()
    };

    // Act
    let for_dave = failing(Some("dave"));
    let for_bob = failing(Some("bob"));
    let for_nobody = failing(None);

    // Assert: the hold is listed for each, and marked as released for
    // dave only, who is not asked about it again.
    for (listed, released) in [(&for_dave, true), (&for_bob, false), (&for_nobody, false)] {
        assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
        assert_eq!(listed[0]["id"], hold.id().to_string());
        assert_eq!(listed[0]["unmet"], serde_json::json!(["release *"]));
        assert_eq!(listed[0]["released"], released, "{listed}");
    }
}

/// Every file under `dir`, with what it holds: the store, the stored views
/// and the argument, to see that nothing was written.
fn files_under(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).expect("the directory lists") {
            let path = entry.expect("an entry reads").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let read = fs::read(&path).expect("the file reads");
                files.insert(path, read);
            }
        }
    }
    files
}

/// A project of `rules` with sato's hold on `cell`, which is then gone with
/// the node that listed it: the hold fails the overall result, and can be
/// reattached to `pack`.
fn with_a_failing_hold(rules: &str) -> (Project, Record) {
    let mut project = accepted(rules);
    let hold = project.hold("sato", "cell", "not shown");
    project.write(&[REPLACED.to_owned()]);
    (project, hold)
}

fn reattach_to_pack(hold: &Record) -> Operation {
    Operation::Reattach {
        hold: hold.id(),
        to: "pack".to_owned(),
        comment: None,
    }
}

/// What the reattachment of `hold` to `pack` by `approver` is refused
/// with, after seeing that it wrote nothing.
fn refused_reattachment(project: &mut Project, approver: &str, hold: &Record) -> String {
    let before = files_under(project.dir.path());
    let refusal = project
        .apply(approver, reattach_to_pack(hold))
        .expect_err("the reattachment is refused");
    assert_eq!(
        files_under(project.dir.path()),
        before,
        "a refused reattachment writes nothing"
    );
    assert!(
        matches!(
            refusal,
            review::DecideError::Refused(recording::Refusal::ReleaseNeverCounts { .. })
        ),
        "{refusal:?}"
    );
    refusal.to_string()
}

#[test]
fn under_a_rule_that_allows_only_the_holder_a_reattachment_by_another_is_refused() {
    // Arrange
    let (mut project, old) = with_a_failing_hold("release * {\n    require: holder\n}\n");

    // Act: dave reattaches it, then sato, who placed it.
    let refusal = refused_reattachment(&mut project, "dave", &old);
    let by_the_holder = project
        .apply("sato", reattach_to_pack(&old))
        .expect("the holder reattaches");

    // Assert: dave's writes no new hold, no release and no view, and names
    // the rule; sato's ends the old hold and leaves the new one.
    assert_eq!(
        refusal,
        format!(
            "the hold {} is not reattached by `dave`: reattaching releases it, and the rule \
             `release *` (no predicate of `holder` counts this reviewer) of the policy would \
             never count that release, whoever else releases the hold",
            old.id()
        )
    );
    assert_eq!(by_the_holder.len(), 2, "{by_the_holder:?}");
    let evaluation = project.evaluate();
    assert!(!in_force(&evaluation, &old));
    assert!(in_force(&evaluation, &by_the_holder[0]));
}

#[test]
fn under_a_release_rule_without_a_requirement_no_one_reattaches() {
    // Arrange: a rule that `inka check` reports and the records are still
    // held to: it lets no one release.
    let (mut project, old) = with_a_failing_hold("release * {\n}\n");

    // Act: sato, who placed the hold, reattaches it.
    let refusal = refused_reattachment(&mut project, "sato", &old);

    // Assert: nothing is written, and the refusal says what the rule lacks.
    assert_eq!(
        refusal,
        format!(
            "the hold {} is not reattached by `sato`: reattaching releases it, and the rule \
             `release *` (it has no `require:`) of the policy would never count that release, \
             whoever else releases the hold",
            old.id()
        )
    );
}

#[test]
fn a_reattachment_is_refused_exactly_when_no_predicate_of_a_release_rule_counts_its_reviewer() {
    // sato placed the hold on `cell #power`; alice leads `#power`, frank
    // `#thermal`, and carol is the chief. The hold is in force on no node.
    for (require, reattacher, counted) in [
        // Everyone is one of the reviewers `any(n)` asks for.
        ("any(1)", "dave", true),
        ("any(2)", "dave", true),
        // Whoever holds the role is one of those `role(r, n)` asks for.
        ("role(chief)", "carol", true),
        ("role(chief)", "dave", false),
        ("role(chief, 2)", "carol", true),
        ("role(chief, 2)", "dave", false),
        ("including(carol)", "carol", true),
        ("including(carol)", "dave", false),
        // A role in charge of a tag the hold was recorded with.
        ("owner(hold)", "alice", true),
        ("owner(hold)", "frank", false),
        // The hold is in force on no node, so no one owns a node of it.
        ("owner(node)", "frank", false),
        ("holder", "sato", true),
        ("forbidden", "sato", false),
        // A second reviewer is needed beside the holder, and beside the
        // chief; no one is needed where no predicate counts them.
        ("any(2) and holder", "dave", true),
        ("holder and role(chief)", "carol", true),
        ("holder and role(chief)", "dave", false),
        ("holder or role(chief)", "carol", true),
        ("holder or role(chief)", "dave", false),
        ("holder or any(2)", "dave", true),
    ] {
        // Arrange
        let rules = format!("release * {{\n    require: {require}\n}}\n");
        let (mut project, old) = with_a_failing_hold(&rules);

        // Act, Assert
        if counted {
            let written = project
                .apply(reattacher, reattach_to_pack(&old))
                .unwrap_or_else(|refusal| panic!("{require} by {reattacher}: {refusal}"));
            assert_eq!(written.len(), 2, "{require} by {reattacher}");
        } else {
            let refusal = refused_reattachment(&mut project, reattacher, &old);
            assert!(
                refusal.contains(&format!(
                    "the rule `release *` (no predicate of `{require}` counts this reviewer)"
                )),
                "{require} by {reattacher}: {refusal}"
            );
        }
    }
}

#[test]
fn under_a_rule_that_asks_for_two_of_a_role_a_reattachment_by_one_of_them_is_recorded() {
    // Arrange: two chiefs release a hold, and there are two.
    let mut project = Project::new(&[ARGUMENT.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("the manifest writes");
    fs::write(
        project.dir.path().join("project.inkapolicy"),
        format!(
            "{}\nrelease * {{\n    require: role(chief, 2)\n}}\n",
            DECLARATIONS.replace("role chief { carol }", "role chief { carol, erin }")
        ),
    )
    .expect("the policy writes");
    project.found_policy("founder");
    project.accept_all("bob");
    let old = project.hold("sato", "cell", "not shown");
    project.write(&[REPLACED.to_owned()]);

    // Act: carol, one of the two chiefs, reattaches it; dave is refused.
    let refusal = refused_reattachment(&mut project, "dave", &old);
    let written = project
        .apply("carol", reattach_to_pack(&old))
        .expect("one of the two reattaches");

    // Assert: carol's release is one of the two the rule needs, so the old
    // hold stays beside the new one until erin's is recorded.
    assert!(refusal.contains("`release *`"), "{refusal}");
    let evaluation = project.evaluate();
    assert_eq!(standing(&evaluation, &old).unmet, ["release *"]);
    assert!(in_force(&evaluation, &written[0]));
    project.release("erin", &old);
    let evaluation = project.evaluate();
    assert!(!in_force(&evaluation, &old));
    assert!(in_force(&evaluation, &written[0]));
}

#[test]
fn a_reattachment_the_filters_of_a_release_rule_would_leave_out_is_refused() {
    // Arrange: releases count when signed.
    let rules = "release * {\n    require: any(1)\n    only: signed\n}\n";
    let (mut project, old) = with_a_failing_hold(rules);
    let iwata = device("iwata", "1001", 4);

    // Act: dave reattaches it unsigned, then iwata signed.
    let refusal = refused_reattachment(&mut project, "dave", &old);
    let written = project
        .apply_signed("iwata", Some(&iwata), reattach_to_pack(&old), instant(1))
        .expect("a signed reattachment is recorded");

    // Assert: the rule is named with the filter the release would not
    // pass, and the signed one ends the old hold.
    assert_eq!(
        refusal,
        format!(
            "the hold {} is not reattached by `dave`: reattaching releases it, and the rule \
             `release *` (only: signed leaves the release out) of the policy would never count \
             that release, whoever else releases the hold",
            old.id()
        )
    );
    assert_eq!(written.len(), 2, "{written:?}");
    assert!(!in_force(&project.evaluate(), &old));
}

#[test]
fn a_reattachment_under_a_certificate_alone_is_judged_as_the_record_its_key_will_sign() {
    // Arrange: signed releases by the holder count, and iwata placed the
    // hold signed. The session's device holds iwata's certificate alone.
    let rules = "release * {\n    require: holder\n    only: signed\n}\n";
    let mut project = accepted(rules);
    let iwata = device("iwata", "1001", 4);
    let old = signed(
        &mut project,
        &iwata,
        Operation::Hold {
            target: "cell".to_owned(),
            comment: Some("not shown".to_owned()),
        },
        1,
    );
    project.write(&[REPLACED.to_owned()]);
    let certified = Device::certified(iwata.certificate().clone(), Issuers::shipped(), 0)
        .expect("the certificate holds");
    let other = device("dave", "2002", 5);
    let other = Device::certified(other.certificate().clone(), Issuers::shipped(), 0)
        .expect("the certificate holds");

    // Act: a session of another account drafts it, then iwata's.
    let before = files_under(project.dir.path());
    let refused = project.apply_signed("dave", Some(&other), reattach_to_pack(&old), instant(2));
    let unchanged = files_under(project.dir.path()) == before;
    let drafted = project
        .apply_signed(
            "iwata",
            Some(&certified),
            reattach_to_pack(&old),
            instant(3),
        )
        .expect("the drafts of the holder are written");

    // Assert: the draft is unverified until the key signs it, and is held
    // to the rule as the signed record: `signed` keeps both, and `holder`
    // counts iwata's alone.
    let refusal = refused.expect_err("another account is refused").to_string();
    assert!(
        refusal.contains("`release *` (no predicate of `holder` counts this reviewer)"),
        "{refusal}"
    );
    assert!(unchanged, "a refused reattachment writes nothing");
    assert_eq!(drafted.len(), 2, "{drafted:?}");
}

#[test]
fn a_reattachment_is_refused_with_every_release_rule_that_never_counts_it() {
    // Arrange: two rules on the hold, neither of which counts dave's
    // unsigned release, and one that is not on it.
    let rules = "release * {\n    require: holder\n}\n\
                 release fiat * {\n    require: any(2)\n    only: signed, frontend(browser)\n}\n\
                 release objective * {\n    require: forbidden\n}\n";
    let (mut project, old) = with_a_failing_hold(rules);

    // Act
    let refusal = refused_reattachment(&mut project, "dave", &old);

    // Assert: both, in the order of the file, each with why.
    assert_eq!(
        refusal,
        format!(
            "the hold {} is not reattached by `dave`: reattaching releases it, and the rules \
             `release *` (no predicate of `holder` counts this reviewer), `release fiat *` \
             (only: signed, frontend(browser) leaves the release out) of the policy would \
             never count that release, whoever else releases the hold",
            old.id()
        )
    );
}

#[test]
fn with_no_release_rule_on_the_hold_and_without_a_policy_anyone_reattaches() {
    // Arrange: a policy whose only `release` rule is not on the hold, and a
    // project without a policy.
    let (mut ruled, of_ruled) =
        with_a_failing_hold("release objective * {\n    require: forbidden\n}\n");
    let mut plain = Project::new(&[ARGUMENT.to_owned()]);
    plain.accept_all("bob");
    let of_plain = plain.hold("sato", "cell", "not shown");
    plain.write(&[REPLACED.to_owned()]);

    for (project, old) in [(&mut ruled, &of_ruled), (&mut plain, &of_plain)] {
        // Act: dave, who did not place it, reattaches it.
        let written = project
            .apply("dave", reattach_to_pack(old))
            .expect("the reattachment is recorded");

        // Assert: the new hold and the release, which ends the old hold.
        assert_eq!(written.len(), 2, "{written:?}");
        assert_eq!(written[0].label(), Label::Hold);
        assert_eq!(written[1].label(), Label::Release);
        let evaluation = project.evaluate();
        assert!(!in_force(&evaluation, old));
        assert!(in_force(&evaluation, &written[0]));
    }
}

#[test]
fn a_page_is_told_that_a_reattachment_the_release_rules_never_count_is_refused() {
    // Arrange: only the holder releases.
    let (project, old) = with_a_failing_hold("release * {\n    require: holder\n}\n");
    let argument = project.argument();
    let pack = argument.view.node("pack").expect("pack is a node");
    let hash = inka_core::hash::LocalView::of_node(&argument.view, pack, None)
        .expect("a local view")
        .view_hash();
    let before = files_under(project.dir.path());

    // Act: dave asks for it as `inka serve` and the page do.
    let response = inka_core::wire::decide(
        project.dir.path(),
        "dave",
        inka_core::wire::DecisionRequest {
            target: Some("pack".to_owned()),
            view_hash: Some(hash.to_string()),
            side: pack.side,
            decision: inka_core::wire::DecisionData::Reattach {
                hold: old.id().to_string(),
                comment: None,
            },
        },
        instant(1),
        Issuers::shipped(),
        None,
    );

    // Assert: refused with the rule and why, and nothing is written.
    let inka_core::wire::DecisionResponse::Refused {
        message,
        comment_required,
    } = response
    else {
        panic!("the reattachment is refused: {response:?}");
    };
    assert_eq!(
        message,
        format!(
            "the hold {} is not reattached by `dave`: reattaching releases it, and the rule \
             `release *` (no predicate of `holder` counts this reviewer) of the policy would \
             never count that release, whoever else releases the hold",
            old.id()
        )
    );
    assert_eq!(comment_required, None);
    assert_eq!(files_under(project.dir.path()), before);
}

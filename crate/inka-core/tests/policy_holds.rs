//! Holds under the rules of a policy (`docs/en/design/policy-language.md` →
//! Holds): `release` rules say whose releases end a hold, and `hold` rules
//! which holds stop the nodes they select, the registration of a defeater
//! included.

use std::fs;

use inka_core::counting::HoldRuling;
use inka_core::eval::Evaluation;
use inka_core::identity::{Device, Issuers, Provider, test_issuer};
use inka_core::record::Timestamp;
use inka_core::record::v2::Record;
use inka_core::records;
use inka_core::review::{self, Operation, QueueState, derive_queue};
use inka_core::sign_again;

mod common;
use common::format2::{Project, on_hold};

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

/// A project of format 3 with `argument` and the policy of `DECLARATIONS`
/// and `rules`, made formal as a first version. Nothing is recorded on a
/// node.
fn project(argument: &str, rules: &str) -> Project {
    let mut project = Project::new(&[argument.to_owned()]);
    fs::write(
        project.dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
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
    let records = records::load(&project.store(), argument.view.format, Issuers::shipped())
        .expect("the store loads");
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
        common::format2::reasons(evaluation, "cell")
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
    let standing = common::format2::the_hold(&evaluation);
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

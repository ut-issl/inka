//! The one rule that decides whether a node is in a good state — established
//! on the pro side, defeated on the con side — end to end from a
//! project directory:
//!
//! ```text
//! good state = the judgement on the node itself ∧ the condition on what it lists
//! ```
//!
//! and what follows from it, one consequence a test.

use inka_core::eval::BlameReason;
use inka_core::recording::Operation;

mod common;
use common::project::{
    Project, bind, blamed, block, block_with, fiat, good, on_hold, reasons, the_hold,
};

/// `root` rests on `leaf` and is argued against by `doubt`, which lists
/// nothing.
fn doubted() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        fiat("doubt", "the claim is too strong"),
    ]
}

/// `doubted`, with an answer hung from the counterclaim.
fn answered() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block("fiat", "doubt", "the claim is too strong", &[], &["answer"]),
        fiat("answer", "the claim is as strong as the evidence"),
    ]
}

#[test]
fn a_fiat_that_lists_nothing_is_established_by_its_acceptance_alone() {
    // Arrange & Act
    let mut project = Project::new(&doubted());
    project.accept("alice", "leaf");

    // Assert: an and over nothing holds.
    assert_eq!(good(&project.evaluate()), ["leaf"]);
}

#[test]
fn a_defeater_with_no_acceptance_stops_the_node_it_hangs_from() {
    // Arrange: everything accepted but the counterclaim.
    let mut project = Project::new(&doubted());
    project.accept("alice", "leaf");
    project.accept("alice", "root");

    // Act
    let evaluation = project.evaluate();

    // Assert: the root is accepted and its supporter is established, and it
    // is not established. Its cause is not its own, so blame names the
    // counterclaim and not the root.
    assert_eq!(good(&evaluation), ["leaf"]);
    assert_eq!(blamed(&evaluation), ["doubt"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [
            BlameReason::MissingAcceptance,
            BlameReason::DefeaterStanding
        ]
    );
}

#[test]
fn a_defeater_that_lists_nothing_is_not_defeated_even_with_a_resolved_on_it() {
    // Arrange
    let mut project = Project::new(&doubted());
    project.accept_all("alice");

    // Act
    let evaluation = project.evaluate();

    // Assert: an or over nothing fails, whatever is recorded.
    assert_eq!(good(&evaluation), ["leaf"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::DefeaterStanding]
    );
    assert!(!evaluation.is_clean());
}

#[test]
fn one_established_answer_defeats_a_counterclaim() {
    // Arrange & Act
    let mut project = Project::new(&answered());
    project.accept_all("alice");

    // Assert: the answer is on the pro side and established; the
    // counterclaim, with its resolved, is defeated; the root is established.
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["answer", "doubt", "leaf", "root"]);
    assert!(evaluation.is_clean());
}

#[test]
fn a_counterclaim_is_not_defeated_with_any_one_of_the_three_missing() {
    // No resolved on it.
    let mut project = Project::new(&answered());
    for id in ["answer", "leaf", "root"] {
        project.accept("alice", id);
    }
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["answer", "leaf"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::MissingAcceptance]
    );

    // A hold on it.
    let mut project = Project::new(&answered());
    project.accept_all("alice");
    project.hold("bob", "doubt", "the doubt is not grounded");
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["answer", "leaf"]);
    assert_eq!(on_hold(&evaluation), ["doubt"]);

    // Nothing it lists in a good state.
    let mut project = Project::new(&answered());
    for id in ["doubt", "leaf", "root"] {
        project.accept("alice", id);
    }
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["leaf"]);
    // The counterclaim fails through what it lists, not by a cause of its
    // own: blame names the answer.
    assert_eq!(blamed(&evaluation), ["answer"]);
}

#[test]
fn one_defeated_ground_defeats_a_counterclaim() {
    // Arrange: the counterclaim rests on a ground, and the ground is
    // answered. The ground is on the con side, its answer on the pro
    // side.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block(
            "structure",
            "doubt",
            "the claim is too strong",
            &["ground"],
            &[],
        ),
        block(
            "fiat",
            "ground",
            "the margin was never measured",
            &[],
            &["rebuttal"],
        ),
        fiat("rebuttal", "the margin was measured in the tank test"),
    ]);

    // Act
    project.accept_all("alice");

    // Assert: the rebuttal is established, so the ground is defeated, so
    // the counterclaim — a supporter of it defeated — is defeated.
    let evaluation = project.evaluate();
    assert_eq!(
        good(&evaluation),
        ["doubt", "ground", "leaf", "rebuttal", "root"]
    );

    // Without the rebuttal's acceptance the ground stands, and the
    // counterclaim with it.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block(
            "structure",
            "doubt",
            "the claim is too strong",
            &["ground"],
            &[],
        ),
        block(
            "fiat",
            "ground",
            "the margin was never measured",
            &[],
            &["rebuttal"],
        ),
        fiat("rebuttal", "the margin was measured in the tank test"),
    ]);
    for id in ["root", "leaf", "doubt", "ground"] {
        project.accept("alice", id);
    }
    assert_eq!(good(&project.evaluate()), ["leaf"]);
}

#[test]
fn the_other_nodes_a_counterclaim_lists_need_not_be_in_a_good_state() {
    // Arrange: a ground that stands and two answers, one never accepted.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block(
            "structure",
            "doubt",
            "the claim is too strong",
            &["ground"],
            &["answer", "unreviewed"],
        ),
        fiat("ground", "the margin was never measured"),
        fiat("answer", "the claim is as strong as the evidence"),
        fiat("unreviewed", "another answer nobody has looked at"),
    ]);

    // Act
    for id in ["root", "leaf", "doubt", "ground", "answer"] {
        project.accept("alice", id);
    }

    // Assert: one is enough. The ground stands and the other answer is not
    // established; the argument is not clean, and the root is established.
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["answer", "doubt", "leaf", "root"]);
    assert_eq!(blamed(&evaluation), ["ground", "unreviewed"]);
    assert!(!evaluation.is_clean());
}

/// `root` is argued against by a counterclaim that is a bind on `test`.
fn bound(test: &str, defeaters: &[&str]) -> Vec<String> {
    let mut argument = vec![
        block("objective", "root", "the claim", &["leaf"], &["measured"]),
        fiat("leaf", "taken as given"),
        bind("measured", "the margin is below the limit", test, defeaters),
    ];
    if !defeaters.is_empty() {
        argument.push(fiat("answer", "the limit was raised"));
    }
    argument
}

#[test]
fn a_con_side_bind_whose_evidence_fails_is_defeated_by_a_resolved_alone() {
    // Arrange & Act: the evidence the counterclaim rests on reports a
    // failure.
    let mut project = Project::new(&bound("t::fails", &[]));
    project.accept("alice", "leaf");
    project.accept("alice", "root");

    // Assert: not without the resolved.
    assert_eq!(good(&project.evaluate()), ["leaf"]);
    project.accept("alice", "measured");
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["leaf", "measured", "root"]);
    // Failing evidence is no fault of a counterclaim.
    assert_eq!(blamed(&evaluation), [] as [&str; 0]);
}

#[test]
fn a_con_side_bind_whose_evidence_matches_stands_until_an_answer_is_established() {
    // Arrange: the evidence passes, so the ground the bind rests on stands.
    let mut project = Project::new(&bound("t::passes", &[]));
    project.accept_all("alice");

    // Assert
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["leaf"]);
    assert_eq!(
        reasons(&evaluation, "measured"),
        [BlameReason::DefeaterStanding]
    );

    // Act: hang an answer from it and accept what changed.
    project.write(&bound("t::passes", &["answer"]));
    project.accept("alice", "answer");
    project.accept("alice", "measured");

    // Assert
    assert_eq!(
        good(&project.evaluate()),
        ["answer", "leaf", "measured", "root"]
    );
}

#[test]
fn evidence_that_was_not_run_does_not_defeat_a_counterclaim() {
    // Arrange & Act: the one execution was skipped — it says neither yes
    // nor no.
    let mut project = Project::new(&bound("t::skipped", &[]));
    project.accept_all("alice");

    // Assert
    assert_eq!(good(&project.evaluate()), ["leaf"]);
}

#[test]
fn a_pro_side_bind_needs_its_evidence_to_match_as_it_always_did() {
    // Arrange
    let argument = |test: &str| {
        vec![
            block("objective", "root", "the claim", &["checked"], &[]),
            bind("checked", "checked in CI", test, &[]),
        ]
    };

    // Act & Assert
    let mut passing = Project::new(&argument("t::passes"));
    passing.accept_all("alice");
    assert!(passing.evaluate().is_clean());

    let mut failing = Project::new(&argument("t::fails"));
    failing.accept_all("alice");
    let evaluation = failing.evaluate();
    assert_eq!(good(&evaluation), [] as [&str; 0]);
    assert_eq!(
        reasons(&evaluation, "checked"),
        [BlameReason::EvidenceFailed {
            cases: vec!["default".to_owned()]
        }]
    );
}

/// A counterclaim with two answers.
fn two_answers(listed: &[&str]) -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block("fiat", "doubt", "the claim is too strong", &[], listed),
        fiat("first", "the first answer"),
        fiat("second", "the second answer"),
    ]
}

#[test]
fn a_hold_at_an_or_position_stops_its_own_node_and_not_the_node_above() {
    // Arrange: two answers hung from a counterclaim, both accepted.
    let mut project = Project::new(&two_answers(&["first", "second"]));
    project.accept_all("alice");

    // Act: one of them is held.
    let hold = project.hold("bob", "second", "it answers another question");

    // Assert: the counterclaim is defeated by the other, and the root is
    // established. The hold is still in force on its node, still listed,
    // and the argument is not clean while it is.
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["doubt", "first", "leaf", "root"]);
    assert_eq!(on_hold(&evaluation), ["second"]);
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, hold.id().to_string());
    assert_eq!(standing.in_force_on, ["second"]);
    assert!(!standing.fails);
    assert!(!evaluation.is_clean());
}

#[test]
fn taking_a_held_answer_out_of_the_list_moves_its_hold_onto_the_counterclaim() {
    // Arrange: as above — the counterclaim is defeated beside the hold.
    let mut project = Project::new(&two_answers(&["first", "second"]));
    project.accept_all("alice");
    let hold = project.hold("bob", "second", "it answers another question");
    assert_eq!(
        good(&project.evaluate()),
        ["doubt", "first", "leaf", "root"]
    );

    // Act: the held answer is dropped from the list.
    project.write(&two_answers(&["first"]));

    // Assert: the counterclaim listed it and no longer does, so it carries
    // the hold, and is not defeated although its other answer is
    // established. That stops a node that was not stopped before: the safe
    // side. An acceptance of it as it reads now is not recorded.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["doubt", "second"]);
    assert_eq!(good(&evaluation), ["first", "leaf"]);
    let refused = project
        .apply(
            "alice",
            Operation::Accept {
                target: "doubt".to_owned(),
                comment: None,
                until: None,
            },
        )
        .expect_err("the counterclaim is on hold");
    assert!(
        refused.to_string().contains("`doubt` is on hold"),
        "{refused}"
    );

    // Act: the hold is released, and the counterclaim accepted as it reads.
    project.release("carol", &hold);
    project.accept("alice", "doubt");

    // Assert
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert_eq!(good(&evaluation), ["doubt", "first", "leaf", "root"]);
}

#[test]
fn a_hold_at_an_and_position_stops_the_node_above() {
    // Arrange
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf", "other"], &[]),
        fiat("leaf", "taken as given"),
        fiat("other", "also taken as given"),
    ]);
    project.accept_all("alice");
    assert!(project.evaluate().is_clean());

    // Act
    project.hold("bob", "leaf", "not given at all");

    // Assert: the root needs every node it lists. Blame names the held
    // node, whose cause it is.
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["other"]);
    assert_eq!(blamed(&evaluation), ["leaf"]);
}

#[test]
fn a_pro_side_node_is_not_established_while_a_node_it_lists_is_not_in_a_good_state() {
    // A supporter that is not established.
    let mut project = Project::new(&answered());
    for id in ["root", "doubt", "answer"] {
        project.accept("alice", id);
    }
    assert_eq!(good(&project.evaluate()), ["answer", "doubt"]);

    // A defeater that is not defeated.
    let mut project = Project::new(&answered());
    for id in ["root", "leaf", "answer"] {
        project.accept("alice", id);
    }
    assert_eq!(good(&project.evaluate()), ["answer", "leaf"]);

    // Both in a good state.
    project.accept("alice", "doubt");
    assert!(project.evaluate().is_clean());
}

#[test]
fn a_defeater_past_its_until_is_never_defeated_and_goes_on_stopping() {
    // Arrange: a counterclaim with a deadline, answered and resolved.
    let argument = vec![
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        block_with(
            "fiat",
            "doubt",
            "the claim is too strong",
            &[],
            &["answer"],
            &["until: M1"],
        ),
        fiat("answer", "the claim is as strong as the evidence"),
    ];
    let mut project = Project::in_phase("M1", &argument);
    project.accept_all("alice");
    assert!(project.evaluate().is_clean());

    // Act: the phase moves past the deadline.
    project.phase("M2");

    // Assert: no acceptance of it counts any more, so it is not defeated.
    let evaluation = project.evaluate();
    assert_eq!(good(&evaluation), ["answer", "leaf"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::UntilExpired {
            until: "M1".to_owned()
        }]
    );
}

#[test]
fn after_a_defeater_is_deleted_its_parent_stays_unestablished_until_its_holds_are_released() {
    // Arrange: a counterclaim with a hold on it.
    let mut project = Project::new(&answered());
    project.accept_all("alice");
    let hold = project.hold("bob", "doubt", "this must be answered properly");

    // Act: the counterclaim and its answer are deleted from the source.
    project.write(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);

    // Assert: evaluation runs to the end. The root listed the counterclaim
    // and no longer does, so it carries the hold: not established, and not
    // to be accepted as it reads now.
    let evaluation = project.evaluate();
    assert_eq!(evaluation.nodes.len(), 2);
    assert_eq!(good(&evaluation), ["leaf"]);
    assert_eq!(on_hold(&evaluation), ["root"]);
    assert!(!the_hold(&evaluation).fails);
    assert!(
        project
            .apply(
                "alice",
                Operation::Accept {
                    target: "root".to_owned(),
                    comment: None,
                    until: None,
                }
            )
            .is_err()
    );

    // Act: releasing every hold on a defeater is how removing it is
    // allowed.
    project.release("bob", &hold);
    project.accept("alice", "root");

    // Assert
    assert!(project.evaluate().is_clean());
}

#[test]
fn taking_a_defeater_out_of_one_of_two_lists_leaves_that_node_unestablished() {
    // Arrange: two claims argued against by one counterclaim.
    let argument = |a_lists_it: bool| {
        let on_a: &[&str] = if a_lists_it { &["doubt"] } else { &[] };
        vec![
            block("objective", "root", "the claim", &["a", "b"], &[]),
            block("fiat", "a", "the first part", &[], on_a),
            block("fiat", "b", "the second part", &[], &["doubt"]),
            block("fiat", "doubt", "neither part is shown", &[], &["answer"]),
            fiat("answer", "both parts are shown in the report"),
        ]
    };
    let mut project = Project::new(&argument(true));
    project.accept_all("alice");
    // The hold is someone's refusal of how the counterclaim is argued; the
    // counterclaim itself is defeated by its answer only without it.
    let hold = project.hold("bob", "doubt", "the report is not cited");
    assert_eq!(good(&project.evaluate()), ["answer"]);

    // Act: `a` drops the counterclaim; `b` still lists it.
    project.write(&argument(false));

    // Assert: the hold is on the counterclaim, which lives on under `b`,
    // and on `a`, which no longer lists it.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["a", "doubt"]);
    assert_eq!(on_hold(&evaluation), ["a", "doubt"]);

    // Act: the release, and `a` accepted as it reads now.
    project.release("bob", &hold);
    project.accept("alice", "a");

    // Assert
    assert!(project.evaluate().is_clean());
}

#[test]
fn adding_a_defeater_expires_that_nodes_own_acceptance_and_no_other_record() {
    // Arrange: everything accepted, and a hold on `other`.
    let argument = |on_leaf: &[&str]| {
        let mut argument = vec![
            block("objective", "root", "the claim", &["leaf", "other"], &[]),
            block("fiat", "leaf", "taken as given", &[], on_leaf),
            fiat("other", "also taken as given"),
        ];
        if !on_leaf.is_empty() {
            argument.push(fiat("doubt", "it was never given"));
        }
        argument
    };
    let mut project = Project::new(&argument(&[]));
    project.accept_all("alice");
    project.hold("bob", "other", "nor was this");
    let before = project.records();

    // Act: a counterclaim is hung from `leaf`.
    project.write(&argument(&["doubt"]));

    // Assert: `leaf` has a new local view, and its accept is of the earlier
    // one. The root lists the same text, so its accept still counts — it is
    // not blamed. No record changed, and the hold is in force as before.
    let evaluation = project.evaluate();
    assert_eq!(
        reasons(&evaluation, "leaf"),
        [BlameReason::ChangedSinceAccepted {
            by: vec![inka_core::judge::Judge {
                reviewer: "alice".to_owned(),
                display_name: None,
                frontend: inka_core::record::node::Frontend::Review,
            }]
        }]
    );
    assert_eq!(reasons(&evaluation, "root"), []);
    assert_eq!(the_hold(&evaluation).in_force_on, ["other"]);
    assert_eq!(project.records(), before);
}

#[test]
fn a_partly_reviewed_argument_evaluates_with_a_reason_for_each_node_that_has_one() {
    // Arrange: an accepted leaf, a not accepted one, a held one, a
    // counterclaim that stands, one that is defeated, and a root over all.
    let mut project = Project::new(&[
        block(
            "objective",
            "root",
            "the claim",
            &["approved", "unreviewed", "held"],
            &["standing", "defeated"],
        ),
        fiat("approved", "the first part"),
        fiat("unreviewed", "the second part"),
        fiat("held", "the third part"),
        fiat("standing", "a counterclaim nobody answered"),
        block(
            "fiat",
            "defeated",
            "a counterclaim that was answered",
            &[],
            &["answer"],
        ),
        fiat("answer", "the answer to it"),
    ]);
    for id in ["approved", "held", "defeated", "answer"] {
        project.accept("alice", id);
    }
    project.hold("bob", "held", "not shown");

    // Act
    let evaluation = project.evaluate();

    // Assert: every node is judged. The good ones, on either side:
    assert_eq!(evaluation.nodes.len(), 7);
    assert_eq!(good(&evaluation), ["answer", "approved", "defeated"]);
    // Each node whose cause is its own has it named.
    assert_eq!(
        reasons(&evaluation, "unreviewed"),
        [BlameReason::MissingAcceptance]
    );
    assert_eq!(on_hold(&evaluation), ["held"]);
    assert_eq!(
        reasons(&evaluation, "standing"),
        [
            BlameReason::MissingAcceptance,
            BlameReason::DefeaterStanding
        ]
    );
    // The root fails by its own cause too — nobody accepted it — and would
    // not be named if that were not so.
    assert_eq!(
        reasons(&evaluation, "root"),
        [BlameReason::MissingAcceptance]
    );
    assert_eq!(
        blamed(&evaluation),
        ["held", "root", "standing", "unreviewed"]
    );
    project.accept("alice", "root");
    assert_eq!(
        blamed(&project.evaluate()),
        ["held", "standing", "unreviewed"]
    );
}

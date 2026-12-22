//! What may be recorded, and when: each rule with an operation it takes and
//! one it refuses, through the function every front end records through.
//!
//! A refused operation writes nothing, and its message says what is missing.

use std::fs;

use inka_core::counting::Reviewing;
use inka_core::graph::Side;
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider, SignatureError};
use inka_core::judge::Judge;
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::recording::{self, Expected, HoldInForce, Operation, Refusal};
use inka_core::records::VIEWS_DIR;
use inka_core::review::{DecideError, Reviewer};
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

mod common;
use common::format3::{Project, block, fiat, good, the_hold};

/// `root` rests on `leaf` and `twin`, which say the same thing, and is
/// argued against by `doubt`, which is answered by `answer`.
fn argument() -> Vec<String> {
    vec![
        block(
            "objective",
            "root",
            "the claim",
            &["leaf", "twin"],
            &["doubt"],
        ),
        fiat("leaf", "taken as given"),
        fiat("twin", "taken as given"),
        block("fiat", "doubt", "the claim is too strong", &[], &["answer"]),
        fiat("answer", "the claim is as strong as the evidence"),
    ]
}

fn acceptance(target: &str, comment: Option<&str>) -> Operation {
    Operation::Accept {
        target: target.to_owned(),
        comment: comment.map(str::to_owned),
    }
}

fn hold(target: &str, comment: Option<&str>) -> Operation {
    Operation::Hold {
        target: target.to_owned(),
        comment: comment.map(str::to_owned),
    }
}

fn abstain(target: &str, comment: Option<&str>) -> Operation {
    Operation::Abstain {
        target: target.to_owned(),
        comment: comment.map(str::to_owned),
    }
}

/// What the store holds, to show a refusal wrote nothing: every record
/// file by its name with its bytes as they are on disk, and the name of
/// every stored view. Not the records as they read: a line appended twice
/// reads as one record, and would not show.
fn store(project: &Project) -> (Vec<(String, String)>, Vec<String>) {
    let names = |directory: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(directory)
            .map(|entries| {
                entries
                    .map(|entry| {
                        entry
                            .expect("an entry")
                            .file_name()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    let files = names(&project.store())
        .into_iter()
        .filter(|name| name != VIEWS_DIR)
        .map(|name| {
            let text = fs::read_to_string(project.store().join(&name)).expect("a record file");
            (name, text)
        })
        .collect();
    (files, names(&project.store().join(VIEWS_DIR)))
}

/// Applies an operation that must be refused by a rule, and checks that
/// nothing was written.
fn refused(project: &mut Project, approver: &str, operation: Operation) -> Refusal {
    let before = store(project);
    let shown = format!("{operation:?}");
    let error = project
        .apply(approver, operation)
        .expect_err(&format!("{shown} is refused"));
    assert_eq!(store(project), before, "{shown}: a refusal writes nothing");
    match error {
        DecideError::Refused(refusal) => refusal,
        other => panic!("{shown}: expected a rule to refuse, got {other}"),
    }
}

// --- What the page is sent ---------------------------------------------------

#[test]
fn the_page_names_the_cause_of_a_counterclaim_that_stands() {
    // Arrange: a counterclaim that lists nothing, accepted with the rest.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        fiat("doubt", "the claim is too strong"),
    ]);
    project.accept_all("alice");

    // Act
    let page = serde_json::to_value(wire::page(
        project.dir.path(),
        Some("bob"),
        inka_core::identity::Issuers::shipped(),
    ))
    .expect("a page serializes");

    // Assert: the counterclaim is standing, with its cause — not sent as
    // failing through nodes below it, of which it has none.
    let doubt = page["nodes"]
        .as_array()
        .expect("the page lists its nodes")
        .iter()
        .find(|node| node["id"] == "doubt")
        .expect("doubt is on the page");
    assert_eq!(
        doubt["status"],
        serde_json::json!({
            "state": "defeater_standing",
            "reasons": [{"cause": "defeater_standing"}],
        })
    );
    assert_eq!(doubt["blamed_below"], 0);
}

// --- A comment where one is required ---------------------------------------

#[test]
fn a_first_accept_and_a_first_abstain_need_no_comment() {
    let mut project = Project::new(&argument());

    let accept = project.record("alice", acceptance("leaf", None));
    let abstained = project.record("bob", abstain("leaf", None));

    assert_eq!(accept.label(), Label::Accept);
    assert_eq!(accept.comment(), None);
    assert_eq!(abstained.label(), Label::Abstain);
    assert_eq!(abstained.re(), None);
}

#[test]
fn a_hold_must_say_why() {
    let mut project = Project::new(&argument());

    // Refused without a comment.
    let refusal = refused(&mut project, "bob", hold("leaf", None));
    assert_eq!(refusal, Refusal::CommentRequired { label: Label::Hold });
    assert_eq!(
        refusal.to_string(),
        "a hold must say why: a comment is required"
    );

    // Taken with one.
    let placed = project.record("bob", hold("leaf", Some("not given at all")));
    assert_eq!(placed.label(), Label::Hold);
    assert_eq!(placed.comment(), Some("not given at all"));
}

#[test]
fn a_release_must_say_why() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");

    // Refused without a comment; the hold is in force as before.
    let refusal = refused(
        &mut project,
        "carol",
        Operation::Release {
            hold: placed.id(),
            comment: None,
        },
    );
    assert_eq!(
        refusal.to_string(),
        "a release must say why: a comment is required"
    );
    assert_eq!(the_hold(&project.evaluate()).in_force_on, ["leaf", "twin"]);

    // Taken with one, from anyone: there is no policy to say who may.
    let release = project.record(
        "carol",
        Operation::Release {
            hold: placed.id(),
            comment: Some("it was given after all".to_owned()),
        },
    );
    assert_eq!(release.label(), Label::Release);
    assert_eq!(release.re(), Some(placed.id()));
    assert_eq!(project.evaluate().holds, []);
}

#[test]
fn a_second_record_under_another_spelling_of_the_approvers_name_must_say_why() {
    // Arrange: an accept under one spelling of an address.
    let mut project = Project::new(&argument());
    project.accept("alice@example.com", "leaf");
    assert!(good(&project.evaluate()).contains(&"leaf"));

    // Refused: the same approver under another spelling already has a
    // record on the target, under either id it has. The refusal names the
    // approver as entered this time.
    for operation in [abstain("leaf", None), acceptance("twin", None)] {
        let refusal = refused(&mut project, "Alice@Example.com", operation);
        assert!(
            matches!(
                &refusal,
                Refusal::CommentRequiredAgain { approver, .. } if approver == "Alice@Example.com"
            ),
            "{refusal:?}"
        );
    }
    assert_eq!(
        refused(&mut project, "Alice@Example.com", abstain("leaf", None)).to_string(),
        "`Alice@Example.com` already has a record on `leaf` as it reads now: a further record \
         must say why, a comment is required"
    );

    // Taken with a comment, kept under the name as entered, in the file
    // the approver has — and it replaces the accept under the other
    // spelling: it is the approver's last judgement on the target.
    let abstained = project.record(
        "Alice@Example.com",
        abstain("leaf", Some("I looked too quickly")),
    );
    assert_eq!(abstained.approver(), "Alice@Example.com");
    let files: Vec<String> = fs::read_dir(project.store())
        .expect("lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name != VIEWS_DIR)
        .collect();
    assert_eq!(files, ["alice@example.com.jsonl"]);
    let evaluation = project.evaluate();
    assert!(!good(&evaluation).contains(&"leaf"), "{evaluation:?}");
    assert!(!good(&evaluation).contains(&"twin"), "{evaluation:?}");

    // A name that differs by more than case has no record there, and needs
    // no comment.
    project.record("alice@example.org", acceptance("leaf", None));

    // A hold is named in a refusal as it was entered on the hold.
    project.hold("Bob@Example.com", "answer", "it answers nothing");
    let refusal = refused(&mut project, "carol", acceptance("answer", None));
    let Refusal::OnHold { holds, .. } = &refusal else {
        panic!("expected a refusal for the hold, got {refusal:?}");
    };
    assert_eq!(
        holds,
        &[HoldInForce {
            by: in_review("Bob@Example.com"),
            comment: "it answers nothing".to_owned(),
            target: "fiat:answer".to_owned(),
        }]
    );
    // And its holder, under the other spelling, already has a record there.
    let refusal = refused(&mut project, "bob@example.com", abstain("answer", None));
    assert!(
        matches!(&refusal, Refusal::CommentRequiredAgain { approver, .. } if approver == "bob@example.com"),
        "{refusal:?}"
    );
}

#[test]
fn a_second_record_of_an_approver_on_a_target_must_say_why() {
    let mut project = Project::new(&argument());
    project.accept("alice", "leaf");

    // Refused: an abstain after her accept, and an accept of `twin`, which
    // is the same target — the same kind and hash — under another name.
    for operation in [abstain("leaf", None), acceptance("twin", None)] {
        let refusal = refused(&mut project, "alice", operation);
        assert!(
            matches!(&refusal, Refusal::CommentRequiredAgain { approver, .. } if approver == "alice"),
            "{refusal:?}"
        );
    }
    assert_eq!(
        refused(&mut project, "alice", abstain("leaf", None)).to_string(),
        "`alice` already has a record on `leaf` as it reads now: a further record must say \
         why, a comment is required"
    );

    // Taken with a comment; and bob, who has no record there, needs none.
    project.record("alice", abstain("leaf", Some("I looked too quickly")));
    project.record("bob", acceptance("leaf", None));
}

#[test]
fn a_record_on_the_same_node_after_its_text_changed_is_a_first_record() {
    let mut project = Project::new(&argument());
    project.accept("alice", "answer");

    // Act: reword the node; her record is on the earlier text.
    let mut reworded = argument();
    reworded[4] = fiat("answer", "the claim is exactly as strong as the evidence");
    project.write(&reworded);

    // Assert: not the same target, so no comment is asked for.
    project.record("alice", acceptance("answer", None));
}

#[test]
fn a_release_is_a_record_on_the_target_of_its_hold_for_the_releasers_next_record() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");
    project.release("alice", &placed);

    // The release carries the target of the hold, so alice already has a
    // record there: her accept of it must say why.
    let refusal = refused(&mut project, "alice", acceptance("leaf", None));
    assert!(matches!(refusal, Refusal::CommentRequiredAgain { .. }));
    project.record(
        "alice",
        acceptance("leaf", Some("with the objection answered")),
    );
}

// --- An acceptance and a hold in force ---------------------------------------

#[test]
fn an_acceptance_is_not_recorded_on_a_node_a_hold_is_in_force_on() {
    let mut project = Project::new(&argument());
    project.hold("bob", "leaf", "not given at all");
    project.hold("carol", "leaf", "nor shown");

    // Refused, on the held node and on the node with the same text, naming
    // each hold and who placed it.
    let refusal = refused(&mut project, "alice", acceptance("twin", None));
    assert_eq!(
        refusal,
        Refusal::OnHold {
            id: "twin".to_owned(),
            label: Label::Accept,
            holds: vec![
                HoldInForce {
                    by: in_review("bob"),
                    comment: "not given at all".to_owned(),
                    target: "fiat:leaf".to_owned(),
                },
                HoldInForce {
                    by: in_review("carol"),
                    comment: "nor shown".to_owned(),
                    target: "fiat:leaf".to_owned(),
                },
            ],
        }
    );
    assert_eq!(
        refusal.to_string(),
        "`twin` is on hold, and an accept is not recorded on it until every hold on it is \
         released: by ? bob in inka review on fiat:leaf (not given at all); by ? carol in inka \
         review on fiat:leaf (nor shown)"
    );

    // A node nothing holds takes its acceptance as before.
    project.record("alice", acceptance("answer", None));
}

#[test]
fn a_resolved_is_refused_on_a_held_node_of_the_con_side_too() {
    let mut project = Project::new(&argument());
    project.hold("bob", "doubt", "the doubt is not grounded");

    let refusal = refused(&mut project, "alice", acceptance("doubt", None));

    assert_eq!(
        refusal.to_string(),
        "`doubt` is on hold, and a resolved is not recorded on it until every hold on it is \
         released: by ? bob in inka review on fiat:doubt (the doubt is not grounded)"
    );
}

#[test]
fn a_hold_and_an_abstain_can_always_be_recorded() {
    let mut project = Project::new(&argument());
    project.hold("bob", "leaf", "not given at all");

    // Taken on a node a hold is in force on: another hold, and an abstain.
    let second = project.record("carol", hold("leaf", Some("nor shown")));
    let abstained = project.record("alice", abstain("leaf", None));

    assert_eq!(second.label(), Label::Hold);
    assert_eq!(abstained.label(), Label::Abstain);
    assert_eq!(project.evaluate().holds.len(), 2);
}

#[test]
fn after_the_release_the_acceptance_is_recorded() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");
    refused(&mut project, "alice", acceptance("leaf", None));

    project.release("bob", &placed);

    project.record("alice", acceptance("leaf", None));
    assert_eq!(good(&project.evaluate()), ["leaf", "twin"]);
}

// --- The label follows the side --------------------------------------------

#[test]
fn an_acceptance_is_an_accept_on_the_pro_side_and_a_resolved_on_the_con_side() {
    let mut project = Project::new(&argument());

    let on_pro = project.record("alice", acceptance("answer", None));
    let on_con = project.record("alice", acceptance("doubt", None));

    // `answer` is a defeater of a defeater: back on the pro side.
    assert_eq!((on_pro.label(), on_pro.side()), (Label::Accept, Side::Pro));
    assert_eq!(
        (on_con.label(), on_con.side()),
        (Label::Resolved, Side::Con)
    );
}

#[test]
fn a_node_on_neither_side_takes_no_record() {
    // Arrange: a block no objective reaches.
    let mut with_orphan = argument();
    with_orphan.push(fiat("orphan", "alone"));
    let mut project = Project::new(&with_orphan);
    let before = store(&project);

    // Act
    let error = project
        .apply("alice", acceptance("orphan", None))
        .expect_err("it is on neither side");

    // Assert
    assert!(matches!(error, DecideError::NoSide { .. }), "{error}");
    assert_eq!(store(&project), before);
}

// --- A node is judged from its own local view ------------------------------

#[test]
fn a_node_is_judged_while_what_it_lists_is_still_unestablished() {
    let mut project = Project::new(&argument());

    // Nothing below the root is accepted, and its counterclaim stands.
    let accept = project.record("alice", acceptance("root", None));

    assert_eq!(accept.label(), Label::Accept);
    assert_eq!(good(&project.evaluate()), [] as [&str; 0]);
}

// --- An abstain ------------------------------------------------------------

#[test]
fn an_abstain_replaces_the_approvers_earlier_acceptance_and_keeps_the_record() {
    let mut project = Project::new(&argument());
    let accept = project.accept("alice", "leaf");
    assert_eq!(good(&project.evaluate()), ["leaf", "twin"]);

    project.record("alice", abstain("leaf", Some("I looked too quickly")));

    // Her judgement is now the abstain. Nothing made the accept not to have
    // happened: it is still the first line of her file.
    assert_eq!(good(&project.evaluate()), [] as [&str; 0]);
    assert_eq!(project.records()[0], accept);
    assert_eq!(project.records().len(), 2);
}

#[test]
fn an_abstain_on_a_hold_leaves_the_hold_in_force_and_the_acceptance_of_its_writer_as_it_was() {
    // Arrange: alice accepts `leaf`, and then bob holds it.
    let mut project = Project::new(&argument());
    project.accept("alice", "leaf");
    assert!(good(&project.evaluate()).contains(&"leaf"));
    let placed = project.hold("bob", "leaf", "not given at all");
    assert!(!good(&project.evaluate()).contains(&"leaf"));

    // Act: alice states no judgement on whether the hold should be
    // released. She has a record on that target already, so she says why.
    let refusal = refused(
        &mut project,
        "alice",
        Operation::AbstainOnHold {
            hold: placed.id(),
            comment: None,
        },
    );
    assert!(
        matches!(refusal, Refusal::CommentRequiredAgain { .. }),
        "{refusal:?}"
    );
    let abstained = project.record(
        "alice",
        Operation::AbstainOnHold {
            hold: placed.id(),
            comment: Some("I cannot tell whether it is given".to_owned()),
        },
    );

    // Assert: it is about the hold: the hold's target, view hash and side,
    // and the hold by its identifier. The hold stays.
    assert_eq!(abstained.label(), Label::Abstain);
    assert_eq!(abstained.re(), Some(placed.id()));
    assert_eq!(abstained.target(), placed.target());
    assert_eq!(abstained.view_hash(), placed.view_hash());
    assert_eq!(abstained.side(), placed.side());
    assert_eq!(the_hold(&project.evaluate()).id, placed.id().to_string());
    assert!(!good(&project.evaluate()).contains(&"leaf"));

    // Act: the hold is released.
    project.release("carol", &placed);

    // Assert: alice's acceptance counts again. The abstain was about the
    // hold, and is not her last judgement on the node: read as one, it
    // would have replaced the accept and left `leaf` not accepted.
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert!(good(&evaluation).contains(&"leaf"), "{evaluation:?}");
    assert!(good(&evaluation).contains(&"twin"), "{evaluation:?}");

    // Refused: an identifier no hold has.
    let refusal = refused(
        &mut project,
        "alice",
        Operation::AbstainOnHold {
            hold: abstained.id(),
            comment: None,
        },
    );
    assert_eq!(
        refusal.to_string(),
        format!("no hold has the identifier {}", abstained.id())
    );
}

// --- A record is new --------------------------------------------------------

fn at(text: &str) -> inka_core::record::Timestamp {
    text.parse().expect("a valid timestamp")
}

/// The rule that refuses `operation` by `approver` at `timestamp`, having
/// checked that nothing was written.
fn refused_at(
    project: &mut Project,
    approver: &str,
    operation: Operation,
    timestamp: &str,
) -> Refusal {
    let before = store(project);
    let shown = format!("{operation:?}");
    let error = project
        .apply_at(approver, operation, at(timestamp))
        .expect_err(&format!("{shown} is refused"));
    assert_eq!(store(project), before, "{shown}: a refusal writes nothing");
    match error {
        DecideError::Refused(refusal) => refusal,
        other => panic!("{shown}: expected a rule to refuse, got {other}"),
    }
}

#[test]
fn a_hold_placed_again_at_the_instant_of_a_released_one_is_refused_and_not_reported_as_placed() {
    // Arrange: everything accepted; bob holds `leaf` at one instant, and
    // carol releases the hold.
    let mut project = Project::new(&argument());
    project.accept("alice", "leaf");
    let instant = "2026-12-07T12:00:00Z";
    let placed = project
        .apply_at("bob", hold("leaf", Some("not given at all")), at(instant))
        .expect("the hold is placed")
        .remove(0);
    project.release("carol", &placed);
    assert_eq!(project.evaluate().holds, []);
    assert!(good(&project.evaluate()).contains(&"leaf"));

    // Act: bob places the same hold again, at the same instant. Every field
    // is what it was, so the record would have the identifier of the one
    // that was released.
    let refusal = refused_at(
        &mut project,
        "bob",
        hold("leaf", Some("not given at all")),
        instant,
    );

    // Assert: refused, saying that the record is there already and that
    // trying again makes a new one. Had it been appended, the store would
    // have kept it where the first stood, the release would still have
    // ended it, and `leaf` would have gone on being accepted under a hold
    // reported as placed.
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: placed.id(),
            label: Label::Hold
        }
    );
    assert_eq!(
        refusal.to_string(),
        format!(
            "the hold {} is already recorded: this is the same record, written again, and it \
             would change nothing; try again, and a record made at another time is a new one",
            placed.id()
        )
    );
    assert_eq!(project.evaluate().holds, []);

    // Act: again, a second later.
    let again = project
        .apply_at(
            "bob",
            hold("leaf", Some("not given at all")),
            at("2026-12-07T12:00:01Z"),
        )
        .expect("a hold at another instant is a new record")
        .remove(0);

    // Assert: a new hold, in force.
    assert_ne!(again.id(), placed.id());
    assert_eq!(the_hold(&project.evaluate()).id, again.id().to_string());
    assert!(!good(&project.evaluate()).contains(&"leaf"));
}

#[test]
fn any_record_said_again_at_the_same_instant_is_refused_whatever_its_label() {
    let mut project = Project::new(&argument());
    let instant = "2026-12-07T12:00:00Z";

    // An accept, an abstain after it, and the accept again: appended, the
    // accept would have stayed before the abstain, and counted for nothing.
    let accept = project
        .apply_at("alice", acceptance("leaf", Some("as given")), at(instant))
        .expect("the accept is recorded")
        .remove(0);
    project.record("alice", abstain("leaf", Some("I looked too quickly")));
    assert!(!good(&project.evaluate()).contains(&"leaf"));
    let refusal = refused_at(
        &mut project,
        "alice",
        acceptance("leaf", Some("as given")),
        instant,
    );
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: accept.id(),
            label: Label::Accept
        }
    );
    assert!(!good(&project.evaluate()).contains(&"leaf"));

    // An abstain, an accept after it, and the abstain again.
    let abstained = project
        .apply_at(
            "bob",
            abstain("answer", Some("not mine to say")),
            at(instant),
        )
        .expect("the abstain is recorded")
        .remove(0);
    project.record("bob", acceptance("answer", Some("on reflection")));
    let refusal = refused_at(
        &mut project,
        "bob",
        abstain("answer", Some("not mine to say")),
        instant,
    );
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: abstained.id(),
            label: Label::Abstain
        }
    );

    // An abstain on a hold, said twice.
    let placed = project.hold("carol", "doubt", "not grounded");
    let on_hold = || Operation::AbstainOnHold {
        hold: placed.id(),
        comment: Some("I cannot tell".to_owned()),
    };
    let first = project
        .apply_at("dave", on_hold(), at(instant))
        .expect("the abstain on the hold is recorded")
        .remove(0);
    let refusal = refused_at(&mut project, "dave", on_hold(), instant);
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: first.id(),
            label: Label::Abstain
        }
    );

    // A release said twice never comes to it: the hold is released, and
    // that is what the second is told.
    let release = || Operation::Release {
        hold: placed.id(),
        comment: Some("it is grounded".to_owned()),
    };
    project
        .apply_at("erin", release(), at(instant))
        .expect("the release is recorded");
    let refusal = refused_at(&mut project, "erin", release(), instant);
    assert_eq!(refusal, Refusal::AlreadyReleased { id: placed.id() });

    // The same words at another instant are another record, and it takes
    // effect: alice's abstain was her last judgement on `leaf`, nobody else
    // has accepted it, and now it is accepted.
    assert!(!good(&project.evaluate()).contains(&"leaf"));
    let fresh = project
        .apply_at(
            "alice",
            acceptance("leaf", Some("as given")),
            at("2026-12-07T12:00:01Z"),
        )
        .expect("a record at another instant is new")
        .remove(0);
    assert_ne!(fresh.id(), accept.id());
    assert!(project.records().contains(&fresh));
    assert!(good(&project.evaluate()).contains(&"leaf"));
}

#[test]
fn the_same_words_at_the_same_instant_by_another_approver_are_another_record() {
    // Arrange: alice accepts `leaf` and then abstains, so nothing accepts
    // it.
    let mut project = Project::new(&argument());
    let instant = "2026-12-07T12:00:00Z";
    let hers = project
        .apply_at("alice", acceptance("leaf", Some("as given")), at(instant))
        .expect("the accept is recorded")
        .remove(0);
    project.record("alice", abstain("leaf", Some("I looked too quickly")));
    assert!(!good(&project.evaluate()).contains(&"leaf"));

    // Act: frank says the same, at the same instant.
    let his = project
        .apply_at("frank", acceptance("leaf", Some("as given")), at(instant))
        .expect("another approver's record is new")
        .remove(0);

    // Assert: his own record, which counts.
    assert_ne!(his.id(), hers.id());
    assert_eq!(his.approver(), "frank");
    assert!(good(&project.evaluate()).contains(&"leaf"));
}

#[test]
fn a_record_said_again_without_a_comment_is_told_it_is_there_and_not_to_say_why() {
    // Arrange: a first accept, which needs no comment.
    let mut project = Project::new(&argument());
    let instant = "2026-12-07T12:00:00Z";
    let accept = project
        .apply_at("alice", acceptance("leaf", None), at(instant))
        .expect("a first accept needs no comment")
        .remove(0);

    // Act & Assert: the same again, at the same instant. It is the record
    // that is there — with a comment it would be another.
    let refusal = refused_at(&mut project, "alice", acceptance("leaf", None), instant);
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: accept.id(),
            label: Label::Accept
        }
    );

    // Act & Assert: without a comment at another instant it is a further
    // record on the target, and that must say why.
    let refusal = refused_at(
        &mut project,
        "alice",
        acceptance("leaf", None),
        "2026-12-07T12:00:01Z",
    );
    assert!(
        matches!(&refusal, Refusal::CommentRequiredAgain { approver, .. } if approver == "alice"),
        "{refusal:?}"
    );
    // The same for a record about a hold.
    let placed = project.hold("bob", "doubt", "not grounded");
    let on_hold = || Operation::AbstainOnHold {
        hold: placed.id(),
        comment: None,
    };
    let first = project
        .apply_at("carol", on_hold(), at(instant))
        .expect("a first abstain needs no comment")
        .remove(0);
    assert_eq!(
        refused_at(&mut project, "carol", on_hold(), instant),
        Refusal::AlreadyRecorded {
            id: first.id(),
            label: Label::Abstain
        }
    );
    assert!(matches!(
        refused_at(&mut project, "carol", on_hold(), "2026-12-07T12:00:01Z"),
        Refusal::CommentRequiredAgain { .. }
    ));
}

#[test]
fn an_acceptance_said_again_after_a_hold_is_told_it_is_recorded_and_a_new_one_that_it_is_on_hold() {
    // Arrange: alice accepts `leaf`, and then bob holds it.
    let mut project = Project::new(&argument());
    let instant = "2026-12-07T12:00:00Z";
    let accept = project
        .apply_at("alice", acceptance("leaf", None), at(instant))
        .expect("the accept is recorded")
        .remove(0);
    project.hold("bob", "leaf", "not given at all");

    // Act & Assert: the same acceptance again, at the same instant, is the
    // record that is there. It is told so — not that the hold placed since
    // stands in the way of a new one.
    let refusal = refused_at(&mut project, "alice", acceptance("leaf", None), instant);
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: accept.id(),
            label: Label::Accept
        }
    );

    // Act & Assert: the same request a second later is another acceptance,
    // and that one the hold refuses — before it is asked to say why.
    let refusal = refused_at(
        &mut project,
        "alice",
        acceptance("leaf", None),
        "2026-12-07T12:00:01Z",
    );
    assert!(
        matches!(&refusal, Refusal::OnHold { id, label: Label::Accept, .. } if id == "leaf"),
        "{refusal:?}"
    );
    let refusal = refused_at(
        &mut project,
        "alice",
        acceptance("leaf", Some("all the same")),
        "2026-12-07T12:00:01Z",
    );
    assert!(matches!(refusal, Refusal::OnHold { .. }), "{refusal:?}");
}

#[test]
fn a_reattachment_whose_new_hold_is_already_recorded_is_refused_with_nothing_written() {
    // Arrange: bob holds the root twice, in the same words. The root is
    // replaced, so both holds are in force on no node.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let first = project.hold("bob", "root", "too strong");
    let second = project.hold("bob", "root", "too strong");
    assert_ne!(first.id(), second.id());
    project.write(&[
        block("objective", "other", "another claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let instant = "2026-12-07T12:00:00Z";
    let reattach = |hold: &Record| Operation::Reattach {
        hold: hold.id(),
        to: "other".to_owned(),
        comment: None,
    };
    let written = project
        .apply_at("carol", reattach(&first), at(instant))
        .expect("the first hold is reattached");
    assert_eq!(written.len(), 2);
    let moved = written[0].clone();

    // Act: the second is reattached to the same node at the same instant.
    // The new hold would quote the same holder, target and words, and so be
    // the record the first reattachment wrote.
    let refusal = refused_at(&mut project, "carol", reattach(&second), instant);

    // Assert: refused whole — neither the hold nor the release of the
    // second is written — and the second still fails the overall result.
    assert_eq!(
        refusal,
        Refusal::AlreadyRecorded {
            id: moved.id(),
            label: Label::Hold
        }
    );
    let evaluation = project.evaluate();
    let unreleased: Vec<&str> = evaluation
        .holds
        .iter()
        .map(|hold| hold.id.as_str())
        .collect();
    assert_eq!(
        unreleased,
        [second.id().to_string(), moved.id().to_string()]
    );

    // A hold that is released is not reattached again at any instant: the
    // rule for a release refuses first.
    let refusal = refused_at(&mut project, "carol", reattach(&first), instant);
    assert_eq!(refusal, Refusal::AlreadyReleased { id: first.id() });
}

// --- A release -------------------------------------------------------------

#[test]
fn a_release_ends_the_hold_it_names_and_no_other_and_only_once() {
    let mut project = Project::new(&argument());
    let first = project.hold("bob", "leaf", "not given at all");
    let second = project.hold("carol", "answer", "it answers nothing");

    project.release("alice", &first);

    // Only that one ended.
    assert_eq!(the_hold(&project.evaluate()).id, second.id().to_string());

    // Refused: there is nothing left for a second release to end.
    let refusal = refused(
        &mut project,
        "alice",
        Operation::Release {
            hold: first.id(),
            comment: Some("again".to_owned()),
        },
    );
    assert_eq!(
        refusal.to_string(),
        format!("the hold {} is already released", first.id())
    );
    // Refused: a record that is not a hold cannot be released.
    let accept = project.accept("dave", "leaf");
    let refusal = refused(
        &mut project,
        "alice",
        Operation::Release {
            hold: accept.id(),
            comment: Some("take it back".to_owned()),
        },
    );
    assert!(matches!(refusal, Refusal::NoSuchHold { .. }));
}

// --- Reattaching -----------------------------------------------------------

/// A hold on a root that was then replaced by another root, under another
/// name and with another text: in force on no node.
fn failing_hold() -> (Project, Record) {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "root", "the claim is too strong");
    project.write(&[
        block(
            "objective",
            "restated",
            "the claim, restated",
            &["leaf"],
            &["doubt"],
        ),
        fiat("leaf", "taken as given"),
        block("fiat", "doubt", "the claim is too strong", &[], &["answer"]),
        fiat("answer", "the claim is as strong as the evidence"),
    ]);
    assert!(the_hold(&project.evaluate()).fails);
    (project, placed)
}

#[test]
fn reattaching_is_a_new_hold_that_quotes_the_old_one_and_a_release_that_names_the_new() {
    let (mut project, old) = failing_hold();

    // Act: onto a node of the side the old hold was on.
    let written = project
        .apply(
            "carol",
            Operation::Reattach {
                hold: old.id(),
                to: "restated".to_owned(),
                comment: Some("it is the same claim".to_owned()),
            },
        )
        .expect("the hold is reattached");

    // Assert: two records, a hold and a release, both carol's.
    let [new, release] = written.as_slice() else {
        panic!("expected a hold and a release, got {written:?}");
    };
    assert_eq!(new.label(), Label::Hold);
    assert_eq!(new.approver(), "carol");
    assert_eq!(new.target().to_string(), "objective:restated");
    assert_eq!(
        new.comment(),
        Some(
            "reattached from the hold of bob on objective:root: the claim is too strong\n\
             it is the same claim"
        )
    );
    assert_eq!(release.label(), Label::Release);
    assert_eq!(release.re(), Some(old.id()));
    assert_eq!(
        release.comment(),
        Some(format!("reattached to objective:restated as {}", new.id()).as_str())
    );
    // The old hold is released, the new one is in force on the chosen node,
    // and nothing fails the overall result.
    let evaluation = project.evaluate();
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, new.id().to_string());
    assert_eq!(standing.in_force_on, ["restated"]);
    assert!(!standing.fails);
}

#[test]
fn a_node_of_the_other_side_is_refused_as_the_place_to_reattach_a_hold() {
    let (mut project, old) = failing_hold();

    // The old hold was on the pro side; `doubt` is on the con side.
    let refusal = refused(
        &mut project,
        "carol",
        Operation::Reattach {
            hold: old.id(),
            to: "doubt".to_owned(),
            comment: None,
        },
    );

    assert_eq!(
        refusal,
        Refusal::OtherSide {
            to: "doubt".to_owned(),
            to_side: Side::Con,
            hold_side: Side::Pro,
        }
    );
    assert_eq!(
        refusal.to_string(),
        "`doubt` is on the con side and the hold was placed on the pro side: a hold is \
         reattached to a node of its own side"
    );
    assert!(the_hold(&project.evaluate()).fails);
}

#[test]
fn a_hold_that_does_not_fail_the_overall_result_is_released_not_reattached() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");

    let refusal = refused(
        &mut project,
        "carol",
        Operation::Reattach {
            hold: placed.id(),
            to: "answer".to_owned(),
            comment: None,
        },
    );

    assert_eq!(
        refusal.to_string(),
        format!(
            "the hold {} is in force on leaf, twin: only a hold that fails the overall result \
             is reattached; release it to end it",
            placed.id()
        )
    );
}

// --- Read, decided and written as one ---------------------------------------

/// A project held in memory under `project`, whose argument is
/// `argument`. Nothing is on disk.
fn in_memory(argument: &[String]) -> inka_core::storage::InMemory {
    let storage = inka_core::storage::InMemory::new();
    storage.put(
        "project/inka.toml",
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    );
    storage.put("project/argument/a.inka", argument.concat());
    storage
}

/// Applies `operation` for `approver` to the project `storage` holds,
/// through `through`: the storage itself, or its state held at a moment.
fn apply_through<S: inka_core::storage::Storage>(
    storage: &inka_core::storage::InMemory,
    through: &S,
    approver: &str,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let project = std::path::Path::new("project");
    let argument =
        inka_core::argument::load_argument_with(project, storage).expect("the project loads");
    let store = inka_core::records::store_dir(project, argument.view.format);
    let reviewer = Reviewer {
        storage: through,
        records_dir: &store,
        approver,
        phase: "",
        policy_canonical: None,
        frontend: Frontend::Serve,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    inka_core::recording::apply(
        &reviewer,
        &argument.view,
        &argument.evidence,
        None,
        operation,
        format!("2026-12-07T09:00:{second:02}Z")
            .parse()
            .expect("a valid timestamp"),
    )
}

/// Every file `storage` holds under the records of its project, with its
/// text.
fn held(storage: &inka_core::storage::InMemory) -> Vec<(String, String)> {
    use inka_core::storage::{EntryKind, ReadText};

    let mut found = Vec::new();
    let mut directories = vec![std::path::PathBuf::from("project/records")];
    while let Some(directory) = directories.pop() {
        for entry in storage.list(&directory).unwrap_or_default() {
            if entry.kind == EntryKind::Directory {
                directories.push(entry.path);
            } else {
                let text =
                    String::from_utf8(storage.get(&entry.path).expect("held")).expect("text");
                found.push((entry.path.to_string_lossy().replace('\\', "/"), text));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_record_that_lands_after_the_store_was_checked_stops_the_operation_and_nothing_is_written() {
    use inka_core::storage::Pinned;

    // Arrange: bob holds `leaf`. An operation checks the store, as a front
    // end does before it decides, and its state is held as it was then.
    let storage = in_memory(&argument());
    let placed = apply_through(
        &storage,
        &storage,
        "bob",
        hold("leaf", Some("not given")),
        1,
    )
    .expect("the hold is placed")
    .remove(0);
    let store = std::path::Path::new("project/records");
    inka_core::records::load_with(
        store,
        inka_core::manifest::Format::V3,
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the store is checked");
    let checked = Pinned::new(&storage);

    // Act: carol releases the hold through the same storage, and then the
    // operation that checked before the release asks to accept `leaf`.
    apply_through(
        &storage,
        &storage,
        "carol",
        Operation::Release {
            hold: placed.id(),
            comment: Some("it is given".to_owned()),
        },
        2,
    )
    .expect("the release is recorded");
    let before = held(&storage);
    let error = apply_through(&storage, &checked, "alice", acceptance("leaf", None), 3)
        .expect_err("the store is not the one that was checked");

    // Assert: the rules were applied to the records as they are now — the
    // hold is released, so the acceptance is not refused for it — and the
    // write is conditional on the records as they were checked: it does not
    // happen, and neither the record nor its view is written.
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::records::StoreError::Changed { .. })
        ),
        "{error}"
    );
    assert_eq!(held(&storage), before);

    // Act & Assert: checked again, the same operation is recorded.
    inka_core::records::load_with(
        store,
        inka_core::manifest::Format::V3,
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the store is checked");
    let written = apply_through(
        &storage,
        &Pinned::new(&storage),
        "alice",
        acceptance("leaf", None),
        4,
    )
    .expect("the approval is recorded");
    assert_eq!(written.len(), 1);
    assert_eq!(held(&storage).len(), before.len() + 1);
}

#[test]
fn the_two_records_of_a_reattachment_are_one_conditional_write() {
    use inka_core::storage::Pinned;

    // Arrange: a hold on a root that is then replaced, so that it fails the
    // overall result.
    let storage = in_memory(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let old = apply_through(
        &storage,
        &storage,
        "bob",
        hold("root", Some("too strong")),
        1,
    )
    .expect("the hold is placed")
    .remove(0);
    storage.put(
        "project/argument/a.inka",
        [
            block("objective", "other", "another claim", &["leaf"], &[]),
            fiat("leaf", "taken as given"),
        ]
        .concat(),
    );
    // A new reading of the project: the argument has changed under the old.
    let storage = {
        let fresh = inka_core::storage::InMemory::new();
        for path in ["project/inka.toml", "project/argument/a.inka"] {
            fresh.put(path, storage.get(std::path::Path::new(path)).expect("held"));
        }
        for (path, text) in held(&storage) {
            fresh.put(path, text);
        }
        fresh
    };
    let reattach = || Operation::Reattach {
        hold: old.id(),
        to: "other".to_owned(),
        comment: None,
    };
    let store = std::path::Path::new("project/records");
    let carols = store.join("carol.jsonl");

    // Act: the store is checked, another record lands, and the
    // reattachment is asked for.
    inka_core::records::load_with(
        store,
        inka_core::manifest::Format::V3,
        &storage,
        inka_core::identity::Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the store is checked");
    let checked = Pinned::new(&storage);
    apply_through(&storage, &storage, "dave", acceptance("leaf", None), 2)
        .expect("the approval is recorded");
    let before = held(&storage);
    let error = apply_through(&storage, &checked, "carol", reattach(), 3)
        .expect_err("the store is not the one that was checked");

    // Assert: neither the new hold nor the release, nor the view of the new
    // hold.
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::records::StoreError::Changed { .. })
        ),
        "{error}"
    );
    assert_eq!(held(&storage), before);
    assert_eq!(storage.get(&carols), None);

    // Act: on the store as it is.
    let written =
        apply_through(&storage, &storage, "carol", reattach(), 4).expect("the hold is reattached");

    // Assert: both records in carol's file, the hold first, and the view the
    // new hold names beside them: one write.
    let lines: Vec<String> = written
        .iter()
        .map(|record| serde_json::to_string(record).expect("JSON"))
        .collect();
    assert_eq!(written.len(), 2);
    assert_eq!(
        String::from_utf8(storage.get(&carols).expect("carol's records")).expect("text"),
        format!("{}\n{}\n", lines[0], lines[1])
    );
    assert_eq!(held(&storage).len(), before.len() + 2);
}

// --- A storage that can be watched, paused and made to fail -----------------

/// What one write handed to the storage: each file with its whole content.
type Written = Vec<(std::path::PathBuf, String)>;

/// What a test has happen while an operation is paused.
type Pause<'h> = Box<dyn FnOnce(&Probe<'h>) + 'h>;

/// A project held in memory whose writes a test can watch and interfere
/// with: every write that reaches it is kept, one of them can be made to
/// fail, and an operation can be paused right after the rules have read the
/// store, for something else to happen through the same storage.
struct Probe<'h> {
    inner: inka_core::storage::InMemory,
    /// Every write that reached the storage, failed or not, in order.
    writes: std::cell::RefCell<Vec<Written>>,
    /// The write, counted from one, that fails; none does when `None`.
    fails_at: std::cell::Cell<Option<usize>>,
    /// How many times the directory of the stored views has been listed. A
    /// reading of the store ends with that listing, and an operation reads
    /// the store twice before it decides: once into the state, once for the
    /// rules.
    views_listed: std::cell::Cell<usize>,
    /// What runs once, right after the second listing of the views: when
    /// the rules of the first operation have read the store, and before
    /// that operation writes.
    after_the_rules_read: std::cell::RefCell<Option<Pause<'h>>>,
}

impl Probe<'_> {
    fn over(inner: inka_core::storage::InMemory) -> Self {
        Self {
            inner,
            writes: std::cell::RefCell::default(),
            fails_at: std::cell::Cell::new(None),
            views_listed: std::cell::Cell::new(0),
            after_the_rules_read: std::cell::RefCell::new(None),
        }
    }

    /// Applies `operation` for `approver` through this storage, shared with
    /// every other operation applied through it.
    fn apply(
        &self,
        approver: &str,
        operation: Operation,
        second: u32,
    ) -> Result<Vec<Record>, DecideError> {
        apply_through(&self.inner, self, approver, operation, second)
    }

    /// The text of the record file of `approver`, read past the state.
    fn records_of(&self, approver: &str) -> Option<String> {
        let path = std::path::Path::new("project/records").join(format!("{approver}.jsonl"));
        self.inner
            .get(&path)
            .map(|content| String::from_utf8(content).expect("text"))
    }
}

impl inka_core::storage::ReadText for Probe<'_> {
    fn read(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn list(&self, dir: &std::path::Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        let listed = self.inner.list(dir);
        if dir.ends_with(VIEWS_DIR) {
            self.views_listed.set(self.views_listed.get() + 1);
            if self.views_listed.get() == 2 {
                let pause = self.after_the_rules_read.borrow_mut().take();
                if let Some(pause) = pause {
                    pause(self);
                }
            }
        }
        listed
    }
}

impl inka_core::storage::Storage for Probe<'_> {
    type State = <inka_core::storage::InMemory as inka_core::storage::Storage>::State;

    fn state(&self) -> Self::State {
        self.inner.state()
    }

    fn take_in(&self, state: &mut Self::State, read: inka_core::storage::Read<'_>) {
        self.inner.take_in(state, read);
    }

    fn take_in_written(
        &self,
        state: &mut Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) {
        self.inner.take_in_written(state, files);
    }

    fn write(
        &self,
        state: &Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) -> Result<(), inka_core::storage::WriteError> {
        let written: Written = files
            .iter()
            .map(|file| {
                (
                    file.path.to_owned(),
                    String::from_utf8(file.content.to_owned()).expect("text"),
                )
            })
            .collect();
        let count = {
            let mut writes = self.writes.borrow_mut();
            writes.push(written);
            writes.len()
        };
        if self.fails_at.get() == Some(count) {
            return Err(inka_core::storage::WriteError::Io {
                path: files[0].path.to_owned(),
                source: std::io::Error::other("no space left on the device"),
            });
        }
        self.inner.write(state, files)
    }
}

#[test]
fn a_hold_placed_through_the_same_storage_after_the_rules_were_applied_stops_the_acceptance() {
    // Arrange: one storage, shared by every operation. Alice asks to
    // accept `leaf`; when her rules have read the store, and before she
    // writes, bob holds `leaf` through the same storage.
    let probe = Probe::over(in_memory(&argument()));
    *probe.after_the_rules_read.borrow_mut() = Some(Box::new(|probe: &Probe<'_>| {
        probe
            .apply("bob", hold("leaf", Some("not given at all")), 2)
            .expect("the hold is placed");
    }));

    // Act
    let error = probe
        .apply("alice", acceptance("leaf", None), 1)
        .expect_err("a hold was placed after the rules were applied");

    // Assert: the acceptance is not recorded. A storage takes in what is
    // written through it, so its state at the time of the write includes
    // the hold; the write is conditional on the state as it was when the
    // rules read the store, which does not.
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::records::StoreError::Changed { .. })
        ),
        "{error}"
    );
    assert_eq!(probe.records_of("alice"), None);
    assert_eq!(
        probe
            .records_of("bob")
            .expect("bob's records")
            .lines()
            .count(),
        1
    );
    // Alice's write was asked of the storage and refused by it: bob's, and
    // then hers, which stored nothing.
    assert_eq!(probe.writes.borrow().len(), 2);

    // Act & Assert: asked again, the acceptance is refused by the rule, for
    // the hold it now reads.
    let error = probe
        .apply("alice", acceptance("leaf", None), 3)
        .expect_err("the hold is in force");
    assert!(
        matches!(error, DecideError::Refused(Refusal::OnHold { .. })),
        "{error}"
    );
    assert_eq!(probe.records_of("alice"), None);
}

#[test]
fn operations_in_sequence_through_one_storage_are_each_recorded() {
    // Arrange & Act: a hold, its release, another hold and its release,
    // and then an acceptance, all through one storage and on one node.
    let probe = Probe::over(in_memory(&argument()));
    let first = probe
        .apply("bob", hold("leaf", Some("not given at all")), 1)
        .expect("the hold is placed")
        .remove(0);
    probe
        .apply(
            "carol",
            Operation::Release {
                hold: first.id(),
                comment: Some("it is given".to_owned()),
            },
            2,
        )
        .expect("the release is recorded");
    let second = probe
        .apply("bob", hold("leaf", Some("still not given")), 3)
        .expect("a second hold is placed");
    probe
        .apply(
            "carol",
            Operation::Release {
                hold: second[0].id(),
                comment: Some("it is given, again".to_owned()),
            },
            4,
        )
        .expect("the second release is recorded");
    probe
        .apply("alice", acceptance("leaf", None), 5)
        .expect("nothing holds the node any more");

    // Assert: each operation was one write, and all of them are stored.
    assert_eq!(probe.writes.borrow().len(), 5);
    assert_eq!(probe.records_of("bob").expect("bob's").lines().count(), 2);
    assert_eq!(
        probe.records_of("carol").expect("carol's").lines().count(),
        2
    );
    assert_eq!(
        probe.records_of("alice").expect("alice's").lines().count(),
        1
    );
}

/// A storage over a project in which the hold returned fails the overall
/// result: it was placed on a root that has since been replaced.
fn probe_with_a_failing_hold<'h>() -> (Probe<'h>, Record) {
    let before = in_memory(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let old = apply_through(&before, &before, "bob", hold("root", Some("too strong")), 1)
        .expect("the hold is placed")
        .remove(0);
    // A new reading of the project, with the root replaced.
    let after = in_memory(&[
        block("objective", "other", "another claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    for (path, text) in held(&before) {
        after.put(path, text);
    }
    (Probe::over(after), old)
}

#[test]
fn the_two_records_of_a_reattachment_reach_the_storage_in_one_write_or_not_at_all() {
    let reattach = |old: &Record| Operation::Reattach {
        hold: old.id(),
        to: "other".to_owned(),
        comment: None,
    };
    let labels = |text: &str| -> Vec<String> {
        text.lines()
            .map(|line| {
                let record: serde_json::Value = serde_json::from_str(line).expect("JSON");
                record["label"].as_str().expect("a label").to_owned()
            })
            .collect()
    };

    // One write, with both records in it: were the hold and the release two
    // writes, the second would be the one made to fail here, and the hold
    // would be stored without its release.
    let (probe, old) = probe_with_a_failing_hold();
    probe.fails_at.set(Some(2));
    let written = probe
        .apply("carol", reattach(&old), 2)
        .expect("the reattachment is one write");
    assert_eq!(written.len(), 2);
    {
        let writes = probe.writes.borrow();
        assert_eq!(writes.len(), 1, "{writes:?}");
        let carols = writes[0]
            .iter()
            .find(|(path, _)| path.ends_with("carol.jsonl"))
            .expect("the write holds carol's record file");
        assert_eq!(labels(&carols.1), ["hold", "release"]);
        // The view the new hold names is in the same write, before it.
        assert!(
            writes[0][0].0.to_string_lossy().contains("views"),
            "{writes:?}"
        );
    }
    assert_eq!(
        labels(&probe.records_of("carol").expect("carol's records")),
        ["hold", "release"]
    );

    // The write fails: nothing of the reattachment is stored, neither
    // record and no view, and the old hold stands as it did.
    let (probe, old) = probe_with_a_failing_hold();
    let before = held(&probe.inner);
    probe.fails_at.set(Some(1));
    let error = probe
        .apply("carol", reattach(&old), 2)
        .expect_err("the storage cannot be written");
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::records::StoreError::Write { .. })
        ),
        "{error}"
    );
    assert_eq!(probe.writes.borrow().len(), 1);
    assert_eq!(probe.records_of("carol"), None);
    assert_eq!(held(&probe.inner), before);

    // The fault is gone, and the same operation is asked for again: exactly
    // one hold and one release, in one write.
    probe.fails_at.set(None);
    let written = probe
        .apply("carol", reattach(&old), 3)
        .expect("the hold is reattached");
    assert_eq!(written.len(), 2);
    assert_eq!(probe.writes.borrow().len(), 2);
    assert_eq!(
        labels(&probe.records_of("carol").expect("carol's records")),
        ["hold", "release"]
    );
    // And not a second time: the old hold is released.
    let error = probe
        .apply("carol", reattach(&old), 4)
        .expect_err("the old hold is released");
    assert!(
        matches!(error, DecideError::Refused(Refusal::AlreadyReleased { .. })),
        "{error}"
    );
    assert_eq!(probe.writes.borrow().len(), 2);
}

// --- One function for every front end --------------------------------------

#[test]
fn the_command_line_and_the_server_reach_the_rules_through_the_same_function() {
    // Arrange: a hold on `leaf`.
    let mut project = Project::new(&argument());
    project.hold("bob", "leaf", "not given at all");
    let before = store(&project);
    let loaded = project.argument();
    let leaf = loaded.view.node("leaf").expect("leaf is projected");
    let hash = inka_core::hash::LocalView::of_node(&loaded.view, leaf, None)
        .expect("a local view")
        .view_hash();
    let records_dir = project.store();

    // Act: an acceptance the way `inka review` records one...
    let storage = inka_core::storage::WorkingTree::new(project.dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &records_dir,
        approver: "alice",
        phase: "",
        policy_canonical: None,
        frontend: Frontend::ReviewArgs,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let from_review = recording::apply(
        &reviewer,
        &loaded.view,
        &loaded.evidence,
        Expected::default(),
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        "2026-12-08T00:00:00Z".parse().expect("a valid timestamp"),
    )
    .expect_err("the node is on hold");
    // ...and the way the served page records one.
    let from_serve = wire::decide(
        project.dir.path(),
        "alice",
        DecisionRequest {
            target: Some("leaf".to_owned()),
            view_hash: Some(hash.to_string()),
            side: loaded.view.node("leaf").and_then(|node| node.side),
            decision: DecisionData::Accept { comment: None },
        },
        "2026-12-08T00:00:00Z".parse().expect("a valid timestamp"),
        inka_core::identity::Issuers::shipped(),
        None,
    );

    // Assert: the same rule refuses both, in the same words, and neither
    // wrote anything.
    let message = "`leaf` is on hold, and an accept is not recorded on it until every hold on \
                   it is released: by ? bob in inka review on fiat:leaf (not given at all)";
    assert!(matches!(from_review, DecideError::Refused(_)));
    assert_eq!(from_review.to_string(), message);
    assert_eq!(
        from_serve,
        DecisionResponse::Refused {
            comment_required: None,
            message: message.to_owned()
        }
    );
    assert_eq!(store(&project), before);
}

// --- Signed with the key on the device ---------------------------------------

/// The device of `iwata`, whose certificate from the current test issuer is
/// valid on 2026-12-07, the day [`Project`] records on.
fn iwata_s_device() -> Device {
    let key = test_issuer::device_key(3);
    let certificate = Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata Satoru",
        // 2026-12-07T00:00:00Z up to 2026-12-08T00:00:00Z.
        valid_after: 1_796_601_600,
        valid_before: 1_796_688_000,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 1_796_601_600).expect("the device signs")
}

#[test]
fn every_record_a_reviewer_with_a_device_writes_is_signed_by_it_and_verifies() {
    // Arrange
    let mut project = Project::new(&argument());
    let device = iwata_s_device();

    // Act: a hold and an acceptance.
    let holds = project
        .apply_signed(
            "iwata",
            Some(&device),
            hold("leaf", Some("why so")),
            at("2026-12-07T08:30:00Z"),
        )
        .expect("the holds record");
    let accept = project
        .apply_signed(
            "iwata",
            Some(&device),
            acceptance("answer", None),
            at("2026-12-07T08:31:00Z"),
        )
        .expect("the acceptance records");

    // Assert: each is signed as written, and verifies as read back.
    for record in holds.iter().chain(&accept) {
        let signer = record.signer().expect("the record is signed");
        assert!(signer.same_reviewer(device.signer()));
    }
    let read = project.records();
    assert_eq!(read.len(), holds.len() + accept.len());
    assert!(read.iter().all(|record| {
        record
            .signer()
            .is_some_and(|signer| signer.same_reviewer(device.signer()))
    }));
}

#[test]
fn a_device_signs_only_under_its_reviewer_and_within_its_validity() {
    let mut project = Project::new(&argument());
    let device = iwata_s_device();

    // Another name than the certificate's.
    let error = project
        .apply_signed(
            "sato",
            Some(&device),
            acceptance("leaf", None),
            at("2026-12-07T08:30:00Z"),
        )
        .expect_err("another reviewer is refused");
    assert!(
        matches!(
            error,
            DecideError::Signature(SignatureError::AnotherReviewer { .. })
        ),
        "{error}"
    );

    // An instant after the certificate expired: a session that outlived
    // it.
    let error = project
        .apply_signed(
            "iwata",
            Some(&device),
            acceptance("leaf", None),
            at("2026-12-08T00:00:00Z"),
        )
        .expect_err("an expired certificate is refused");
    assert!(
        matches!(
            error,
            DecideError::Signature(SignatureError::OutsideValidity { .. })
        ),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .contains("`inka auth` gets a new certificate")
    );

    // Nothing was written.
    assert_eq!(project.records().len(), 0);
}

/// The node `id` as the page of the session `reviewer` gives it.
fn as_seen_by(project: &Project, reviewer: Reviewing<'_>, id: &str) -> wire::NodeData {
    let storage = inka_core::storage::WorkingTree::new(project.dir.path());
    let page = inka_core::review::page_for(
        &project.argument(),
        &project.store(),
        &storage,
        Some(reviewer),
        Issuers::shipped(),
    )
    .expect("the page reads");
    page.snapshot
        .nodes
        .into_iter()
        .find(|node| node.id == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"))
}

#[test]
fn a_signed_session_reads_its_own_signed_acceptance_as_its_own() {
    // Arrange: iwata's signed session accepts `answer`.
    let mut project = Project::new(&argument());
    let device = iwata_s_device();
    project
        .apply_signed(
            "iwata",
            Some(&device),
            acceptance("answer", None),
            at("2026-12-07T08:30:00Z"),
        )
        .expect("the acceptance records");

    // Act: the page is read again, for the signed session and for an
    // unsigned one under the same name.
    let signed = as_seen_by(&project, Reviewing::signed(device.signer()), "answer");
    let unsigned = as_seen_by(&project, Reviewing::unsigned("iwata"), "answer");

    // Assert: the signed session's own, not asked again; the unsigned
    // session is someone else, as the rule of the same reviewer says.
    assert_eq!(
        signed.own.as_ref().map(|own| own.label),
        Some(Label::Accept)
    );
    assert_eq!(signed.review, None);
    assert_eq!(unsigned.own, None);
    assert!(matches!(
        unsigned.review,
        Some(wire::ReviewState::AcceptedByOthers { .. })
    ));
}

#[test]
fn a_signed_session_reads_its_own_signed_abstain_on_a_hold_as_dealt_with() {
    // Arrange: bob holds `answer`, and iwata's signed session abstains on
    // that hold.
    let mut project = Project::new(&argument());
    let held = project.hold("bob", "answer", "is it?");
    let device = iwata_s_device();
    project
        .apply_signed(
            "iwata",
            Some(&device),
            Operation::AbstainOnHold {
                hold: held.id(),
                comment: None,
            },
            at("2026-12-07T08:30:00Z"),
        )
        .expect("the abstain records");

    // Act
    let signed = as_seen_by(&project, Reviewing::signed(device.signer()), "answer");
    let unsigned = as_seen_by(&project, Reviewing::unsigned("iwata"), "answer");

    // Assert: dealt with for the signed session; not for an unsigned one.
    assert_eq!(
        signed.review,
        Some(wire::ReviewState::OnHold {
            by: vec![in_review("bob")],
            undecided: false,
        })
    );
    assert!(signed.holds.iter().all(|hold| hold.abstained));
    assert_eq!(
        unsigned.review,
        Some(wire::ReviewState::OnHold {
            by: vec![in_review("bob")],
            undecided: true,
        })
    );
}

#[test]
fn a_signed_session_reads_what_it_accepted_before_an_edit_as_its_own_history() {
    // Arrange: iwata's signed session accepts `answer`, whose text is then
    // edited.
    let mut project = Project::new(&argument());
    let device = iwata_s_device();
    project
        .apply_signed(
            "iwata",
            Some(&device),
            acceptance("answer", None),
            at("2026-12-07T08:30:00Z"),
        )
        .expect("the acceptance records");
    let mut edited = argument();
    edited[4] = fiat("answer", "the claim is weaker than the evidence");
    project.write(&edited);

    // Act
    let signed = as_seen_by(&project, Reviewing::signed(device.signer()), "answer");
    let unsigned = as_seen_by(&project, Reviewing::unsigned("iwata"), "answer");

    // Assert: the signed session is shown the text it accepted and the
    // edit since; an unsigned session under the same name sees neither, as
    // the signed history is not its own.
    assert_eq!(
        signed
            .accepted_before
            .as_ref()
            .map(|view| view.description.as_str()),
        Some("the claim is as strong as the evidence")
    );
    let change = signed
        .changed_since_accepted
        .as_ref()
        .expect("the edit is shown");
    assert!(change.description.is_some(), "{change:?}");
    assert_eq!(signed.own, None);
    assert_eq!(unsigned.accepted_before, None);
    assert_eq!(unsigned.changed_since_accepted, None);
}

/// An unsigned judge, as the test project records in `inka review`.
fn in_review(reviewer: &str) -> Judge {
    Judge {
        reviewer: reviewer.to_owned(),
        display_name: None,
        frontend: Frontend::Review,
    }
}

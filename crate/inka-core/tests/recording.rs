//! What may be recorded, and when: each rule with an operation it takes and
//! one it refuses, through the function every front end records through.
//!
//! A refused operation writes nothing, and its message says what is missing.

use std::fs;

use inka_core::graph::Side;
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::recording::{HoldInForce, Operation, Refusal};
use inka_core::records::VIEWS_DIR;
use inka_core::review::{DecideError, Decision, Reviewer, decide};
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

mod common;
use common::format2::{Project, block, fiat, good, the_hold};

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

fn approve(target: &str, comment: Option<&str>) -> Operation {
    Operation::Approve {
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
    // Arrange: a counterclaim that lists nothing, approved with the rest.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "taken as given"),
        fiat("doubt", "the claim is too strong"),
    ]);
    project.approve_all("alice");

    // Act
    let page = serde_json::to_value(wire::page(project.dir.path(), Some("bob")))
        .expect("a page serializes");

    // Assert: the counterclaim is blamed, with its cause — not sent as
    // failing through nodes below it, of which it has none.
    let doubt = page["nodes"]
        .as_array()
        .expect("the page lists its nodes")
        .iter()
        .find(|node| node["id"] == "doubt")
        .expect("doubt is on the page");
    assert_eq!(
        doubt["status"],
        serde_json::json!({"state": "blamed", "reasons": [{"cause": "defeater_standing"}]})
    );
    assert_eq!(doubt["blamed_below"], 0);
}

// --- A comment where one is required ---------------------------------------

#[test]
fn a_first_accept_and_a_first_abstain_need_no_comment() {
    let mut project = Project::new(&argument());

    let accept = project.record("alice", approve("leaf", None));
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
    project.approve("alice@example.com", "leaf");
    assert!(good(&project.evaluate()).contains(&"leaf"));

    // Refused: the same approver under another spelling already has a
    // record on the target, under either id it has. The refusal names the
    // approver as entered this time.
    for operation in [abstain("leaf", None), approve("twin", None)] {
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
    project.record("alice@example.org", approve("leaf", None));

    // A hold is named in a refusal as it was entered on the hold.
    project.hold("Bob@Example.com", "answer", "it answers nothing");
    let refusal = refused(&mut project, "carol", approve("answer", None));
    let Refusal::OnHold { holds, .. } = &refusal else {
        panic!("expected a refusal for the hold, got {refusal:?}");
    };
    assert_eq!(
        holds,
        &[HoldInForce {
            approver: "Bob@Example.com".to_owned(),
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
    project.approve("alice", "leaf");

    // Refused: an abstain after her accept, and an accept of `twin`, which
    // is the same target — the same kind and hash — under another name.
    for operation in [abstain("leaf", None), approve("twin", None)] {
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
    project.record("bob", approve("leaf", None));
}

#[test]
fn a_record_on_the_same_node_after_its_text_changed_is_a_first_record() {
    let mut project = Project::new(&argument());
    project.approve("alice", "answer");

    // Act: reword the node; her record is on the earlier text.
    let mut reworded = argument();
    reworded[4] = fiat("answer", "the claim is exactly as strong as the evidence");
    project.write(&reworded);

    // Assert: not the same target, so no comment is asked for.
    project.record("alice", approve("answer", None));
}

#[test]
fn a_release_is_a_record_on_the_target_of_its_hold_for_the_releasers_next_record() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");
    project.release("alice", &placed);

    // The release carries the target of the hold, so alice already has a
    // record there: her accept of it must say why.
    let refusal = refused(&mut project, "alice", approve("leaf", None));
    assert!(matches!(refusal, Refusal::CommentRequiredAgain { .. }));
    project.record(
        "alice",
        approve("leaf", Some("with the objection answered")),
    );
}

// --- An approval and a hold in force ---------------------------------------

#[test]
fn an_approval_is_not_recorded_on_a_node_a_hold_is_in_force_on() {
    let mut project = Project::new(&argument());
    project.hold("bob", "leaf", "not given at all");
    project.hold("carol", "leaf", "nor shown");

    // Refused, on the held node and on the node with the same text, naming
    // each hold and who placed it.
    let refusal = refused(&mut project, "alice", approve("twin", None));
    assert_eq!(
        refusal,
        Refusal::OnHold {
            id: "twin".to_owned(),
            label: Label::Accept,
            holds: vec![
                HoldInForce {
                    approver: "bob".to_owned(),
                    comment: "not given at all".to_owned(),
                    target: "fiat:leaf".to_owned(),
                },
                HoldInForce {
                    approver: "carol".to_owned(),
                    comment: "nor shown".to_owned(),
                    target: "fiat:leaf".to_owned(),
                },
            ],
        }
    );
    assert_eq!(
        refusal.to_string(),
        "`twin` is on hold, and an accept is not recorded on it until every hold on it is \
         released: by bob on fiat:leaf (not given at all); by carol on fiat:leaf (nor shown)"
    );

    // A node nothing holds takes its approval as before.
    project.record("alice", approve("answer", None));
}

#[test]
fn a_resolved_is_refused_on_a_held_node_of_the_con_side_too() {
    let mut project = Project::new(&argument());
    project.hold("bob", "doubt", "the doubt is not grounded");

    let refusal = refused(&mut project, "alice", approve("doubt", None));

    assert_eq!(
        refusal.to_string(),
        "`doubt` is on hold, and a resolved is not recorded on it until every hold on it is \
         released: by bob on fiat:doubt (the doubt is not grounded)"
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
fn after_the_release_the_approval_is_recorded() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");
    refused(&mut project, "alice", approve("leaf", None));

    project.release("bob", &placed);

    project.record("alice", approve("leaf", None));
    assert_eq!(good(&project.evaluate()), ["leaf", "twin"]);
}

// --- The label follows the side --------------------------------------------

#[test]
fn an_approval_is_an_accept_on_the_pro_side_and_a_resolved_on_the_con_side() {
    let mut project = Project::new(&argument());

    let on_pro = project.record("alice", approve("answer", None));
    let on_con = project.record("alice", approve("doubt", None));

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
        .apply("alice", approve("orphan", None))
        .expect_err("it is on neither side");

    // Assert
    assert!(matches!(error, DecideError::NoSide { .. }), "{error}");
    assert_eq!(store(&project), before);
}

// --- A node is judged from its own local view ------------------------------

#[test]
fn a_node_is_judged_while_what_it_lists_is_still_unestablished() {
    let mut project = Project::new(&argument());

    // Nothing below the root is approved, and its counterclaim stands.
    let accept = project.record("alice", approve("root", None));

    assert_eq!(accept.label(), Label::Accept);
    assert_eq!(good(&project.evaluate()), [] as [&str; 0]);
}

// --- An abstain ------------------------------------------------------------

#[test]
fn an_abstain_replaces_the_approvers_earlier_approval_and_keeps_the_record() {
    let mut project = Project::new(&argument());
    let accept = project.approve("alice", "leaf");
    assert_eq!(good(&project.evaluate()), ["leaf", "twin"]);

    project.record("alice", abstain("leaf", Some("I looked too quickly")));

    // Her judgement is now the abstain. Nothing made the accept not to have
    // happened: it is still the first line of her file.
    assert_eq!(good(&project.evaluate()), [] as [&str; 0]);
    assert_eq!(project.records()[0], accept);
    assert_eq!(project.records().len(), 2);
}

#[test]
fn an_abstain_on_a_hold_leaves_the_hold_in_force_and_the_approval_of_its_writer_as_it_was() {
    // Arrange: alice approves `leaf`, and then bob holds it.
    let mut project = Project::new(&argument());
    project.approve("alice", "leaf");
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

    // Assert: alice's approval counts again. The abstain was about the
    // hold, and is not her last judgement on the node: read as one, it
    // would have replaced the accept and left `leaf` unapproved.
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
    // Arrange: everything approved; bob holds `leaf` at one instant, and
    // carol releases the hold.
    let mut project = Project::new(&argument());
    project.approve("alice", "leaf");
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
    // ended it, and `leaf` would have gone on being approved under a hold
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
        .apply_at("alice", approve("leaf", Some("as given")), at(instant))
        .expect("the accept is recorded")
        .remove(0);
    project.record("alice", abstain("leaf", Some("I looked too quickly")));
    assert!(!good(&project.evaluate()).contains(&"leaf"));
    let refusal = refused_at(
        &mut project,
        "alice",
        approve("leaf", Some("as given")),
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
    project.record("bob", approve("answer", Some("on reflection")));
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
    // has approved it, and now it is approved.
    assert!(!good(&project.evaluate()).contains(&"leaf"));
    let fresh = project
        .apply_at(
            "alice",
            approve("leaf", Some("as given")),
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
    // Arrange: alice accepts `leaf` and then abstains, so nothing approves
    // it.
    let mut project = Project::new(&argument());
    let instant = "2026-12-07T12:00:00Z";
    let hers = project
        .apply_at("alice", approve("leaf", Some("as given")), at(instant))
        .expect("the accept is recorded")
        .remove(0);
    project.record("alice", abstain("leaf", Some("I looked too quickly")));
    assert!(!good(&project.evaluate()).contains(&"leaf"));

    // Act: frank says the same, at the same instant.
    let his = project
        .apply_at("frank", approve("leaf", Some("as given")), at(instant))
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
        .apply_at("alice", approve("leaf", None), at(instant))
        .expect("a first accept needs no comment")
        .remove(0);

    // Act & Assert: the same again, at the same instant. It is the record
    // that is there — with a comment it would be another.
    let refusal = refused_at(&mut project, "alice", approve("leaf", None), instant);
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
        approve("leaf", None),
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
    let accept = project.approve("dave", "leaf");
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

#[cfg(unix)]
#[test]
fn the_two_records_of_a_reattachment_are_written_together_or_not_at_all() {
    use std::os::unix::fs::PermissionsExt;

    let (mut project, old) = failing_hold();
    let reattach = || Operation::Reattach {
        hold: old.id(),
        to: "restated".to_owned(),
        comment: None,
    };
    let carols = project.store().join("carol.jsonl");

    // Arrange: carol's record file is there, empty, and cannot be written:
    // the store reads, and the append at the end of the operation fails.
    fs::write(&carols, "").expect("the file writes");
    fs::set_permissions(&carols, fs::Permissions::from_mode(0o444)).expect("permissions set");
    if fs::OpenOptions::new().append(true).open(&carols).is_ok() {
        // Whoever runs this may write anywhere, so the append cannot be
        // made to fail this way.
        return;
    }
    let before = store(&project);

    // Act
    let error = project
        .apply("carol", reattach())
        .expect_err("the records cannot be written");

    // Assert: a failure of the store, and neither record is in it: not the
    // new hold without the release that goes with it. The old hold stands
    // as it did.
    assert!(matches!(error, DecideError::Store(_)), "{error}");
    assert_eq!(store(&project).0, before.0);
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).id, old.id().to_string());
    assert!(the_hold(&evaluation).fails);

    // Act: the same once the file can be written.
    fs::set_permissions(&carols, fs::Permissions::from_mode(0o644)).expect("permissions set");
    let written = project
        .apply("carol", reattach())
        .expect("the hold is reattached");

    // Assert: both lines, the hold and then its release, and nothing else
    // in the file: one append.
    let lines: Vec<String> = written
        .iter()
        .map(|record| serde_json::to_string(record).expect("JSON"))
        .collect();
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(
        fs::read_to_string(&carols).expect("carol's records"),
        format!("{}\n{}\n", lines[0], lines[1])
    );
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).id, written[0].id().to_string());
    assert!(!the_hold(&evaluation).fails);

    // One operation, tried again after it took: the old hold is released,
    // and nothing more is written.
    let before = store(&project);
    let error = project
        .apply("carol", reattach())
        .expect_err("the old hold is released");
    assert!(
        matches!(error, DecideError::Refused(Refusal::AlreadyReleased { .. })),
        "{error}"
    );
    assert_eq!(store(&project), before);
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

/// A project of format 2 held in memory under `project`, whose argument is
/// `argument`. Nothing is on disk.
fn in_memory(argument: &[String]) -> inka_core::storage::InMemory {
    let storage = inka_core::storage::InMemory::new();
    storage.put(
        "project/inka.toml",
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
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
        approvals_dir: &store,
        approver,
        key_id: None,
        phase: "M1",
        frontend: Frontend::Serve,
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
    inka_core::records::load_dir_with(store, &storage).expect("the store is checked");
    let checked = Pinned::new(&storage);

    // Act: carol releases the hold through the same storage, and then the
    // operation that checked before the release asks to approve `leaf`.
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
    let error = apply_through(&storage, &checked, "alice", approve("leaf", None), 3)
        .expect_err("the store is not the one that was checked");

    // Assert: the rules were applied to the records as they are now — the
    // hold is released, so the approval is not refused for it — and the
    // write is conditional on the records as they were checked: it does not
    // happen, and neither the record nor its view is written.
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::approvals::StoreError::Changed { .. })
        ),
        "{error}"
    );
    assert_eq!(held(&storage), before);

    // Act & Assert: checked again, the same operation is recorded.
    inka_core::records::load_dir_with(store, &storage).expect("the store is checked");
    let written = apply_through(
        &storage,
        &Pinned::new(&storage),
        "alice",
        approve("leaf", None),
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
    inka_core::records::load_dir_with(store, &storage).expect("the store is checked");
    let checked = Pinned::new(&storage);
    apply_through(&storage, &storage, "dave", approve("leaf", None), 2)
        .expect("the approval is recorded");
    let before = held(&storage);
    let error = apply_through(&storage, &checked, "carol", reattach(), 3)
        .expect_err("the store is not the one that was checked");

    // Assert: neither the new hold nor the release, nor the view of the new
    // hold.
    assert!(
        matches!(
            error,
            DecideError::Store(inka_core::approvals::StoreError::Changed { .. })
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

    // Act: an approval the way `inka review` records one...
    let storage = inka_core::storage::WorkingTree::new(project.dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        approvals_dir: &records_dir,
        approver: "alice",
        key_id: None,
        phase: "M1",
        frontend: Frontend::ReviewArgs,
    };
    let from_review = decide(
        &reviewer,
        &loaded.view,
        &loaded.evidence,
        "leaf",
        None,
        Decision::Approve { comment: None },
        "2026-12-08T00:00:00Z".parse().expect("a valid timestamp"),
    )
    .expect_err("the node is on hold");
    // ...and the way the served page records one.
    let from_serve = wire::decide(
        project.dir.path(),
        "alice",
        None,
        DecisionRequest {
            target: "leaf".to_owned(),
            view_hash: hash.to_string(),
            decision: DecisionData::Approve { comment: None },
        },
        "2026-12-08T00:00:00Z".parse().expect("a valid timestamp"),
    );

    // Assert: the same rule refuses both, in the same words, and neither
    // wrote anything.
    let message = "`leaf` is on hold, and an accept is not recorded on it until every hold on \
                   it is released: by bob on fiat:leaf (not given at all)";
    assert!(matches!(from_review, DecideError::Refused(_)));
    assert_eq!(from_review.to_string(), message);
    assert_eq!(
        from_serve,
        DecisionResponse::Refused {
            message: message.to_owned()
        }
    );
    assert_eq!(store(&project), before);
}

#[test]
fn a_project_of_format_1_records_as_it_did_and_takes_no_other_operation() {
    use inka_core::argument::load_argument;
    use inka_core::recording;

    // Arrange: the same shape of project, of format 1.
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest writes");
    fs::create_dir(dir.path().join("argument")).expect("the directory creates");
    fs::write(
        dir.path().join("argument/a.inka"),
        [
            block("objective", "root", "the claim", &["leaf"], &[]),
            fiat("leaf", "taken as given"),
        ]
        .concat(),
    )
    .expect("the argument writes");
    let argument = load_argument(dir.path()).expect("the project loads");
    let approvals = dir.path().join("approvals");
    let storage = inka_core::storage::WorkingTree::new(dir.path());
    let reviewer = Reviewer {
        storage: &storage,
        approvals_dir: &approvals,
        approver: "alice",
        key_id: None,
        phase: "M1",
        frontend: Frontend::ReviewArgs,
    };
    let now = || "2026-12-08T00:00:00Z".parse().expect("a valid timestamp");
    let decline = || Decision::Decline {
        comment: "not given".to_owned(),
    };

    // Act & Assert: a decline, then an approval over it, twice — none of
    // the rules of format 2 is asked.
    for decision in [
        decline(),
        Decision::Approve { comment: None },
        Decision::Approve { comment: None },
    ] {
        decide(
            &reviewer,
            &argument.view,
            &argument.evidence,
            "leaf",
            None,
            decision,
            now(),
        )
        .expect("format 1 records it");
    }
    let lines = fs::read_to_string(approvals.join("alice.jsonl")).expect("the v1 file");
    assert_eq!(lines.lines().count(), 3);
    assert!(lines.lines().all(|line| line.starts_with("{\"v\":1,")));

    // An operation of format 2 is refused there.
    let error = recording::apply(
        &reviewer,
        &argument.view,
        &argument.evidence,
        None,
        abstain("leaf", None),
        now(),
    )
    .expect_err("format 1 has no abstain");
    assert_eq!(
        error.to_string(),
        "a project of format 1 records an approval or a decline, and nothing else"
    );
}

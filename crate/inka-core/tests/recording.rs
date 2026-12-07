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
/// line, and the name of every stored view.
fn store(project: &Project) -> (Vec<Record>, Vec<String>) {
    let mut views: Vec<String> = fs::read_dir(project.store().join(VIEWS_DIR))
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
    views.sort();
    (project.records(), views)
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
fn an_abstain_on_a_hold_leaves_the_hold_in_force_and_carries_its_target() {
    let mut project = Project::new(&argument());
    let placed = project.hold("bob", "leaf", "not given at all");

    // Taken.
    let abstained = project.record(
        "alice",
        Operation::AbstainOnHold {
            hold: placed.id(),
            comment: None,
        },
    );

    // It is about the hold: the hold's target, view hash and side, and the
    // hold by its identifier. The hold stays.
    assert_eq!(abstained.label(), Label::Abstain);
    assert_eq!(abstained.re(), Some(placed.id()));
    assert_eq!(abstained.target(), placed.target());
    assert_eq!(abstained.view_hash(), placed.view_hash());
    assert_eq!(abstained.side(), placed.side());
    assert_eq!(the_hold(&project.evaluate()).id, placed.id().to_string());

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

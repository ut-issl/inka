//! The counting rule of format 2, end to end from a project directory:
//! which approvals count for a node, and where a hold is in force.
//!
//! Each test writes an argument, records judgements on it the way a review
//! does, edits the argument, and evaluates. The records a review cannot
//! write yet — an abstain, a release — are built here from the record they
//! are about. No argument here uses a tag: tags play no part in any of it.

use std::fs;
use std::path::PathBuf;

use inka_core::argument::{Argument, load_argument};
use inka_core::counting::same_approver;
use inka_core::eval::{BlameReason, Evaluation, HoldStanding, evaluate_records};
use inka_core::record::v2::{Frontend, Label, Record, RecordFields, Signature};
use inka_core::records::{self, RECORDS_DIR, Records};
use inka_core::review::{Decision, Reviewer, decide};

/// One block in source form.
fn block(kind: &str, id: &str, text: &str, supporters: &[&str], defeaters: &[&str]) -> String {
    let list = |name: &str, ids: &[&str]| {
        if ids.is_empty() {
            String::new()
        } else {
            format!("    {name}: {}\n", ids.join(", "))
        }
    };
    format!(
        "{kind} {id} {{\n    ```\n    {text}\n    ```\n{}{}}}\n\n",
        list("supporters", supporters),
        list("defeaters", defeaters),
    )
}

/// A fiat that lists nothing.
fn fiat(id: &str, text: &str) -> String {
    block("fiat", id, text, &[], &[])
}

/// A project of format 2 in a temporary directory.
struct Project {
    dir: tempfile::TempDir,
    /// A second for each record written, so that no two are the same record.
    clock: u32,
}

impl Project {
    fn new(argument: &[String]) -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\", \"M2\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
        )
        .expect("the manifest writes");
        fs::create_dir(dir.path().join("argument")).expect("the directory creates");
        let project = Self { dir, clock: 0 };
        project.write(argument);
        project
    }

    /// Replaces the whole argument.
    fn write(&self, argument: &[String]) {
        fs::write(self.dir.path().join("argument/a.inka"), argument.concat())
            .expect("the argument writes");
    }

    fn store(&self) -> PathBuf {
        self.dir.path().join(RECORDS_DIR)
    }

    fn argument(&self) -> Argument {
        load_argument(self.dir.path())
            .unwrap_or_else(|rejected| panic!("the project loads: {:?}", rejected.diagnostics))
    }

    fn now(&mut self) -> inka_core::record::Timestamp {
        self.clock += 1;
        format!(
            "2026-12-07T08:{:02}:{:02}Z",
            self.clock / 60,
            self.clock % 60
        )
        .parse()
        .expect("a valid timestamp")
    }

    /// Records `decision` by `approver` on the node named `id`, as a review
    /// does, and returns the record that was written.
    fn decide(&mut self, approver: &str, id: &str, decision: Decision) -> Record {
        let argument = self.argument();
        let store = self.store();
        let timestamp = self.now();
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        let reviewer = Reviewer {
            storage: &storage,
            approvals_dir: &store,
            approver,
            key_id: None,
            phase: "M1",
            frontend: Frontend::Review,
        };
        decide(
            &reviewer,
            &argument.view,
            &argument.evidence,
            id,
            None,
            decision,
            timestamp,
        )
        .unwrap_or_else(|error| panic!("`{id}` takes the decision: {error}"));
        self.records()
            .into_iter()
            .rfind(|record| record.approver() == approver)
            .expect("the record was written")
    }

    /// An accept or a resolved, by the side of the node.
    fn approve(&mut self, approver: &str, id: &str) -> Record {
        self.decide(approver, id, Decision::Approve { comment: None })
    }

    fn approve_all(&mut self, approver: &str) {
        let ids: Vec<String> = self
            .argument()
            .view
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect();
        for id in ids {
            self.approve(approver, &id);
        }
    }

    fn hold(&mut self, approver: &str, id: &str, comment: &str) -> Record {
        self.decide(
            approver,
            id,
            Decision::Decline {
                comment: comment.to_owned(),
            },
        )
    }

    /// Appends a record built in the test.
    fn append(&mut self, fields: RecordFields) -> Record {
        let record = Record::new(RecordFields {
            timestamp: self.now(),
            ..fields
        })
        .expect("a valid record");
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        records::append(&storage, &self.store(), &record).expect("the record appends");
        record
    }

    /// A release of `hold` by `approver`.
    fn release(&mut self, approver: &str, hold: &Record) -> Record {
        self.append(RecordFields {
            label: Label::Release,
            comment: Some("no longer an objection".to_owned()),
            re: Some(hold.id()),
            approver: approver.to_owned(),
            ..fields_of(hold)
        })
    }

    fn records(&self) -> Vec<Record> {
        records::load_dir(&self.store()).expect("the store loads")
    }

    fn evaluate(&self) -> Evaluation {
        let argument = self.argument();
        let records = records::load(&self.store(), argument.view.format).expect("the store loads");
        assert!(matches!(records, Records::V2(_)));
        evaluate_records(
            &argument.view,
            &argument.manifest.phases,
            &records,
            &argument.evidence,
        )
        .expect("the argument evaluates")
    }
}

/// The fields `record` was built from, to build another record about the
/// same node from.
fn fields_of(record: &Record) -> RecordFields {
    RecordFields {
        target: record.target().clone(),
        view_hash: record.view_hash(),
        side: record.side(),
        label: record.label(),
        comment: record.comment().map(str::to_owned),
        re: record.re(),
        ancestors: record.ancestors().to_vec(),
        tags: record.tags().to_vec(),
        approver: record.approver().to_owned(),
        timestamp: record.timestamp().clone(),
        phase: record.phase().to_owned(),
        until: record.until().map(str::to_owned),
        policy_hash: record.policy_hash().map(str::to_owned),
        frontend: record.frontend(),
        signature: record.signature(),
    }
}

/// The ids of the established nodes, sorted.
fn established(evaluation: &Evaluation) -> Vec<&str> {
    evaluation
        .nodes
        .iter()
        .filter(|node| node.established)
        .map(|node| node.id.as_str())
        .collect()
}

/// The ids of the nodes blame says are on hold, sorted.
fn on_hold(evaluation: &Evaluation) -> Vec<&str> {
    evaluation
        .blame
        .iter()
        .filter(|blame| {
            blame
                .reasons
                .iter()
                .any(|reason| matches!(reason, BlameReason::OnHold { .. }))
        })
        .map(|blame| blame.node.as_str())
        .collect()
}

/// The one unreleased hold of an evaluation.
fn the_hold(evaluation: &Evaluation) -> &HoldStanding {
    match evaluation.holds.as_slice() {
        [hold] => hold,
        holds => panic!("expected one unreleased hold, got {holds:?}"),
    }
}

// --- Approvals: matched by kind and hash -----------------------------------

/// `root` rests on `leaf` and `twin`, which say the same thing.
fn twins() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf", "twin"], &[]),
        fiat("leaf", "taken as given"),
        fiat("twin", "taken as given"),
    ]
}

#[test]
fn changing_a_nodes_id_without_changing_its_text_leaves_its_approvals_counted() {
    // Arrange: everything approved.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    project.approve_all("alice");
    assert!(project.evaluate().is_clean());

    // Act: `leaf` becomes `sheet`. No record is touched.
    project.write(&[
        block("objective", "root", "the claim", &["sheet"], &[]),
        fiat("sheet", "taken as given"),
    ]);

    // Assert: the record still says `fiat:leaf`, and counts for `sheet`. The
    // objective lists the same text, so its approval counts too.
    let evaluation = project.evaluate();
    assert!(evaluation.is_clean(), "{evaluation:?}");
    assert!(
        project
            .records()
            .iter()
            .any(|record| record.target().to_string() == "fiat:leaf")
    );
}

#[test]
fn two_nodes_with_identical_local_views_are_both_approved_by_one_record() {
    // Arrange
    let mut project = Project::new(&twins());

    // Act: one accept, addressed to `leaf`.
    project.approve("alice", "leaf");

    // Assert
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
    assert_eq!(project.records().len(), 1);
}

#[test]
fn an_abstain_written_after_an_accept_on_the_same_target_leaves_the_accept_uncounted() {
    // Arrange
    let mut project = Project::new(&twins());
    let accept = project.approve("alice", "leaf");
    project.approve("bob", "root");

    // Act: alice abstains on what she accepted; bob's judgement is his own.
    project.append(RecordFields {
        label: Label::Abstain,
        ..fields_of(&accept)
    });

    // Assert: her last judgement on that target is the abstain. The twin
    // shared the accept, and loses it with it.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), [] as [&str; 0]);
    let leaf = evaluation
        .blame
        .iter()
        .find(|blame| blame.node == "leaf")
        .expect("leaf is blamed");
    assert_eq!(leaf.reasons, [BlameReason::MissingApproval]);
}

#[test]
fn of_an_approvers_judgements_on_a_target_the_last_one_in_the_file_counts() {
    // Arrange & Act: abstain, then accept — the other way round.
    let mut project = Project::new(&twins());
    let accept = project.approve("alice", "leaf");
    project.append(RecordFields {
        label: Label::Abstain,
        ..fields_of(&accept)
    });
    project.approve("alice", "twin");

    // Assert: the accept addressed to `twin` is on the same target — the
    // same kind and hash — and is the later judgement.
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
}

#[test]
fn a_release_of_someone_elses_hold_does_not_displace_the_releasers_accept() {
    // Arrange: alice accepts `leaf`; bob holds it.
    let mut project = Project::new(&twins());
    project.approve("alice", "leaf");
    let hold = project.hold("bob", "leaf", "not given at all");
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);

    // Act: alice releases bob's hold, and abstains on judging it besides.
    project.release("alice", &hold);
    project.append(RecordFields {
        label: Label::Abstain,
        comment: None,
        re: Some(hold.id()),
        approver: "alice".to_owned(),
        ..fields_of(&hold)
    });

    // Assert: a release and an abstain on a hold are about the hold. Her
    // accept is still her last judgement on the node, and counts.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf", "twin"]);
    assert_eq!(evaluation.holds, []);
}

/// `root` rests on `leaf` and is argued against by `doubt`; the two are
/// fiats with the same text, so the same kind and hash, on opposite sides.
fn mirrored() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "the margin is ten percent"),
        fiat("doubt", "the margin is ten percent"),
    ]
}

#[test]
fn an_accept_does_not_count_on_the_con_side_nor_a_resolved_on_the_pro_side() {
    // Arrange & Act: alice approves the pro-side one, which is an accept.
    let mut project = Project::new(&mirrored());
    let accept = project.approve("alice", "leaf");
    assert_eq!(accept.label(), Label::Accept);

    // Assert: the same hash on the con side is not approved by it.
    assert_eq!(established(&project.evaluate()), ["leaf"]);

    // Act: bob approves the con-side one, which is a resolved.
    let mut project = Project::new(&mirrored());
    let resolved = project.approve("bob", "doubt");
    assert_eq!(resolved.label(), Label::Resolved);
    assert_eq!(resolved.view_hash(), accept.view_hash());

    // Assert: nor the other way round.
    assert_eq!(established(&project.evaluate()), ["doubt"]);

    // Each by its own approver, both count.
    project.approve("alice", "leaf");
    assert_eq!(established(&project.evaluate()), ["doubt", "leaf"]);
}

#[test]
fn one_approver_has_one_judgement_on_a_kind_and_hash_whichever_side_it_was_given_on() {
    // Arrange: the two records of one approver on the two mirrored nodes
    // agree in kind and view hash, so they are on the same target.
    let mut project = Project::new(&mirrored());
    project.approve("alice", "leaf");

    // Act
    project.approve("alice", "doubt");

    // Assert: the resolved is her last judgement on that target, and the
    // accept before it no longer counts.
    assert_eq!(established(&project.evaluate()), ["doubt"]);
}

fn signature(key_id: &str) -> Signature {
    Signature {
        key_id: key_id.to_owned(),
        sig: "a-signature".to_owned(),
        cert: "a-certificate".to_owned(),
    }
}

#[test]
fn an_unsigned_record_under_the_name_of_a_signed_approver_does_not_displace_the_signed_judgement() {
    // Arrange: an accept by `alice`, signed.
    let mut project = Project::new(&twins());
    let written = project.approve("bob", "leaf");
    let signed = project.append(RecordFields {
        approver: "alice".to_owned(),
        signature: Some(signature("SHA256:one")),
        ..fields_of(&written)
    });

    // Act: someone gives the name `alice` and abstains, unsigned; bob, whose
    // accept was unsigned, abstains too.
    let unsigned = project.append(RecordFields {
        label: Label::Abstain,
        signature: None,
        ..fields_of(&signed)
    });
    project.append(RecordFields {
        label: Label::Abstain,
        ..fields_of(&written)
    });

    // Assert: a signed record and an unsigned one are never from the same
    // approver, so the signed accept stands and counts.
    assert!(!same_approver(&signed, &unsigned));
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
}

#[test]
fn two_signed_records_under_one_name_and_two_keys_are_two_approvers_for_now() {
    // Arrange: a signed accept under one key.
    let mut project = Project::new(&twins());
    let written = project.approve("bob", "leaf");
    let first = project.append(RecordFields {
        approver: "alice".to_owned(),
        signature: Some(signature("SHA256:one")),
        ..fields_of(&written)
    });
    project.append(RecordFields {
        label: Label::Abstain,
        ..fields_of(&written)
    });

    // Act: an abstain under the same name and another key.
    let second = project.append(RecordFields {
        label: Label::Abstain,
        signature: Some(signature("SHA256:two")),
        ..fields_of(&first)
    });

    // Assert: each has a judgement of its own. What tells two signed
    // approvers apart is to be the account in the certificate; the key id
    // stands in for it until certificates are read.
    assert!(!same_approver(&first, &second));
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
    // The same key is the same approver, and its abstain does displace.
    project.append(RecordFields {
        label: Label::Abstain,
        ..fields_of(&first)
    });
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);
}

#[test]
fn an_approval_of_an_earlier_text_is_stale_under_the_name_it_was_addressed_to() {
    // Arrange
    let mut project = Project::new(&twins());
    project.approve("alice", "leaf");

    // Act: reword `leaf`; `twin` keeps the approved text.
    project.write(&[
        block("objective", "root", "the claim", &["leaf", "twin"], &[]),
        fiat("leaf", "taken as proven"),
        fiat("twin", "taken as given"),
    ]);

    // Assert
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["twin"]);
    let leaf = evaluation
        .blame
        .iter()
        .find(|blame| blame.node == "leaf")
        .expect("leaf is blamed");
    assert_eq!(
        leaf.reasons,
        [BlameReason::StaleApproval {
            approvers: vec!["alice".to_owned()]
        }]
    );
}

// --- Holds: in force until released ----------------------------------------

/// D is listed by A and B, and B is listed by P. `x` and `y` keep A and P
/// with something to list when D and B go.
fn dabp() -> Vec<String> {
    vec![
        block("objective", "A", "the first claim", &["D", "x"], &[]),
        block("objective", "P", "the second claim", &["B", "y"], &[]),
        block("structure", "B", "the branch", &["D"], &[]),
        fiat("D", "the held text"),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]
}

/// `dabp`, everything approved by alice, and D held by bob.
fn dabp_held() -> (Project, Record) {
    let mut project = Project::new(&dabp());
    project.approve_all("alice");
    assert!(project.evaluate().is_clean());
    let hold = project.hold("bob", "D", "D is not shown");
    assert_eq!(
        hold.ancestors(),
        [
            ["A".to_owned(), "D".to_owned()],
            ["B".to_owned(), "D".to_owned()],
            ["P".to_owned(), "B".to_owned()],
        ]
    );
    assert_eq!(hold.tags(), [] as [String; 0]);
    (project, hold)
}

#[test]
fn a_hold_stops_its_node_and_what_rests_on_it_while_its_listers_carry_nothing() {
    // Arrange & Act
    let (project, hold) = dabp_held();
    let evaluation = project.evaluate();

    // Assert: in force on D alone — A and B still list it, so the climb ends
    // at each with nothing added — and blame names D, not what fails
    // through it.
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, hold.id().to_string());
    assert_eq!(standing.in_force_on, ["D"]);
    assert!(!standing.fails);
    assert_eq!(on_hold(&evaluation), ["D"]);
    assert_eq!(established(&evaluation), ["x", "y"]);
    assert!(!evaluation.is_clean());
}

#[test]
fn a_hold_still_stops_its_node_after_the_nodes_text_is_edited() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: reword D. Its approvals go stale; the hold does not.
    let mut argument = dabp();
    argument[3] = fiat("D", "the held text, reworded");
    project.write(&argument);

    // Assert: the node with the id the hold was addressed to, whatever its
    // text has become.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["D"]);
    assert_eq!(on_hold(&evaluation), ["D"]);
    assert!(!the_hold(&evaluation).fails);
}

#[test]
fn a_hold_stops_every_other_node_with_the_same_kind_and_hash() {
    // Arrange: a second fiat with the held text, under A.
    let (project, _) = dabp_held();
    let mut argument = dabp();
    argument[0] = block("objective", "A", "the first claim", &["D", "x", "E"], &[]);
    argument.push(fiat("E", "the held text"));

    // Act
    project.write(&argument);

    // Assert: alice's accept of D counts for E as well, and so does the
    // hold.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["D", "E"]);
    assert_eq!(on_hold(&evaluation), ["D", "E"]);
}

#[test]
fn after_the_held_node_is_removed_the_nodes_that_listed_it_are_stopped() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: remove D; A and B list what is left.
    project.write(&[
        block("objective", "A", "the first claim", &["x"], &[]),
        block("objective", "P", "the second claim", &["B", "y"], &[]),
        block("structure", "B", "the branch", &["y"], &[]),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: on each recorded lister that still exists; not on P, which
    // the climb does not reach past the surviving B.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["A", "B"]);
    assert!(!hold.fails);
    assert_eq!(on_hold(&evaluation), ["A", "B"]);
    // The reason says where the hold was placed.
    let a = &evaluation
        .blame
        .iter()
        .find(|b| b.node == "A")
        .expect("A")
        .reasons;
    assert_eq!(
        a.as_slice(),
        [BlameReason::OnHold {
            by: "bob".to_owned(),
            comment: "D is not shown".to_owned(),
            target: "fiat:D".to_owned(),
        }]
    );
}

#[test]
fn with_d_listed_by_a_and_b_and_b_listed_by_p_removing_d_and_b_stops_both_a_and_p() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: remove D and B.
    project.write(&[
        block("objective", "A", "the first claim", &["x"], &[]),
        block("objective", "P", "the second claim", &["y"], &[]),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: A listed D and no longer does; B is gone, so the node that
    // listed B takes its place. Neither is established until the release.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["A", "P"]);
    assert_eq!(hold.lost_at, [] as [String; 0]);
    assert!(!hold.fails);
    assert_eq!(on_hold(&evaluation), ["A", "P"]);
    assert_eq!(established(&evaluation), ["x", "y"]);
}

#[test]
fn taking_the_held_node_out_of_one_parents_list_leaves_that_parent_stopped() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: A drops D; B still lists it.
    let mut argument = dabp();
    argument[0] = block("objective", "A", "the first claim", &["x"], &[]);
    project.write(&argument);

    // Assert: the hold moves onto the node that no longer lists D, and
    // stays on D, which lives on under B.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["A", "D"]);
    assert_eq!(on_hold(&evaluation), ["A", "D"]);
    assert!(!the_hold(&evaluation).fails);
}

#[test]
fn a_lister_that_lists_another_node_with_the_held_text_carries_nothing() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: D is given a new id and its text is kept, everywhere it is
    // listed.
    project.write(&[
        block("objective", "A", "the first claim", &["E", "x"], &[]),
        block("objective", "P", "the second claim", &["B", "y"], &[]),
        block("structure", "B", "the branch", &["E"], &[]),
        fiat("E", "the held text"),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: a node that was only renamed keeps its hold by rule 1, and
    // each lister still lists a successor.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["E"]);
    assert!(!hold.fails);
    assert_eq!(on_hold(&evaluation), ["E"]);
}

#[test]
fn a_surviving_node_above_a_removed_lister_that_lists_a_successor_carries_nothing() {
    // Arrange
    let (project, _) = dabp_held();

    // Act: B is removed and P lists D itself.
    project.write(&[
        block("objective", "A", "the first claim", &["D", "x"], &[]),
        block("objective", "P", "the second claim", &["D", "y"], &[]),
        fiat("D", "the held text"),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: the climb continues from the removed B in the same way, and
    // at P the same question is asked: it lists a successor.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["D"]);
    assert!(!the_hold(&evaluation).fails);
}

/// A root that nothing lists, held: the record has no ancestors.
fn held_root() -> (Project, Record) {
    let mut project = Project::new(&[
        block("objective", "R", "the root claim", &["x"], &[]),
        fiat("x", "a leaf"),
    ]);
    project.approve_all("alice");
    let hold = project.hold("bob", "R", "the claim is too strong");
    assert_eq!(hold.ancestors(), [] as [[String; 2]; 0]);
    (project, hold)
}

#[test]
fn a_held_node_that_is_renamed_without_a_change_of_text_keeps_the_hold() {
    // Arrange
    let (project, _) = held_root();

    // Act: R becomes S; nothing was recorded above it.
    project.write(&[
        block("objective", "S", "the root claim", &["x"], &[]),
        fiat("x", "a leaf"),
    ]);

    // Assert: in force on the node with the held text, and the overall
    // result does not fail for it: no branch was there to lose.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["S"]);
    assert_eq!(hold.lost_at, [] as [String; 0]);
    assert!(!hold.fails);
    assert_eq!(on_hold(&evaluation), ["S"]);
}

#[test]
fn a_renamed_held_node_whose_recorded_listers_are_all_gone_keeps_the_hold_and_a_branch_is_lost() {
    // Arrange: D held under A and B, B under P.
    let (project, _) = dabp_held();

    // Act: D is renamed with its text kept, and every node recorded above
    // it is gone: new roots list it.
    project.write(&[
        block("objective", "N", "a new claim", &["E", "x", "y"], &[]),
        fiat("E", "the held text"),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: the hold is kept, on the node with the held text. The climb
    // runs out at A and at P, which are gone with nothing recorded above
    // them, and the specification counts a lost branch even when the hold
    // is in force elsewhere — so the overall result fails for it.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["E"]);
    assert_eq!(hold.lost_at, ["A", "P"]);
    assert!(hold.fails);
    assert_eq!(on_hold(&evaluation), ["E"]);
}

#[test]
fn a_root_that_is_renamed_reworded_and_unlists_the_held_node_fails_the_overall_result() {
    // Arrange: roots P and R both list D; D is held.
    let mut project = Project::new(&[
        block("objective", "P", "the first root", &["D", "x"], &[]),
        block("objective", "R", "the second root", &["D"], &[]),
        fiat("D", "the held text"),
        fiat("x", "beside D under P"),
    ]);
    project.approve_all("alice");
    project.hold("bob", "D", "D is not shown");

    // Act: P gets a new id and a new text, and no longer lists D.
    project.write(&[
        block("objective", "Q", "the first root, restated", &["x"], &[]),
        block("objective", "R", "the second root", &["D"], &[]),
        fiat("D", "the held text"),
        fiat("x", "beside D under P"),
    ]);
    project.approve("alice", "Q");

    // Assert: the hold is still in force under R, on D. Q cannot be told
    // from a node that never listed D, and would walk free: every node but
    // D and R is established. So the hold fails the overall result.
    let evaluation = project.evaluate();
    let hold = the_hold(&evaluation);
    assert_eq!(hold.in_force_on, ["D"]);
    assert_eq!(hold.lost_at, ["P"]);
    assert!(hold.fails);
    assert_eq!(established(&evaluation), ["Q", "x"]);
    assert!(!evaluation.is_clean());
}

#[test]
fn a_hold_in_force_on_no_node_fails_the_overall_result_and_eval_reports_every_node() {
    // Arrange
    let (project, hold) = held_root();

    // Act: the held root is replaced by another, under another name and
    // with another text. No successor, and no recorded lister.
    project.write(&[
        block("objective", "S", "another root claim", &["x"], &[]),
        fiat("x", "a leaf"),
    ]);
    let mut project = project;
    project.approve("alice", "S");

    // Assert: evaluation runs to the end and judges every node — each is
    // established — and still does not report the argument as established,
    // naming the hold.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["S", "x"]);
    assert_eq!(evaluation.nodes.len(), 2);
    assert_eq!(evaluation.blame, []);
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, hold.id().to_string());
    assert_eq!(standing.target, "objective:R");
    assert_eq!(standing.approver, "bob");
    assert_eq!(standing.comment, "the claim is too strong");
    assert_eq!(standing.in_force_on, [] as [String; 0]);
    assert!(standing.fails);
    assert!(!evaluation.is_clean());
}

#[test]
fn a_release_ends_the_hold_everywhere_it_was_in_force() {
    // Arrange: the hold of the D, A, B, P example, moved onto A and P.
    let (mut project, hold) = dabp_held();
    project.write(&[
        block("objective", "A", "the first claim", &["x"], &[]),
        block("objective", "P", "the second claim", &["y"], &[]),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);
    project.approve("alice", "A");
    project.approve("alice", "P");
    assert_eq!(on_hold(&project.evaluate()), ["A", "P"]);

    // Act: anyone may release.
    let release = project.release("carol", &hold);
    assert_eq!(release.re(), Some(hold.id()));

    // Assert
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

#[test]
fn an_accept_a_resolved_an_abstain_and_a_new_hold_leave_a_hold_in_force() {
    // Arrange: a pro-side node and a con-side node, each held.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "the margin is ten percent"),
        fiat("doubt", "the margin was never measured"),
    ]);
    project.approve_all("alice");
    let on_leaf = project.hold("bob", "leaf", "the margin is not shown");
    let on_doubt = project.hold("carol", "doubt", "the doubt is not grounded");

    // Act: the holders themselves, and others, record everything but a
    // release: an accept, a resolved, abstains on the node and on the hold,
    // and a second hold.
    project.approve("bob", "leaf");
    project.approve("carol", "doubt");
    project.approve("dave", "leaf");
    project.approve("dave", "doubt");
    for hold in [&on_leaf, &on_doubt] {
        project.append(RecordFields {
            label: Label::Abstain,
            comment: None,
            ..fields_of(hold)
        });
        project.append(RecordFields {
            label: Label::Abstain,
            comment: None,
            re: Some(hold.id()),
            approver: "erin".to_owned(),
            ..fields_of(hold)
        });
    }
    let second = project.hold("erin", "leaf", "nor is the method");

    // Assert: both first holds are still in force, and the new one beside.
    let evaluation = project.evaluate();
    let ids: Vec<&str> = evaluation.holds.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            on_leaf.id().to_string(),
            on_doubt.id().to_string(),
            second.id().to_string()
        ]
    );
    assert_eq!(on_hold(&evaluation), ["doubt", "leaf"]);

    // A release ends the hold it names and no other.
    project.release("alice", &on_leaf);
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds.len(), 2);
    assert_eq!(on_hold(&evaluation), ["doubt", "leaf"]);
    project.release("alice", &second);
    assert_eq!(on_hold(&project.evaluate()), ["doubt"]);
}

#[test]
fn a_hold_is_in_force_on_a_node_with_the_held_text_on_the_other_side_too() {
    // Arrange: the same text as a supporter and as a defeater.
    let mut project = Project::new(&mirrored());

    // Act: a hold on the con-side one.
    project.hold("bob", "doubt", "not grounded");

    // Assert: a successor is a node whose kind and hash are those of the
    // held text; the rule does not ask which side it is on.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["doubt", "leaf"]);
}

#[test]
fn reattaching_a_hold_that_fails_leaves_it_released_and_a_new_hold_in_force() {
    // Arrange: a hold in force on no node.
    let (mut project, old) = held_root();
    project.write(&[
        block("objective", "S", "another root claim", &["x"], &[]),
        fiat("x", "a leaf"),
    ]);
    project.approve("alice", "S");
    assert!(the_hold(&project.evaluate()).fails);

    // Act: a hold on a chosen node of the same side, quoting the old one,
    // and a release of the old one naming the new: a hold plus a release.
    let new = project.hold("carol", "S", "reattached from bob: the claim is too strong");
    assert_eq!(new.side(), old.side());
    project.append(RecordFields {
        label: Label::Release,
        comment: Some(format!("reattached as {}", new.id())),
        re: Some(old.id()),
        approver: "carol".to_owned(),
        ..fields_of(&old)
    });

    // Assert: the old hold is released, the new one is in force on the
    // chosen node, and nothing fails the overall result any more.
    let evaluation = project.evaluate();
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, new.id().to_string());
    assert_eq!(standing.approver, "carol");
    assert_eq!(standing.in_force_on, ["S"]);
    assert!(!standing.fails);
    assert_eq!(on_hold(&evaluation), ["S"]);
}

#[test]
fn a_hold_is_listed_with_the_tags_its_target_carried_and_tags_decide_nothing() {
    // Arrange: the same argument with and without tags on the held node.
    let tagged = |tags: &str| {
        vec![
            block("objective", "root", "the claim", &["leaf"], &[]),
            format!("fiat leaf{tags} {{\n    ```\n    taken as given\n    ```\n}}\n"),
        ]
    };
    let mut project = Project::new(&tagged(" #mass #review"));
    project.approve_all("alice");
    project.hold("bob", "leaf", "not given");

    // Act: every tag is taken off.
    let with_tags = project.evaluate();
    project.write(&tagged(""));
    let without_tags = project.evaluate();

    // Assert: the hold can be found by the tags recorded with it, and is
    // in force in the same place either way.
    assert_eq!(the_hold(&with_tags).tags, ["mass", "review"]);
    assert_eq!(the_hold(&without_tags).tags, ["mass", "review"]);
    assert_eq!(the_hold(&with_tags).in_force_on, ["leaf"]);
    assert_eq!(the_hold(&without_tags).in_force_on, ["leaf"]);
}

// --- What the review surfaces are handed -----------------------------------

#[test]
fn the_served_page_and_the_queue_show_a_hold_as_a_decline_for_now() {
    use inka_core::review::{QueueState, derive_queue_records};
    use inka_core::wire;

    // Arrange: a hold that reached A through the removed D.
    let (project, _) = dabp_held();
    project.write(&[
        block("objective", "A", "the first claim", &["x"], &[]),
        block("objective", "P", "the second claim", &["y"], &[]),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Act
    let page = serde_json::to_string(&wire::page(project.dir.path(), Some("alice")))
        .expect("a page serializes");
    let argument = project.argument();
    let records = records::load(&project.store(), argument.view.format).expect("loads");
    let queue = derive_queue_records(
        &argument.view,
        &argument.manifest.phases,
        &records,
        &argument.evidence,
        Some("alice"),
    )
    .expect("the queue derives");

    // Assert: the page has no cause for a hold yet, and is sent who and why
    // under the cause it has; the queue lists the node as declined, by the
    // holder, for a reviewer who has not judged its current text.
    assert!(
        page.contains(r#"{"cause":"declined","by":"bob","comment":"D is not shown"}"#),
        "{page}"
    );
    assert!(!page.contains("on_hold"), "{page}");
    let a = queue
        .items
        .iter()
        .find(|item| item.id == "A")
        .expect("A is queued");
    assert_eq!(
        a.state,
        QueueState::Declined {
            by: vec!["bob".to_owned()],
            undecided: true,
        }
    );
}

//! The counting rule, end to end from a project directory:
//! which acceptances count for a node, and where a hold is in force.
//!
//! Each test writes an argument, records judgements on it the way a review
//! does, edits the argument, and evaluates. The records a review cannot
//! write yet — an abstain, a release — are built here from the record they
//! are about. No argument here uses a tag: tags play no part in any of it.

use std::fs;
use std::path::PathBuf;

mod common;

use inka_core::argument::{Argument, load_argument};
use inka_core::counting::{Current, Placement, climbed, place, same_reviewer};
use inka_core::eval::{BlameReason, Evaluation, HoldStanding, evaluate};
use inka_core::identity::test_issuer;
use inka_core::record::node::{Frontend, Label, NodeFields, Record};
use inka_core::recording::{self, Expected, Operation};
use inka_core::records::{self, RECORDS_DIR, Records};
use inka_core::review::{
    BlockedItem, BlockedReason, QueueState, ReviewQueue, Reviewer, derive_queue,
};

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

/// A project without a policy in a temporary directory.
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
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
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

    /// Records the acceptance of `approver` on the node named `id` — with
    /// `hold`, a hold that says so — as a review does, and returns the
    /// record that was written. `comment` goes with an acceptance.
    fn decide(
        &mut self,
        approver: &str,
        id: &str,
        comment: Option<&str>,
        hold: Option<&str>,
    ) -> Record {
        let target = id.to_owned();
        let operation = match hold {
            None => Operation::Accept {
                target,
                comment: comment.map(str::to_owned),
                until: None,
            },
            Some(comment) => Operation::Hold {
                target,
                comment: Some(comment.to_owned()),
            },
        };
        let argument = self.argument();
        let store = self.store();
        let timestamp = self.now();
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        recording::apply(
            &reviewer,
            &argument.view,
            &argument.evidence,
            Expected::default(),
            operation,
            timestamp,
        )
        .unwrap_or_else(|error| panic!("`{id}` takes the decision: {error}"));
        self.records()
            .into_iter()
            .rfind(|record| record.reviewer() == approver)
            .expect("the record was written")
    }

    /// An accept or a resolved, by the side of the node.
    fn accept(&mut self, approver: &str, id: &str) -> Record {
        self.decide(approver, id, None, None)
    }

    /// An accept or a resolved of `approver` on the node named `id` that
    /// carries their reservation `until`, recorded under the phases of the
    /// project as every front end records, or what refused it.
    fn try_accept_until(
        &mut self,
        approver: &str,
        id: &str,
        until: &str,
    ) -> Result<Record, inka_core::review::DecideError> {
        let argument = self.argument();
        let store = self.store();
        let timestamp = self.now();
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: &argument.manifest.phases.current,
            policy_canonical: argument.policy_canonical.as_ref(),
            frontend: Frontend::Review,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        let operation = Operation::Accept {
            target: id.to_owned(),
            comment: Some("for this phase".to_owned()),
            until: Some(until.to_owned()),
        };
        let mut written = recording::apply_to(
            &reviewer,
            &argument,
            Expected::default(),
            operation,
            timestamp,
        )?;
        Ok(written.pop().expect("one record is written"))
    }

    /// [`Project::try_accept_until`], which is not refused.
    fn accept_until(&mut self, approver: &str, id: &str, until: &str) -> Record {
        self.try_accept_until(approver, id, until)
            .unwrap_or_else(|error| panic!("`{id}` takes the acceptance: {error}"))
    }

    /// An acceptance that says why, which a second record on a target must.
    fn accept_again(&mut self, approver: &str, id: &str) -> Record {
        self.decide(approver, id, Some("on reflection"), None)
    }

    fn accept_all(&mut self, approver: &str) {
        let ids: Vec<String> = self
            .argument()
            .view
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect();
        for id in ids {
            self.accept(approver, &id);
        }
    }

    fn hold(&mut self, approver: &str, id: &str, comment: &str) -> Record {
        self.decide(approver, id, None, Some(comment))
    }

    /// Appends `record` to the store as it stands, through the working
    /// tree of the project.
    fn write_record(&self, record: &Record) {
        let storage = inka_core::storage::WorkingTree::new(self.dir.path());
        records::append(&storage, &self.store(), record).expect("the record appends");
    }

    /// Appends a record built in the test.
    fn append(&mut self, fields: NodeFields) -> Record {
        let record = Record::new(NodeFields {
            timestamp: self.now(),
            ..fields
        })
        .expect("a valid record");
        self.write_record(&record);
        record
    }

    /// Appends a record built in the test, signed with the device key
    /// `device` of the GitHub account `account` under a certificate of the
    /// test issuer for the reviewer the fields name.
    fn append_signed(&mut self, fields: NodeFields, account: &str, device: u8) -> Record {
        let record = test_issuer::signed(
            NodeFields {
                timestamp: self.now(),
                ..fields
            },
            account,
            device,
        );
        self.write_record(&record);
        record
    }

    /// As [`Project::append_signed`], under a certificate whose display name
    /// is `display_name`.
    fn append_signed_as(
        &mut self,
        fields: NodeFields,
        account: &str,
        device: u8,
        display_name: &str,
    ) -> Record {
        let record = test_issuer::signed_as(
            NodeFields {
                timestamp: self.now(),
                ..fields
            },
            account,
            device,
            display_name,
        );
        self.write_record(&record);
        record
    }

    /// A release of `hold` by `approver`.
    fn release(&mut self, approver: &str, hold: &Record) -> Record {
        self.append(NodeFields {
            label: Label::Release,
            comment: Some("no longer an objection".to_owned()),
            re: Some(hold.id()),
            reviewer: approver.to_owned(),
            ..fields_of(hold)
        })
    }

    fn records(&self) -> Vec<Record> {
        records::load(&self.store(), inka_core::identity::Issuers::shipped())
            .expect("the store loads")
            .into_nodes()
    }

    /// The review queue of `reviewer`.
    fn queue(&self, reviewer: Option<&str>) -> ReviewQueue {
        let argument = self.argument();
        let records = records::load(&self.store(), inka_core::identity::Issuers::shipped())
            .expect("the store loads");
        derive_queue(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
            reviewer,
        )
        .expect("the queue derives")
    }

    /// Where `hold` is in force in the argument as it is now, and how many
    /// nodes were climbed from to find out.
    fn place(&self, hold: &Record) -> (Placement, usize) {
        let argument = self.argument();
        let current = Current::of(&argument.view, &argument.evidence).expect("the view hashes");
        (place(hold, &current), climbed(hold, &current))
    }

    /// Makes `current` the current phase, of `M1`, `M2`, in a policy that is
    /// formal ([`common::phases`]).
    fn phase(&self, current: &str) {
        common::phases(self.dir.path(), current);
    }

    /// The review state the served page gives the node `id` for `reviewer`,
    /// as it is sent.
    fn sent_review(&self, reviewer: &str, id: &str) -> serde_json::Value {
        let page = serde_json::to_value(inka_core::wire::page(
            self.dir.path(),
            Some(reviewer),
            inka_core::identity::Issuers::shipped(),
        ))
        .expect("a page serializes");
        page["nodes"]
            .as_array()
            .expect("the page lists its nodes")
            .iter()
            .find(|node| node["id"] == id)
            .unwrap_or_else(|| panic!("`{id}` is on the page"))["review"]
            .clone()
    }

    /// Delivers the test evidence `tests` names, or takes all evidence away.
    fn deliver(&self, tests: Option<&str>) {
        let evidence = match tests {
            Some(tests) => {
                fs::write(
                    self.dir.path().join("evidence.json"),
                    format!(r#"{{"v": 1, "tests": [{tests}]}}"#),
                )
                .expect("the evidence writes");
                "\n[evidence]\nfiles = [\"evidence.json\"]\n"
            }
            None => "",
        };
        fs::write(
            self.dir.path().join("inka.toml"),
            format!("[project]\nname = \"t\"\n\n[values]\nfiles = []\n{evidence}"),
        )
        .expect("the manifest writes");
    }

    fn evaluate(&self) -> Evaluation {
        let argument = self.argument();
        let records = records::load(&self.store(), inka_core::identity::Issuers::shipped())
            .expect("the store loads");
        assert!(matches!(records, Records { .. }));
        evaluate(
            &argument.view,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            &records,
            &argument.evidence,
        )
        .expect("the argument evaluates")
    }
}

/// The fields `record` was built from, to build another record about the
/// same node from.
fn fields_of(record: &Record) -> NodeFields {
    NodeFields {
        // Not carried over: a signature is over the fields it was made for.
        signature: None,
        ..record.fields()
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

/// What blame says of the node named `id`; nothing when it is not blamed.
fn reasons(evaluation: &Evaluation, id: &str) -> Vec<BlameReason> {
    evaluation
        .blame
        .iter()
        .find(|blame| blame.node == id)
        .map(|blame| blame.reasons.clone())
        .unwrap_or_default()
}

/// The one unreleased hold of an evaluation.
fn the_hold(evaluation: &Evaluation) -> &HoldStanding {
    match evaluation.holds.as_slice() {
        [hold] => hold,
        holds => panic!("expected one unreleased hold, got {holds:?}"),
    }
}

// --- Acceptances: matched by kind and hash -----------------------------------

/// `root` rests on `leaf` and `twin`, which say the same thing.
fn twins() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf", "twin"], &[]),
        fiat("leaf", "taken as given"),
        fiat("twin", "taken as given"),
    ]
}

#[test]
fn changing_a_nodes_id_without_changing_its_text_leaves_its_acceptances_counted() {
    // Arrange: everything accepted.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    project.accept_all("alice");
    assert!(project.evaluate().is_clean());

    // Act: `leaf` becomes `sheet`. No record is touched.
    project.write(&[
        block("objective", "root", "the claim", &["sheet"], &[]),
        fiat("sheet", "taken as given"),
    ]);

    // Assert: the record still says `fiat:leaf`, and counts for `sheet`. The
    // objective lists the same text, so its acceptance counts too.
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
fn two_nodes_with_identical_local_views_are_both_accepted_by_one_record() {
    // Arrange
    let mut project = Project::new(&twins());

    // Act: one accept, addressed to `leaf`.
    project.accept("alice", "leaf");

    // Assert
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
    assert_eq!(project.records().len(), 1);
}

#[test]
fn an_abstain_written_after_an_accept_on_the_same_target_leaves_the_accept_uncounted() {
    // Arrange
    let mut project = Project::new(&twins());
    let accept = project.accept("alice", "leaf");
    project.accept("bob", "root");

    // Act: alice abstains on what she accepted; bob's judgement is his own.
    project.append(NodeFields {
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
    assert_eq!(leaf.reasons, [BlameReason::MissingAcceptance]);
}

#[test]
fn of_an_approvers_judgements_on_a_target_the_last_one_in_the_file_counts() {
    // Arrange & Act: abstain, then accept — the other way round.
    let mut project = Project::new(&twins());
    let accept = project.accept("alice", "leaf");
    project.append(NodeFields {
        label: Label::Abstain,
        ..fields_of(&accept)
    });
    project.accept_again("alice", "twin");

    // Assert: the accept addressed to `twin` is on the same target — the
    // same kind and hash — and is the later judgement.
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
}

#[test]
fn a_release_of_someone_elses_hold_does_not_displace_the_releasers_accept() {
    // Arrange: alice accepts `leaf`; bob holds it.
    let mut project = Project::new(&twins());
    project.accept("alice", "leaf");
    let hold = project.hold("bob", "leaf", "not given at all");
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);

    // Act: alice releases bob's hold, and abstains on judging it besides.
    project.release("alice", &hold);
    project.append(NodeFields {
        label: Label::Abstain,
        comment: None,
        re: Some(hold.id()),
        reviewer: "alice".to_owned(),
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
    // Arrange & Act: alice accepts the pro-side one, which is an accept.
    let mut project = Project::new(&mirrored());
    let accept = project.accept("alice", "leaf");
    assert_eq!(accept.label(), Label::Accept);

    // Assert: the same hash on the con side is not accepted by it.
    // (The counterclaim lists nothing, so it stands whatever is recorded;
    // what is asked here is whether an acceptance of it counts.)
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [
            BlameReason::MissingAcceptance,
            BlameReason::DefeaterStanding
        ]
    );

    // Act: bob accepts the con-side one, which is a resolved.
    let mut project = Project::new(&mirrored());
    let resolved = project.accept("bob", "doubt");
    assert_eq!(resolved.label(), Label::Resolved);
    assert_eq!(resolved.view_hash(), accept.view_hash());

    // Assert: nor the other way round.
    let evaluation = project.evaluate();
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::DefeaterStanding]
    );
    assert_eq!(
        reasons(&evaluation, "leaf"),
        [BlameReason::MissingAcceptance]
    );

    // Each by its own approver, both count.
    project.accept("alice", "leaf");
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf"]);
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::DefeaterStanding]
    );
}

#[test]
fn one_approver_has_one_judgement_on_a_kind_and_hash_whichever_side_it_was_given_on() {
    // Arrange: the two records of one approver on the two mirrored nodes
    // agree in kind and view hash, so they are on the same target.
    let mut project = Project::new(&mirrored());
    project.accept("alice", "leaf");

    // Act: a second record of hers on that target, which must say why.
    project.accept_again("alice", "doubt");

    // Assert: the resolved is her last judgement on that target, and the
    // accept before it no longer counts.
    let evaluation = project.evaluate();
    assert_eq!(
        reasons(&evaluation, "leaf"),
        [BlameReason::MissingAcceptance]
    );
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::DefeaterStanding]
    );
}

#[test]
fn an_unsigned_record_under_the_name_of_a_signed_approver_does_not_displace_the_signed_judgement() {
    // Arrange: an accept by `alice`, signed.
    let mut project = Project::new(&twins());
    let written = project.accept("bob", "leaf");
    let signed = project.append_signed(
        NodeFields {
            reviewer: "alice".to_owned(),
            ..fields_of(&written)
        },
        "1001",
        1,
    );

    // Act: someone gives the name `alice` and abstains, unsigned; bob, whose
    // accept was unsigned, abstains too.
    let unsigned = project.append(NodeFields {
        label: Label::Abstain,
        ..fields_of(&signed)
    });
    project.append(NodeFields {
        label: Label::Abstain,
        ..fields_of(&written)
    });

    // Assert: a signed record and an unsigned one are never from the same
    // approver, so the signed accept stands and counts.
    assert!(!same_reviewer(&signed, &unsigned));
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
}

#[test]
fn two_signed_records_under_one_name_and_two_accounts_are_two_approvers() {
    // Arrange: a signed accept of the account 1001.
    let mut project = Project::new(&twins());
    let written = project.accept("bob", "leaf");
    let first = project.append_signed(
        NodeFields {
            reviewer: "alice".to_owned(),
            ..fields_of(&written)
        },
        "1001",
        1,
    );
    project.append(NodeFields {
        label: Label::Abstain,
        ..fields_of(&written)
    });

    // Act: an abstain under the same name from another account, as when a
    // freed login name is taken by someone else.
    let second = project.append_signed(
        NodeFields {
            label: Label::Abstain,
            ..fields_of(&first)
        },
        "2002",
        2,
    );

    // Assert: each has a judgement of its own, told apart by the account
    // number in the certificates, so the earlier accept stands.
    assert!(!same_reviewer(&first, &second));
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
    // The same account is the same approver, from another device too, and
    // its abstain does displace.
    let third = project.append_signed(
        NodeFields {
            label: Label::Abstain,
            ..fields_of(&first)
        },
        "1001",
        3,
    );
    assert!(same_reviewer(&first, &third));
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);
}

#[test]
fn an_acceptance_of_an_earlier_text_is_stale_under_the_name_it_was_addressed_to() {
    // Arrange
    let mut project = Project::new(&twins());
    project.accept("alice", "leaf");

    // Act: reword `leaf`; `twin` keeps the accepted text.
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
        [BlameReason::ChangedSinceAccepted {
            by: vec![unsigned("alice")]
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

/// `dabp`, everything accepted by alice, and D held by bob.
fn dabp_held() -> (Project, Record) {
    let mut project = Project::new(&dabp());
    project.accept_all("alice");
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

    // Act: reword D. Its acceptances go stale; the hold does not.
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
            by: unsigned("bob"),
            comment: "D is not shown".to_owned(),
            target: "fiat:D".to_owned(),
            unmet: Vec::new(),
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
    project.accept_all("alice");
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
    project.accept_all("alice");
    project.hold("bob", "D", "D is not shown");

    // Act: P gets a new id and a new text, and no longer lists D.
    project.write(&[
        block("objective", "Q", "the first root, restated", &["x"], &[]),
        block("objective", "R", "the second root", &["D"], &[]),
        fiat("D", "the held text"),
        fiat("x", "beside D under P"),
    ]);
    project.accept("alice", "Q");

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
    project.accept("alice", "S");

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
    assert_eq!(standing.by, unsigned("bob"));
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
    assert_eq!(on_hold(&project.evaluate()), ["A", "P"]);

    // Act: anyone may release. Then A and P, whose lists changed, can be
    // accepted as they read now.
    let release = project.release("carol", &hold);
    assert_eq!(release.re(), Some(hold.id()));
    project.accept("alice", "A");
    project.accept("alice", "P");

    // Assert
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

#[test]
fn without_a_policy_anyone_releases_a_hold_and_every_record_counts_signed_or_not_from_every_front_end()
 {
    // Arrange: five leaves, each held by sato, in a project without a
    // policy.
    let leaves = ["a", "b", "c", "d", "e"];
    let mut blocks = vec![block("objective", "root", "the claim", &leaves, &[])];
    // Each leaf reads differently: an acceptance covers nodes of one kind
    // and text, so one acceptance must not stand for the five.
    blocks.extend(
        leaves
            .iter()
            .map(|id| fiat(id, &format!("{id} is taken as given"))),
    );
    let mut project = Project::new(&blocks);
    project.accept("alice", "root");
    let holds: Vec<Record> = leaves
        .iter()
        .map(|id| project.hold("sato", id, "not shown"))
        .collect();
    assert_eq!(on_hold(&project.evaluate()), leaves);

    // Act: on each of four leaves, someone other than sato releases the
    // hold and accepts, unsigned, from one of the front ends; on the fifth,
    // both records are signed.
    let front_ends = [
        Frontend::Review,
        Frontend::ReviewArgs,
        Frontend::Serve,
        Frontend::Browser,
    ];
    let release_of = |hold: &Record, reviewer: &str, frontend: Frontend| NodeFields {
        label: Label::Release,
        comment: Some("no longer an objection".to_owned()),
        re: Some(hold.id()),
        reviewer: reviewer.to_owned(),
        frontend,
        ..fields_of(hold)
    };
    let accept_of = |hold: &Record, reviewer: &str, frontend: Frontend| NodeFields {
        label: Label::Accept,
        comment: None,
        re: None,
        reviewer: reviewer.to_owned(),
        frontend,
        ..fields_of(hold)
    };
    for (hold, frontend) in holds.iter().zip(front_ends) {
        project.append(release_of(hold, "carol", frontend));
        project.append(accept_of(hold, "bob", frontend));
    }
    project.append_signed(release_of(&holds[4], "erin", Frontend::Review), "1001", 1);
    project.append_signed(accept_of(&holds[4], "erin", Frontend::Review), "1001", 1);

    // Assert: no hold is left, and each leaf is established by the one
    // acceptance it has.
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert!(evaluation.is_clean(), "{evaluation:?}");
    assert_eq!(established(&evaluation), ["a", "b", "c", "d", "e", "root"]);
}

#[test]
fn an_accept_a_resolved_an_abstain_and_a_new_hold_leave_a_hold_in_force() {
    // Arrange: a pro-side node and a con-side node, each held.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &["doubt"]),
        fiat("leaf", "the margin is ten percent"),
        fiat("doubt", "the margin was never measured"),
    ]);
    let accept = project.accept("alice", "leaf");
    let resolved = project.accept("alice", "doubt");
    project.accept("alice", "root");
    let on_leaf = project.hold("bob", "leaf", "the margin is not shown");
    let on_doubt = project.hold("carol", "doubt", "the doubt is not grounded");

    // Act: the holders themselves, and others, record everything but a
    // release: an accept, a resolved, abstains on the node and on the hold,
    // and a second hold. A review refuses an acceptance of a node on hold, so
    // the acceptances are records written past it: what is asked here is what
    // evaluation makes of them.
    for (acceptance, approvers) in [(&accept, ["bob", "dave"]), (&resolved, ["carol", "dave"])] {
        for approver in approvers {
            project.append(NodeFields {
                reviewer: approver.to_owned(),
                comment: Some("all the same".to_owned()),
                ..fields_of(acceptance)
            });
        }
    }
    // Assert: the acceptances lift nothing, the holder's own included. Both
    // holds are in force as soon as the acceptances are written — looked at
    // here, before an abstain could put back what an acceptance had hidden.
    let after_the_acceptances = project.evaluate();
    let in_force: Vec<&str> = after_the_acceptances
        .holds
        .iter()
        .map(|hold| hold.id.as_str())
        .collect();
    assert_eq!(
        in_force,
        [on_leaf.id().to_string(), on_doubt.id().to_string()]
    );
    assert_eq!(on_hold(&after_the_acceptances), ["doubt", "leaf"]);

    for hold in [&on_leaf, &on_doubt] {
        project.append(NodeFields {
            label: Label::Abstain,
            comment: None,
            ..fields_of(hold)
        });
        project.append(NodeFields {
            label: Label::Abstain,
            comment: None,
            re: Some(hold.id()),
            reviewer: "erin".to_owned(),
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
    project.accept("alice", "S");
    assert!(the_hold(&project.evaluate()).fails);

    // Act: a hold on a chosen node of the same side, quoting the old one,
    // and a release of the old one naming the new: a hold plus a release.
    let new = project.hold("carol", "S", "reattached from bob: the claim is too strong");
    assert_eq!(new.side(), old.side());
    project.append(NodeFields {
        label: Label::Release,
        comment: Some(format!("reattached as {}", new.id())),
        re: Some(old.id()),
        reviewer: "carol".to_owned(),
        ..fields_of(&old)
    });

    // Assert: the old hold is released, the new one is in force on the
    // chosen node, and nothing fails the overall result any more.
    let evaluation = project.evaluate();
    let standing = the_hold(&evaluation);
    assert_eq!(standing.id, new.id().to_string());
    assert_eq!(standing.by, unsigned("carol"));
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
    project.accept_all("alice");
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

// --- The climb: each node that is gone, once -------------------------------

/// A hold on `leaf` under `root`, and the project it was written in.
fn a_held_leaf() -> (Project, Record) {
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf", "other"], &[]),
        fiat("leaf", "the held text"),
        fiat("other", "beside it"),
    ]);
    let hold = project.hold("bob", "leaf", "not shown");
    (project, hold)
}

/// `hold` as it would have been written had `edges` been above its node.
fn with_ancestors(hold: &Record, edges: &[(&str, &str)]) -> Record {
    Record::new(NodeFields {
        ancestors: edges
            .iter()
            .map(|(lister, listed)| [(*lister).to_owned(), (*listed).to_owned()])
            .collect(),
        ..fields_of(hold)
    })
    .expect("a valid record")
}

/// `layers` layers of two nodes above `leaf`: both nodes of the first list
/// `leaf`, and both nodes of each further layer list both of the one below.
/// The number of recorded paths from `leaf` to the top doubles with every
/// layer.
fn layered(layers: usize) -> Vec<(String, String)> {
    let mut edges = Vec::new();
    for layer in 1..=layers {
        for lister in [format!("a{layer}"), format!("b{layer}")] {
            if layer == 1 {
                edges.push((lister, "leaf".to_owned()));
            } else {
                edges.push((lister.clone(), format!("a{}", layer - 1)));
                edges.push((lister, format!("b{}", layer - 1)));
            }
        }
    }
    edges
}

#[test]
fn many_removed_layers_of_two_listers_are_each_climbed_from_once() {
    // Arrange: forty layers recorded above the held node, 2^40 paths to the
    // top, and all of it gone with the held node. Climbed path by path this
    // does not come back.
    let (project, hold) = a_held_leaf();
    let layers = 40;
    let mut edges = layered(layers);
    let lost = with_ancestors(
        &hold,
        &edges
            .iter()
            .map(|(lister, listed)| (lister.as_str(), listed.as_str()))
            .collect::<Vec<_>>(),
    );
    // The same, with the surviving root recorded as listing the top layer.
    edges.push(("root".to_owned(), format!("a{layers}")));
    edges.push(("root".to_owned(), format!("b{layers}")));
    let kept = with_ancestors(
        &hold,
        &edges
            .iter()
            .map(|(lister, listed)| (lister.as_str(), listed.as_str()))
            .collect::<Vec<_>>(),
    );
    project.write(&[
        block("objective", "root", "the claim", &["other"], &[]),
        fiat("other", "beside it"),
    ]);

    // Act
    let (lost_placement, lost_climbed) = project.place(&lost);
    let (kept_placement, kept_climbed) = project.place(&kept);

    // Assert: the held node and the eighty that are gone, once each. With
    // nothing recorded above the top layer, both of its nodes are where a
    // path is lost; with the root above it, the root takes the hold.
    assert_eq!(lost_climbed, 1 + 2 * layers);
    assert_eq!(kept_climbed, 1 + 2 * layers);
    assert_eq!(
        lost_placement,
        Placement {
            in_force_on: [].into(),
            lost_at: vec!["a40".to_owned(), "b40".to_owned()],
        }
    );
    assert_eq!(
        kept_placement,
        Placement {
            in_force_on: ["root".to_owned()].into(),
            lost_at: Vec::new(),
        }
    );
}

#[test]
fn two_removed_listers_that_share_a_removed_lister_reach_what_is_above_it() {
    // Arrange: a diamond. `top` lists `left` and `right`, which both list
    // the held node.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["top", "other"], &[]),
        block("structure", "top", "the top", &["left", "right"], &[]),
        block("structure", "left", "the left", &["leaf"], &[]),
        block("structure", "right", "the right", &["leaf"], &[]),
        fiat("leaf", "the held text"),
        fiat("other", "beside it"),
    ]);
    let hold = project.hold("bob", "leaf", "not shown");
    assert_eq!(hold.ancestors().len(), 5);

    // Act: the whole diamond goes.
    project.write(&[
        block("objective", "root", "the claim", &["other"], &[]),
        fiat("other", "beside it"),
    ]);

    // Assert: the root takes the hold, through either side, and nothing is
    // lost. `top` is climbed from once: the held node, the two sides, it.
    let (placement, climbed) = project.place(&hold);
    assert_eq!(
        placement,
        Placement {
            in_force_on: ["root".to_owned()].into(),
            lost_at: Vec::new(),
        }
    );
    assert_eq!(climbed, 4);
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).in_force_on, ["root"]);
    assert!(!the_hold(&evaluation).fails);

    // The same diamond with nothing recorded above `top`: lost there, and
    // said once though two paths come to it.
    let cut = with_ancestors(
        &hold,
        &[
            ("left", "leaf"),
            ("right", "leaf"),
            ("top", "left"),
            ("top", "right"),
        ],
    );
    let (placement, climbed) = project.place(&cut);
    assert_eq!(
        placement,
        Placement {
            in_force_on: [].into(),
            lost_at: vec!["top".to_owned()],
        }
    );
    assert_eq!(climbed, 4);

    // One side still there and listing nothing of the held text: it takes
    // the hold and ends its path, and the other side is climbed through.
    project.write(&[
        block("objective", "root", "the claim", &["left", "other"], &[]),
        block("structure", "left", "the left", &["other"], &[]),
        fiat("other", "beside it"),
    ]);
    let (placement, _) = project.place(&hold);
    assert_eq!(
        placement,
        Placement {
            in_force_on: ["left".to_owned(), "root".to_owned()].into(),
            lost_at: Vec::new(),
        }
    );
}

#[test]
fn recorded_ancestors_that_form_a_cycle_end_the_climb_and_lose_a_path_at_each_node_on_it() {
    // Arrange: what inka never writes — `m1` lists the held node, `m2`
    // lists `m1`, and `m1` lists `m2`. None of them exists.
    let (project, hold) = a_held_leaf();
    project.write(&[
        block("objective", "root", "the claim", &["other"], &[]),
        fiat("other", "beside it"),
    ]);
    let looped = with_ancestors(&hold, &[("m1", "leaf"), ("m2", "m1"), ("m1", "m2")]);
    // A node that lists itself, and one the held node is recorded as
    // listing.
    let itself = with_ancestors(&hold, &[("m1", "leaf"), ("m1", "m1")]);
    let through_the_held = with_ancestors(&hold, &[("m1", "leaf"), ("leaf", "m1")]);
    // A cycle with a way out: `m1` is also listed by the surviving root.
    let with_a_way_out = with_ancestors(
        &hold,
        &[("m1", "leaf"), ("m2", "m1"), ("m1", "m2"), ("root", "m1")],
    );

    // Act & Assert: each ends, and every node that is gone and on a cycle
    // is where a path is lost. The held node is not such a place.
    let lost_at = |record: &Record| project.place(record).0.lost_at;
    assert_eq!(lost_at(&looped), ["m1", "m2"]);
    assert_eq!(lost_at(&itself), ["m1"]);
    assert_eq!(lost_at(&through_the_held), ["m1"]);
    // The way out is taken — the root has the hold — and the hold fails
    // all the same: the record is not one an argument gives.
    let (placement, climbed) = project.place(&with_a_way_out);
    assert_eq!(
        placement,
        Placement {
            in_force_on: ["root".to_owned()].into(),
            lost_at: vec!["m1".to_owned(), "m2".to_owned()],
        }
    );
    assert!(placement.fails());
    assert_eq!(climbed, 3);
}

#[test]
fn a_cycle_entered_by_two_recorded_ways_fails_the_hold_whichever_is_climbed_first() {
    // Arrange: `a` and `b` both list the held node and each other, and the
    // surviving root lists `b`. By way of `a` the climb comes to the root
    // through `b`; by way of `b` it comes to `a`, whose only lister is `b`,
    // already passed.
    let (project, hold) = a_held_leaf();
    project.write(&[
        block("objective", "root", "the claim", &["other"], &[]),
        fiat("other", "beside it"),
    ]);
    let edges = [
        ("a", "leaf"),
        ("b", "leaf"),
        ("b", "a"),
        ("a", "b"),
        ("root", "b"),
    ];

    // Act
    let (placement, climbed) = project.place(&with_ancestors(&hold, &edges));

    // Assert: the hold reaches the root, and does not pass for sound: a
    // path is lost at `a`, as climbing path by path finds, and at `b`,
    // which is on the cycle with it.
    assert_eq!(
        placement,
        Placement {
            in_force_on: ["root".to_owned()].into(),
            lost_at: vec!["a".to_owned(), "b".to_owned()],
        }
    );
    assert!(placement.fails());
    assert_eq!(climbed, 3);

    // The same with the names the other way round, so that the other way
    // is climbed first: nothing depends on the order.
    let mirrored = [
        ("b", "leaf"),
        ("a", "leaf"),
        ("a", "b"),
        ("b", "a"),
        ("root", "a"),
    ];
    let (placement, _) = project.place(&with_ancestors(&hold, &mirrored));
    assert_eq!(placement.lost_at, ["a", "b"]);
    assert_eq!(placement.in_force_on, ["root".to_owned()].into());

    // Through the evaluation: the hold is listed as failing.
    project.write_record(&with_ancestors(&hold, &edges));
    let evaluation = project.evaluate();
    let failing: Vec<&HoldStanding> = evaluation.holds.iter().filter(|hold| hold.fails).collect();
    assert_eq!(failing.len(), 1, "{:?}", evaluation.holds);
    assert_eq!(failing[0].lost_at, ["a", "b"]);
    assert_eq!(failing[0].in_force_on, ["root"]);
    assert!(!evaluation.is_clean());
}

// --- Order in the file, and one hold among several --------------------------

#[test]
fn the_last_judgement_is_the_last_in_the_file_whatever_the_timestamps_say() {
    // Arrange: an accept, written first.
    let mut project = Project::new(&twins());
    let accept = project.accept("alice", "leaf");
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);

    // Act: an abstain written after it, whose timestamp is a year earlier.
    let earlier: inka_core::record::Timestamp =
        "2025-12-07T08:00:00Z".parse().expect("a valid timestamp");
    assert!(earlier.to_string() < accept.timestamp().to_string());
    let abstain = Record::new(NodeFields {
        label: Label::Abstain,
        timestamp: earlier,
        ..fields_of(&accept)
    })
    .expect("a valid record");
    project.write_record(&abstain);

    // Assert: the abstain is the later line, and so her last judgement.
    // Counting by the newest timestamp would keep the accept.
    let written = project.records();
    assert_eq!(written.last(), Some(&abstain));
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);
}

#[test]
fn of_two_holds_by_one_approver_on_one_target_a_release_ends_the_one_it_names() {
    // Arrange: bob holds `leaf` twice.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    project.accept_all("alice");
    let older = project.hold("bob", "leaf", "the margin is not shown");
    let newer = project.hold("bob", "leaf", "nor is the method");
    assert_ne!(older.id(), newer.id());
    assert!(same_reviewer(&older, &newer));
    assert_eq!(older.target(), newer.target());
    assert_eq!(older.view_hash(), newer.view_hash());

    // Act: the newer one is released.
    project.release("bob", &newer);

    // Assert: the older one is not his "earlier judgement, replaced". It is
    // in force, and stops `leaf`.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).id, older.id().to_string());
    assert_eq!(on_hold(&evaluation), ["leaf"]);
    assert!(!evaluation.is_clean());

    // Act & Assert: and ends with its own release.
    project.release("bob", &older);
    let evaluation = project.evaluate();
    assert_eq!(evaluation.holds, []);
    assert!(evaluation.is_clean(), "{evaluation:?}");
}

// --- A hold on a node that has no hash --------------------------------------

const TEST_ID: &str = "tests/margin.rs::holds";

/// `root` rests on the bind `tested`, which names [`TEST_ID`].
fn bound(evidence: &str) -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["tested"], &[]),
        format!("bind tested {{\n    ```\n    the margin holds\n    ```\n    {evidence}\n}}\n\n"),
    ]
}

/// The reasons blame gives for `id`.
fn blamed_for<'e>(evaluation: &'e Evaluation, id: &str) -> &'e [BlameReason] {
    &evaluation
        .blame
        .iter()
        .find(|blame| blame.node == id)
        .unwrap_or_else(|| panic!("`{id}` is blamed"))
        .reasons
}

#[test]
fn a_hold_on_a_bind_stays_in_force_and_is_shown_when_the_bind_loses_its_hash() {
    // Arrange: a bind with its evidence delivered, accepted, then held.
    let test = format!("test: \"{TEST_ID}\"");
    let mut project = Project::new(&bound(&test));
    project.deliver(Some(&format!(
        r#"{{"id": "{TEST_ID}", "body": "fn holds() {{}}", "executions": [{{"case": "default", "outcome": "pass"}}]}}"#
    )));
    project.accept_all("alice");
    assert!(project.evaluate().is_clean());
    project.hold("bob", "tested", "the test checks nothing");
    let on_hold_by_bob = BlameReason::OnHold {
        by: unsigned("bob"),
        comment: "the test checks nothing".to_owned(),
        target: "bind:tested".to_owned(),
        unmet: Vec::new(),
    };
    assert_eq!(
        blamed_for(&project.evaluate(), "tested"),
        std::slice::from_ref(&on_hold_by_bob)
    );
    let held = project.queue(Some("alice"));
    assert!(
        matches!(
            held.items
                .iter()
                .find(|item| item.id == "tested")
                .map(|item| &item.state),
            Some(QueueState::OnHold { .. })
        ),
        "{held:?}"
    );
    assert_eq!(
        project.sent_review("carol", "tested"),
        serde_json::json!({
            "state": "on_hold",
            "by": [{"reviewer": "bob", "display_name": null, "frontend": "review"}],
            "undecided": true,
        })
    );

    // Act: the evidence is taken away. The bind is hashed with its
    // reference now.
    project.deliver(None);
    assert_eq!(
        project.sent_review("carol", "tested"),
        serde_json::json!({
            "state": "on_hold",
            "by": [{"reviewer": "bob", "display_name": null, "frontend": "review"}],
            "undecided": true,
        })
    );

    // Assert: on hold, and missing its evidence — both: the project
    // imports none now. The queue offers it as on hold, and says why its
    // evidence is not there.
    assert_eq!(
        blamed_for(&project.evaluate(), "tested"),
        [
            on_hold_by_bob.clone(),
            BlameReason::NoEvidenceConfigured {
                target: TEST_ID.to_owned()
            }
        ]
    );
    let in_queue = |project: &Project| -> (QueueState, Option<BlockedReason>) {
        let queue = project.queue(Some("alice"));
        assert_eq!(queue.blocked, []);
        let item = queue
            .items
            .into_iter()
            .find(|item| item.id == "tested")
            .expect("queued");
        (item.state, item.without_evidence)
    };
    let (state, without) = in_queue(&project);
    assert!(matches!(state, QueueState::OnHold { .. }), "{state:?}");
    assert_eq!(
        without,
        Some(BlockedReason::NoEvidenceConfigured {
            target: TEST_ID.to_owned()
        })
    );

    // Act: the bind under the same id now names veriq evidence, which is
    // not evaluated.
    project.write(&bound("veriq: \"margin.verify\""));

    // Assert: the same, for the other way a bind's evidence is not there.
    assert_eq!(
        blamed_for(&project.evaluate(), "tested"),
        [on_hold_by_bob, BlameReason::VeriqNotEvaluated]
    );
    let (state, without) = in_queue(&project);
    assert!(matches!(state, QueueState::OnHold { .. }), "{state:?}");
    assert_eq!(without, Some(BlockedReason::VeriqNotEvaluated));

    // A bind nobody holds is offered for a judgement.
    let mut free = Project::new(&bound(&test));
    free.accept("alice", "root");
    let (state, without) = in_queue(&free);
    assert_eq!(state, QueueState::NotAccepted);
    assert!(without.is_some());
}

// --- A deadline that has passed ---------------------------------------------

/// `root` rests on `leaf`, which is to be replaced by the phase M1.
fn with_a_deadline() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &[]),
        "fiat leaf {\n    ```\n    taken as given for now\n    ```\n    until: M1\n}\n\n"
            .to_owned(),
    ]
}

fn expired() -> BlockedReason {
    BlockedReason::UntilExpired {
        until: "M1".to_owned(),
    }
}

#[test]
fn an_acceptance_counts_until_the_phase_of_its_node_has_passed_and_not_after() {
    // Arrange: everything accepted in M1, the phase `leaf` is given until.
    let mut project = Project::new(&with_a_deadline());
    project.phase("M1");
    project.accept_all("alice");
    assert_eq!(established(&project.evaluate()), ["leaf", "root"]);
    assert_eq!(project.queue(Some("bob")).blocked, []);

    // Act: the project moves to M2. Nothing is edited, nothing recorded.
    project.phase("M2");

    // Assert: the acceptance of `leaf` no longer counts, and the reason given
    // is the deadline, not a missing acceptance. No new acceptance would count
    // either, so review does not offer the node.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), [] as [&str; 0]);
    assert_eq!(
        blamed_for(&evaluation, "leaf"),
        [BlameReason::UntilExpired {
            until: "M1".to_owned()
        }]
    );
    let queue = project.queue(Some("bob"));
    assert!(
        queue.items.iter().all(|item| item.id != "leaf"),
        "{queue:?}"
    );
    assert_eq!(
        queue.blocked,
        [BlockedItem {
            id: "leaf".to_owned(),
            mode: inka_core::view::Mode::Fiat,
            reasons: vec![expired()],
            held_by: Vec::new(),
        }]
    );
}

#[test]
fn a_held_node_past_its_deadline_is_blocked_with_its_holders_and_is_not_offered() {
    // Arrange: `leaf`, given until M1, held by bob in M1.
    let mut project = Project::new(&with_a_deadline());
    project.phase("M1");
    project.accept_all("alice");
    project.hold("bob", "leaf", "not given");

    // Assert: before the deadline a held node is offered to a reviewer who
    // has not judged it.
    assert_eq!(
        queued(&project, "carol", "leaf"),
        Some(QueueState::OnHold {
            by: vec![unsigned("bob")],
            undecided: true,
        })
    );
    assert_eq!(project.queue(Some("carol")).blocked, []);

    // Act: the phase moves on while the hold remains.
    project.phase("M2");

    // Assert: an acceptance recorded now would never count, hold or no hold,
    // so the node is not offered. It is blocked for its deadline, and the
    // hold on it is still said, here and on the page.
    let queue = project.queue(Some("carol"));
    assert!(
        queue.items.iter().all(|item| item.id != "leaf"),
        "{queue:?}"
    );
    assert_eq!(
        queue.blocked,
        [BlockedItem {
            id: "leaf".to_owned(),
            mode: inka_core::view::Mode::Fiat,
            reasons: vec![expired()],
            held_by: vec![unsigned("bob")],
        }]
    );
    assert_eq!(
        project.sent_review("carol", "leaf"),
        serde_json::json!({
            "state": "blocked",
            "reasons": [{"cause": "until_expired", "until": "M1"}],
            "held_by": [{"reviewer": "bob", "display_name": null, "frontend": "review"}],
        })
    );
    // Evaluation still blames the hold: it stops the node whatever its
    // deadline.
    assert_eq!(on_hold(&project.evaluate()), ["leaf"]);

    // The reviewer's shape: the hold comes to a node with a deadline from
    // a supporter of it that was removed.
    let mut climbed = Project::new(&[
        block("objective", "root", "the claim", &["branch"], &[]),
        "structure branch {\n    ```\n    the branch\n    ```\n    supporters: held, kept\n    until: M1\n}\n\n".to_owned(),
        fiat("held", "the held text"),
        fiat("kept", "beside it"),
    ]);
    climbed.phase("M1");
    climbed.hold("bob", "held", "not shown");
    climbed.write(&[
        block("objective", "root", "the claim", &["branch"], &[]),
        "structure branch {\n    ```\n    the branch\n    ```\n    supporters: kept\n    until: M1\n}\n\n".to_owned(),
        fiat("kept", "beside it"),
    ]);
    assert!(matches!(
        queued(&climbed, "carol", "branch"),
        Some(QueueState::OnHold {
            undecided: true,
            ..
        })
    ));
    climbed.phase("M2");
    assert_eq!(queued(&climbed, "carol", "branch"), None);
    assert_eq!(
        climbed.queue(Some("carol")).blocked,
        [BlockedItem {
            id: "branch".to_owned(),
            mode: inka_core::view::Mode::Structure,
            reasons: vec![expired()],
            held_by: vec![unsigned("bob")],
        }]
    );
}

// --- Whose judgement is the reviewer's own ----------------------------------

/// The state the queue of `reviewer` gives `id`, or `None` when it is not
/// queued.
fn queued(project: &Project, reviewer: &str, id: &str) -> Option<QueueState> {
    project
        .queue(Some(reviewer))
        .items
        .into_iter()
        .find(|item| item.id == id)
        .map(|item| item.state)
}

#[test]
fn a_signed_judgement_under_the_reviewers_name_is_not_the_reviewers_own() {
    // Arrange: bob holds `leaf`. A signed abstain on it carries the name
    // `alice`.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let hold = project.hold("bob", "leaf", "not given");
    // An abstain on the hold: "I do not judge whether it should be released".
    let abstain = NodeFields {
        label: Label::Abstain,
        comment: None,
        re: Some(hold.id()),
        reviewer: "alice".to_owned(),
        ..fields_of(&hold)
    };
    project.append_signed(abstain.clone(), "1001", 1);
    let declined = |undecided: bool| {
        Some(QueueState::OnHold {
            by: vec![unsigned("bob")],
            undecided,
        })
    };

    // Assert: a session that names itself `alice` and signs nothing has not
    // dealt with the hold on `leaf`, and is asked.
    assert_eq!(queued(&project, "alice", "leaf"), declined(true));

    // Act & Assert: once it has, it is told and not asked.
    project.append(abstain);
    assert_eq!(queued(&project, "alice", "leaf"), declined(false));
}

/// The node `id` as the page of `reviewer` gives it.
fn on_the_page(project: &Project, reviewer: &str, id: &str) -> inka_core::wire::NodeData {
    let storage = inka_core::storage::WorkingTree::new(project.dir.path());
    let page = inka_core::review::page(
        &project.argument(),
        &project.store(),
        &storage,
        Some(reviewer),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
    page.snapshot
        .nodes
        .into_iter()
        .find(|node| node.id == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"))
}

#[test]
fn a_signed_acceptance_under_the_reviewers_name_is_not_shown_as_the_sessions_own() {
    for signed in [true, false] {
        // Arrange: `leaf` is accepted under the name `alice` — by a signed
        // record, written here from an accept of the same content, or, as
        // the control, by an unsigned one of that content.
        let mut project = Project::new(&[
            block("objective", "root", "the claim", &["leaf"], &[]),
            fiat("leaf", "taken as given"),
        ]);
        if signed {
            let accept = project.accept("zed", "leaf");
            fs::remove_file(project.store().join("zed.jsonl")).expect("the file is removed");
            project.append_signed(
                NodeFields {
                    reviewer: "alice".to_owned(),
                    ..fields_of(&accept)
                },
                "1001",
                1,
            );
        } else {
            project.accept("alice", "leaf");
        }
        let own = |project: &Project, id: &str| {
            on_the_page(project, "alice", id).own.map(|own| own.label)
        };

        // Assert: the session that names itself `alice` signs nothing. The
        // unsigned accept is its own judgement; the signed one is not.
        let expected = (!signed).then_some(Label::Accept);
        assert_eq!(own(&project, "leaf"), expected, "signed: {signed}");

        // Act & Assert: the node is renamed, its text kept. The judgement
        // follows the text, for the session whose it is.
        project.write(&[
            block("objective", "root", "the claim", &["sheet"], &[]),
            fiat("sheet", "taken as given"),
        ]);
        assert_eq!(own(&project, "sheet"), expected, "signed: {signed}");

        // Act & Assert: under the id it was accepted under, its text is
        // edited. What the session accepted before is shown to the session
        // that accepted it, with what changed, and to no other.
        project.write(&[
            block("objective", "root", "the claim", &["leaf"], &[]),
            fiat("leaf", "taken as given, more or less"),
        ]);
        let edited = on_the_page(&project, "alice", "leaf");
        assert_eq!(edited.own, None, "signed: {signed}");
        assert_eq!(
            edited.accepted_before.is_some(),
            !signed,
            "signed: {signed}"
        );
        assert_eq!(
            edited.changed_since_accepted.is_some(),
            !signed,
            "signed: {signed}"
        );
        // The description is compared line by line by the core, as every
        // front end shows it.
        if let Some(changed) = &edited.changed_since_accepted {
            use inka_core::lines::{Line, LineChange, LineDifference};
            let line = |change, text: &str| Line {
                change,
                text: text.to_owned(),
            };
            assert_eq!(
                changed.description.as_ref().map(|text| &text.lines),
                Some(&LineDifference::Lines {
                    lines: vec![
                        line(LineChange::Removed, "taken as given"),
                        line(LineChange::Added, "taken as given, more or less"),
                    ]
                })
            );
        }
    }
}

#[test]
fn the_page_groups_the_holders_of_a_node_by_who_they_are_and_not_by_display_name() {
    // Arrange: one signed reviewer holds `leaf` twice, under certificates
    // with two display names, and `abe` holds it unsigned.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let first = project.hold("zed", "leaf", "not given");
    let second = project.hold("zed", "leaf", "nor shown");
    fs::remove_file(project.store().join("zed.jsonl")).expect("the file is removed");
    for (hold, display_name) in [(&first, "Iwata Taro"), (&second, "Taro Iwata")] {
        project.append_signed_as(
            NodeFields {
                reviewer: "iwata".to_owned(),
                ..fields_of(hold)
            },
            "1001",
            1,
            display_name,
        );
    }
    project.hold("abe", "leaf", "too strong");
    let signed = |display_name: &str| inka_core::judge::Judge {
        reviewer: "iwata".to_owned(),
        display_name: Some(display_name.to_owned()),
        frontend: Frontend::Review,
    };

    // Act
    let leaf = on_the_page(&project, "carol", "leaf");

    // Assert: the reviewer is one holder, shown as their last hold has
    // them, beside `abe`.
    assert_eq!(leaf.holds.len(), 3);
    assert_eq!(
        leaf.holders,
        [unsigned("abe"), signed("Taro Iwata")],
        "{leaf:?}"
    );
    // Released, each hold leaves the others, in the order of the store
    // (`abe` first): the reviewer's other hold keeps them a holder, under
    // the display name it carries.
    let remaining: Vec<&[inka_core::judge::Judge]> = leaf
        .holds
        .iter()
        .map(|hold| hold.remaining_holders.as_slice())
        .collect();
    assert_eq!(
        remaining,
        [
            &[signed("Taro Iwata")][..],
            &[unsigned("abe"), signed("Taro Iwata")][..],
            &[unsigned("abe"), signed("Iwata Taro")][..],
        ]
    );
}

#[test]
fn a_signed_acceptance_under_the_reviewers_name_does_not_take_the_node_off_their_queue() {
    // Arrange: `leaf` is accepted by a signed record that carries the name
    // `alice`, written here from an accept of the same content.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let accept = project.accept("zed", "leaf");
    fs::remove_file(project.store().join("zed.jsonl")).expect("the file is removed");
    project.append_signed(
        NodeFields {
            reviewer: "alice".to_owned(),
            ..fields_of(&accept)
        },
        "1001",
        1,
    );
    assert_eq!(established(&project.evaluate()), ["leaf"]);

    // Assert: the acceptance counts, under the name it carries, and is not
    // the session's: `leaf` is on its queue as accepted by another, shown
    // as verified, with the display name of its certificate.
    assert_eq!(
        queued(&project, "alice", "leaf"),
        Some(QueueState::AcceptedByOthers {
            by: vec![inka_core::judge::Judge {
                reviewer: "alice".to_owned(),
                display_name: Some("alice".to_owned()),
                frontend: Frontend::Review,
            }]
        })
    );

    // Act: the node is renamed, its text kept. The acceptance follows it.
    project.write(&[
        block("objective", "root", "the claim", &["sheet"], &[]),
        fiat("sheet", "taken as given"),
    ]);
    assert_eq!(
        queued(&project, "alice", "sheet"),
        Some(QueueState::AcceptedByOthers {
            by: vec![inka_core::judge::Judge {
                reviewer: "alice".to_owned(),
                display_name: Some("alice".to_owned()),
                frontend: Frontend::Review,
            }]
        })
    );

    // Act & Assert: an acceptance the session records itself takes it off.
    project.accept("alice", "sheet");
    assert_eq!(queued(&project, "alice", "sheet"), None);
    // For a reviewer of another name it was accepted by others either way,
    // by two approvers that share a name: the signed one first, shown as
    // verified, and the unsigned one as not. A queue read for no one lists
    // nothing that is satisfied.
    assert_eq!(
        queued(&project, "carol", "sheet"),
        Some(QueueState::AcceptedByOthers {
            by: vec![
                inka_core::judge::Judge {
                    reviewer: "alice".to_owned(),
                    display_name: Some("alice".to_owned()),
                    frontend: Frontend::Review,
                },
                unsigned("alice"),
            ]
        })
    );
    assert!(
        project
            .queue(None)
            .items
            .iter()
            .all(|item| item.id != "sheet")
    );
}

// --- A name in another case is the same approver ----------------------------

const SMALL: &str = "alice@example.com";
const CAPITAL: &str = "Alice@Example.com";

#[test]
fn an_abstain_under_one_spelling_replaces_the_accept_under_the_other() {
    // Arrange: an accept under one spelling of the address.
    let mut project = Project::new(&twins());
    let accept = project.accept(SMALL, "leaf");
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);

    // Act: an abstain on the same target under the other.
    let abstain = project.append(NodeFields {
        label: Label::Abstain,
        reviewer: CAPITAL.to_owned(),
        ..fields_of(&accept)
    });

    // Assert: one approver, whose last judgement on the target is the
    // abstain. Each record keeps the name as it was entered, in one file.
    assert!(same_reviewer(&accept, &abstain));
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);
    let written = project.records();
    let spelled: Vec<&str> = written.iter().map(Record::reviewer).collect();
    assert_eq!(spelled, [SMALL, CAPITAL]);
    assert_eq!(
        fs::read_dir(project.store())
            .expect("lists")
            .filter(|entry| entry.as_ref().expect("an entry").path().is_file())
            .count(),
        1
    );

    // Act & Assert: and an accept under the first spelling replaces that.
    project.decide(SMALL, "twin", Some("looked again"), None);
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);
}

#[test]
fn a_judgement_written_to_a_store_with_two_files_for_one_approver_is_their_last() {
    // Arrange: an accept under one spelling, in the file the store made.
    let mut project = Project::new(&twins());
    let accept = project.accept(SMALL, "leaf");
    // A second file for the same approver, put there by hand, which sorts
    // before the first: capitals come before small letters. A file system
    // that does not tell case apart cannot hold it, and there is then
    // nothing to test.
    let by_hand = Record::new(NodeFields {
        reviewer: CAPITAL.to_owned(),
        comment: Some("as I said".to_owned()),
        ..fields_of(&accept)
    })
    .expect("a valid record");
    fs::write(
        project.store().join(format!("{CAPITAL}.jsonl")),
        format!("{}\n", serde_json::to_string(&by_hand).expect("JSON")),
    )
    .expect("the file writes");
    let store = project.store();
    let files = || {
        fs::read_dir(&store)
            .expect("lists")
            .filter(|entry| entry.as_ref().expect("an entry").path().is_file())
            .count()
    };
    if files() != 2 {
        return;
    }
    assert_eq!(project.records(), [by_hand.clone(), accept.clone()]);
    assert_eq!(established(&project.evaluate()), ["leaf", "twin"]);

    // Act: the approver withdraws, through the store.
    let abstain = project.append(NodeFields {
        label: Label::Abstain,
        comment: Some("I looked too quickly".to_owned()),
        reviewer: "ALICE@example.com".to_owned(),
        ..fields_of(&accept)
    });

    // Assert: the abstain is read after every record they had, in either
    // file, and is their last judgement: nothing is accepted any more.
    assert_eq!(files(), 2);
    assert_eq!(project.records(), [by_hand, accept, abstain]);
    assert_eq!(established(&project.evaluate()), [] as [&str; 0]);
}

#[test]
fn two_names_are_one_approver_only_when_case_is_all_that_differs_and_both_are_signed_or_neither() {
    let mut project = Project::new(&twins());
    let small = project.accept(SMALL, "leaf");
    let with = |approver: &str, account: Option<&str>| {
        let fields = NodeFields {
            reviewer: approver.to_owned(),
            ..fields_of(&small)
        };
        match account {
            Some(account) => test_issuer::signed(fields, account, 1),
            None => Record::new(fields).expect("a valid record"),
        }
    };

    assert!(same_reviewer(&small, &with(CAPITAL, None)));
    assert!(same_reviewer(&small, &with("ALICE@EXAMPLE.COM", None)));
    assert!(!same_reviewer(&small, &with("alice@example.org", None)));
    assert!(!same_reviewer(&small, &with("alice2@example.com", None)));
    // Signed: the name the same way, and the account as well.
    let signed = with(SMALL, Some("1001"));
    assert!(same_reviewer(&signed, &with(CAPITAL, Some("1001"))));
    assert!(!same_reviewer(&signed, &with(CAPITAL, Some("2002"))));
    assert!(!same_reviewer(
        &signed,
        &with("alice@example.org", Some("1001"))
    ));
    assert!(!same_reviewer(&signed, &with(CAPITAL, None)));
    assert!(!same_reviewer(&small, &with(CAPITAL, Some("1001"))));
    // A signed record that has not been verified is of no approver another
    // record is of.
    let unverified = Record::new(NodeFields {
        reviewer: SMALL.to_owned(),
        signature: signed.signature().cloned(),
        ..fields_of(&small)
    })
    .expect("a valid record");
    assert!(unverified.signer().is_none());
    assert!(!same_reviewer(&signed, &unverified));
}

#[test]
fn a_session_under_one_spelling_sees_the_judgement_under_the_other_as_its_own() {
    // Arrange: `leaf` accepted under one spelling; `root` held by bob, and
    // the hold abstained on under that spelling too.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    project.accept(SMALL, "leaf");
    let hold = project.hold("bob", "root", "too wide");
    project.append(NodeFields {
        label: Label::Abstain,
        comment: None,
        re: Some(hold.id()),
        reviewer: SMALL.to_owned(),
        ..fields_of(&hold)
    });

    // Act & Assert: the session of the other spelling has accepted `leaf`,
    // and has dealt with the hold on `root`: nothing is left for it to be
    // asked.
    for reviewer in [SMALL, CAPITAL, "ALICE@EXAMPLE.COM"] {
        assert_eq!(queued(&project, reviewer, "leaf"), None, "{reviewer}");
        assert_eq!(
            queued(&project, reviewer, "root"),
            Some(QueueState::OnHold {
                by: vec![unsigned("bob")],
                undecided: false,
            }),
            "{reviewer}"
        );
    }
    // A name that differs by more than case is another approver's session.
    assert_eq!(
        queued(&project, "alice@example.org", "leaf"),
        Some(QueueState::AcceptedByOthers {
            by: vec![unsigned(SMALL)]
        })
    );
    assert!(matches!(
        queued(&project, "alice@example.org", "root"),
        Some(QueueState::OnHold {
            undecided: true,
            ..
        })
    ));
}

#[test]
fn a_name_is_shown_as_it_was_entered_on_the_record_that_is_shown() {
    // Arrange: two holds on `leaf` by one approver, under two spellings,
    // and an acceptance of `root` under each spelling of another.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let first = project.hold("Bob@Example.com", "leaf", "not given");
    let second = project.hold("bob@example.com", "leaf", "nor shown");
    assert!(same_reviewer(&first, &second));
    project.accept(CAPITAL, "root");

    // Assert: each hold under the name on it, in blame and in the list of
    // holds.
    let evaluation = project.evaluate();
    let by: Vec<&str> = blamed_for(&evaluation, "leaf")
        .iter()
        .map(|reason| match reason {
            BlameReason::OnHold { by, .. } => by.reviewer.as_str(),
            other => panic!("expected a hold, got {other:?}"),
        })
        .collect();
    assert_eq!(by, ["Bob@Example.com", "bob@example.com"]);
    let holders: Vec<&str> = evaluation
        .holds
        .iter()
        .map(|hold| hold.by.reviewer.as_str())
        .collect();
    assert_eq!(holders, ["Bob@Example.com", "bob@example.com"]);
    // The page is sent the same names.
    let page = serde_json::to_string(&inka_core::wire::page(
        project.dir.path(),
        Some("carol"),
        inka_core::identity::Issuers::shipped(),
    ))
    .expect("a page serializes");
    assert!(
        page.contains(
            r#""by":{"reviewer":"Bob@Example.com","display_name":null,"frontend":"review"},"comment":"not given""#
        ),
        "{page}"
    );
    assert!(
        page.contains(
            r#""by":{"reviewer":"bob@example.com","display_name":null,"frontend":"review"},"comment":"nor shown""#
        ),
        "{page}"
    );
    // Where one name stands for the approver of several records, it is the
    // one approver, once, as the last of those records has the name.
    assert_eq!(
        queued(&project, "carol", "leaf"),
        Some(QueueState::OnHold {
            by: vec![unsigned("bob@example.com")],
            undecided: true,
        })
    );
    // An acceptance is listed under the name on the record that counts.
    assert_eq!(
        queued(&project, "carol", "root"),
        Some(QueueState::AcceptedByOthers {
            by: vec![unsigned(CAPITAL)]
        })
    );
    project.decide(SMALL, "root", Some("looked again"), None);
    assert_eq!(
        queued(&project, "carol", "root"),
        Some(QueueState::AcceptedByOthers {
            by: vec![unsigned(SMALL)]
        })
    );
    // Nothing was folded in the store.
    let written = project.records();
    let spelled: Vec<&str> = written.iter().map(Record::reviewer).collect();
    assert_eq!(
        spelled,
        [CAPITAL, SMALL, "Bob@Example.com", "bob@example.com"]
    );
}

// --- Read through the storage it is asked to read through --------------------

#[test]
fn the_page_of_a_project_counts_the_records_its_reader_holds() {
    use std::path::Path;

    use inka_core::argument::load_argument_with;
    use inka_core::review;
    use inka_core::storage::InMemory;

    // Arrange: a project held in memory, with nothing on disk, in which bob
    // holds the leaf and alice has accepted the root.
    let storage = InMemory::new();
    let project = Path::new("project");
    storage.put(
        "project/inka.toml",
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    );
    storage.put(
        "project/argument/a.inka",
        [
            block("objective", "root", "the claim", &["leaf"], &[]),
            fiat("leaf", "taken as given"),
        ]
        .concat(),
    );
    let argument = load_argument_with(project, &storage).expect("the project loads");
    let store = records::store_dir(project);
    let record_as = |approver: &str, operation: Operation, second: u32| {
        let reviewer = Reviewer {
            storage: &storage,
            records_dir: &store,
            approver,
            phase: "",
            policy_canonical: None,
            frontend: Frontend::Serve,
            issuers: inka_core::identity::Issuers::shipped(),
            device: None,
        };
        recording::apply(
            &reviewer,
            &argument.view,
            &argument.evidence,
            Expected::default(),
            operation,
            format!("2026-12-07T08:00:{second:02}Z")
                .parse()
                .expect("a valid timestamp"),
        )
        .expect("the decision is recorded");
    };
    record_as(
        "alice",
        Operation::Accept {
            target: "root".to_owned(),
            comment: None,
            until: None,
        },
        1,
    );
    record_as(
        "bob",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("not given".to_owned()),
        },
        2,
    );

    // Act: the page, read through that storage.
    let page = review::page(
        &argument,
        &store,
        &storage,
        Some("carol"),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");

    // Assert: the hold and the acceptance it read are the ones in memory.
    let state_of = |id: &str| {
        page.queue
            .items
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.state.clone())
    };
    assert_eq!(
        state_of("leaf"),
        Some(QueueState::OnHold {
            by: vec![unsigned_in("bob", Frontend::Serve)],
            undecided: true,
        })
    );
    assert_eq!(
        state_of("root"),
        Some(QueueState::AcceptedByOthers {
            by: vec![unsigned_in("alice", Frontend::Serve)]
        })
    );
    // And the working tree knows nothing of it.
    assert!(!Path::new("project").exists());
}

// --- What the review surfaces are handed -----------------------------------

/// The page of the project for `reviewer`, as it is sent.
fn sent_page(project: &Project, reviewer: &str) -> serde_json::Value {
    serde_json::to_value(inka_core::wire::page(
        project.dir.path(),
        Some(reviewer),
        inka_core::identity::Issuers::shipped(),
    ))
    .expect("a page serializes")
}

#[test]
fn the_page_carries_a_hold_that_fails_the_overall_result_when_no_target_shows_it() {
    // Arrange: the root held, then replaced by another root under another
    // name and with another text, and every node accepted.
    let mut project = Project::new(&[
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    let hold = project.hold("bob", "root", "too strong");
    project.write(&[
        block("objective", "other", "another claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]);
    project.accept_all("alice");

    // Act
    let evaluation = project.evaluate();
    let page = sent_page(&project, "alice");

    // Assert: every node is established and nothing is left for alice to
    // judge, and the argument does not pass. The page says why: the hold,
    // by its identifier, with who placed it, on what, and that it is in
    // force on no node. The count of established nodes is what it was.
    assert_eq!(established(&evaluation), ["leaf", "other"]);
    assert!(!evaluation.is_clean());
    assert_eq!(page["established"], 2);
    assert_eq!(page["total"], 2);
    assert_eq!(page["queue"]["walk"], serde_json::json!([]));
    assert_eq!(
        page["failing_holds"],
        serde_json::json!([{
            "id": hold.id().to_string(),
            "by": {"reviewer": "bob", "display_name": null, "frontend": "review"},
            "target": "objective:root",
            "comment": "too strong",
            "in_force_on": [],
            "lost_at": [],
            "side": "pro",
            "text": page["failing_holds"][0]["text"].clone(),
            "abstained": false,
            "released": false,
            "tags": [],
            "without_target": true,
            "destinations": ["leaf", "other"],
        }])
    );
    // The text as it was when the hold was placed.
    assert_eq!(page["failing_holds"][0]["text"]["description"], "the claim");
    assert_eq!(project.queue(Some("alice")).items, []);

    // Act: the hold is released.
    project.release("carol", &hold);

    // Assert: nothing fails, and the page lists nothing as failing.
    assert!(project.evaluate().is_clean());
    let page = sent_page(&project, "alice");
    assert_eq!(page["failing_holds"], serde_json::json!([]), "{page}");
    assert_eq!(page["established"], 2);
}

#[test]
fn the_page_says_where_the_climb_of_a_failing_hold_was_lost_and_leaves_out_a_sound_hold() {
    // Arrange: D held under A and B, B under P.
    let (project, hold) = dabp_held();

    // Assert: in force on D and nothing lost — the hold is on the page as
    // the state of D, and is not listed as failing.
    let page = sent_page(&project, "carol");
    assert_eq!(page["failing_holds"], serde_json::json!([]), "{page}");

    // Act: D is renamed with its text kept, and every node recorded above
    // it is gone.
    project.write(&[
        block("objective", "N", "a new claim", &["E", "x", "y"], &[]),
        fiat("E", "the held text"),
        fiat("x", "beside D under A"),
        fiat("y", "beside B under P"),
    ]);

    // Assert: in force on E, and failing for the paths lost at A and P.
    let page = sent_page(&project, "carol");
    assert_eq!(
        page["failing_holds"],
        serde_json::json!([{
            "id": hold.id().to_string(),
            "by": {"reviewer": "bob", "display_name": null, "frontend": "review"},
            "target": "fiat:D",
            "comment": "D is not shown",
            "in_force_on": ["E"],
            "lost_at": ["A", "P"],
            "side": "pro",
            "text": page["failing_holds"][0]["text"].clone(),
            "abstained": false,
            "released": false,
            "tags": [],
            "without_target": true,
            "destinations": page["failing_holds"][0]["destinations"].clone(),
        }])
    );
    assert_ne!(page["failing_holds"][0]["text"], serde_json::Value::Null);
    // It can be reattached to a node of its side, the one it is still in
    // force on among them, in the order a review visits them.
    assert_eq!(
        page["failing_holds"][0]["destinations"],
        serde_json::json!(["E", "x", "y", "N"])
    );
}

#[test]
fn the_served_page_and_the_queue_show_a_hold_as_a_hold() {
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
    let page = wire::page(
        project.dir.path(),
        Some("alice"),
        inka_core::identity::Issuers::shipped(),
    );
    let queue = project.queue(Some("alice"));

    // Assert: the page is sent who holds, why and where the hold was
    // placed, on each node the hold is in force on and on no other; the
    // queue lists the node as on hold, by the holder, for a reviewer who
    // has not dealt with the hold.
    let sent: serde_json::Value = serde_json::to_value(&page).expect("a page serializes");
    let nodes = sent["nodes"].as_array().expect("the page lists its nodes");
    let status_of = |id: &str| {
        &nodes
            .iter()
            .find(|node| node["id"] == id)
            .unwrap_or_else(|| panic!("`{id}` is on the page"))["status"]
    };
    for id in ["A", "P"] {
        assert_eq!(
            status_of(id),
            &serde_json::json!({
                "state": "blamed",
                "reasons": [{
                    "cause": "on_hold",
                    "by": {"reviewer": "bob", "display_name": null, "frontend": "review"},
                    "comment": "D is not shown",
                    "target": "fiat:D",
                }],
            }),
            "{id}"
        );
    }
    for id in ["x", "y"] {
        assert_eq!(status_of(id)["state"], "established", "{id}");
    }
    // Nothing of a decline is sent: a release ends a hold, not an edit.
    for id in ["A", "P"] {
        assert_eq!(
            project.sent_review("alice", id),
            serde_json::json!({
                "state": "on_hold",
                "by": [{"reviewer": "bob", "display_name": null, "frontend": "review"}],
                "undecided": true,
            }),
            "{id}"
        );
    }
    let page = sent.to_string();
    assert!(!page.contains("declined"), "{page}");
    assert!(!page.contains("ended_by"), "{page}");
    let a = queue
        .items
        .iter()
        .find(|item| item.id == "A")
        .expect("A is queued");
    assert_eq!(
        a.state,
        QueueState::OnHold {
            by: vec![unsigned("bob")],
            undecided: true,
        }
    );
}

/// An unsigned judge, as the records of these tests are made.
fn unsigned(reviewer: &str) -> inka_core::judge::Judge {
    inka_core::judge::Judge {
        reviewer: reviewer.to_owned(),
        display_name: None,
        frontend: Frontend::Review,
    }
}

/// An unsigned judge, as a record made in `frontend` is shown.
fn unsigned_in(reviewer: &str, frontend: Frontend) -> inka_core::judge::Judge {
    inka_core::judge::Judge {
        reviewer: reviewer.to_owned(),
        display_name: None,
        frontend,
    }
}

// --- A reviewer's own `until` ------------------------------------------------

/// `root` rests on `leaf`; neither has a deadline of its own.
fn plain() -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["leaf"], &[]),
        fiat("leaf", "taken as given"),
    ]
}

/// The one record an evaluation leaves out, as its JSON gives it.
fn the_left_out(evaluation: &Evaluation) -> serde_json::Value {
    match evaluation.left_out.as_slice() {
        [record] => serde_json::to_value(record).expect("it serializes"),
        records => panic!("expected one record left out, got {records:?}"),
    }
}

#[test]
fn an_accept_counts_until_the_phase_of_its_own_until_has_passed_and_not_after() {
    // Arrange: in M1, alice accepts `root`, and `leaf` until M1.
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept("alice", "root");
    let reserved = project.accept_until("alice", "leaf", "M1");
    assert_eq!(reserved.label(), Label::Accept);
    assert_eq!(reserved.until(), Some("M1"));

    // Assert: in the phase it names it counts, and nothing is left out.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf", "root"]);
    assert_eq!(evaluation.left_out, []);

    // Act: the project moves to M2. Nothing is edited, nothing recorded.
    project.phase("M2");

    // Assert: the accept no longer counts, and it is listed with the
    // reason, which names its `until` and the current phase.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), [] as [&str; 0]);
    assert_eq!(
        reasons(&evaluation, "leaf"),
        [BlameReason::MissingAcceptance]
    );
    assert_eq!(
        the_left_out(&evaluation),
        serde_json::json!({
            "id": reserved.id().to_string(),
            "label": "accept",
            "by": {"reviewer": "alice", "display_name": null, "frontend": "review"},
            "target": "fiat:leaf",
            "node": "leaf",
            "rules": [],
            "until": {"phase": "M1", "current": "M2", "listed": true},
        })
    );
    assert_eq!(
        inka_core::eval::left_out_entry(&evaluation.left_out[0]),
        "accept by ? alice in inka review on leaf: left out by its own until:M1: the current \
         phase `M2` is past it"
    );
    // The node is the reviewer's to judge again, and anyone else's.
    assert_eq!(
        queued(&project, "alice", "leaf"),
        Some(QueueState::NotAccepted)
    );
    assert_eq!(
        queued(&project, "bob", "leaf"),
        Some(QueueState::NotAccepted)
    );
}

#[test]
fn a_resolved_counts_until_the_phase_of_its_own_until_has_passed_and_not_after() {
    // Arrange: in M1, bob resolves the counterclaim `doubt` until M1.
    let mut project = Project::new(&mirrored());
    project.phase("M1");
    let reserved = project.accept_until("bob", "doubt", "M1");
    assert_eq!(reserved.label(), Label::Resolved);

    // Assert: it counts. The counterclaim lists nothing, so it stands
    // whatever is recorded; what is asked is whether the resolved counts.
    let evaluation = project.evaluate();
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [BlameReason::DefeaterStanding]
    );
    assert_eq!(evaluation.left_out, []);

    // Act
    project.phase("M2");

    // Assert: past M1 it does not, and it is listed.
    let evaluation = project.evaluate();
    assert_eq!(
        reasons(&evaluation, "doubt"),
        [
            BlameReason::MissingAcceptance,
            BlameReason::DefeaterStanding
        ]
    );
    let left_out = the_left_out(&evaluation);
    assert_eq!(left_out["label"], "resolved");
    assert_eq!(left_out["node"], "doubt");
    assert_eq!(
        left_out["until"],
        serde_json::json!({"phase": "M1", "current": "M2", "listed": true})
    );
}

#[test]
fn an_acceptance_whose_own_until_names_a_later_phase_still_counts() {
    // Arrange & Act: accepted in M1 until M2, and the project moves to M2.
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept("alice", "root");
    project.accept_until("alice", "leaf", "M2");
    project.phase("M2");

    // Assert: M2 is not past M2.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf", "root"]);
    assert_eq!(evaluation.left_out, []);
}

#[test]
fn an_acceptance_past_its_own_until_is_still_its_reviewers_last_judgement() {
    // Arrange: alice accepts `leaf` without a reservation, then again
    // until M1; bob accepts it without one.
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept("alice", "root");
    project.accept("alice", "leaf");
    project.accept_until("alice", "leaf", "M1");

    // Act
    project.phase("M2");

    // Assert: the earlier accept of alice does not count in place of the
    // later one: going on takes a new record.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), [] as [&str; 0]);
    assert_eq!(evaluation.left_out.len(), 1);

    // Act: alice accepts again, which a further record must say why.
    project.accept_again("alice", "leaf");

    // Assert: the new record is the last, and counts; nothing is left out.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf", "root"]);
    assert_eq!(evaluation.left_out, []);
}

#[test]
fn an_acceptance_of_another_reviewer_counts_beside_one_past_its_own_until() {
    // Arrange
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept("alice", "root");
    project.accept_until("alice", "leaf", "M1");
    project.accept("bob", "leaf");

    // Act
    project.phase("M2");

    // Assert: bob's counts, alice's is left out and said.
    let evaluation = project.evaluate();
    assert_eq!(established(&evaluation), ["leaf", "root"]);
    assert_eq!(the_left_out(&evaluation)["by"]["reviewer"], "alice");
    // The node is still offered to alice, whose own acceptance is not
    // among those that count.
    assert_eq!(
        queued(&project, "alice", "leaf"),
        Some(QueueState::AcceptedByOthers {
            by: vec![unsigned("bob")]
        })
    );
}

#[test]
fn an_until_is_refused_without_phases_for_an_unknown_phase_and_for_a_phase_already_passed() {
    // Arrange: a project without a policy has no phases.
    let mut project = Project::new(&plain());

    // Act & Assert
    let error = project
        .try_accept_until("alice", "leaf", "M1")
        .expect_err("refused without phases");
    assert_eq!(
        error.to_string(),
        "`until: M1` names a phase, and the project has none: the phases are declared by \
         `phases` and `current` in the policy"
    );

    // Arrange: the phases M1 and M2, the current one M2.
    project.phase("M2");

    // Act & Assert: a phase the project does not list.
    let error = project
        .try_accept_until("alice", "leaf", "M9")
        .expect_err("refused for an unknown phase");
    assert_eq!(
        error.to_string(),
        "unknown phase `M9` in `until`; the `phases` of the policy lists `M1`, `M2`"
    );

    // Act & Assert: a phase the project is past.
    let error = project
        .try_accept_until("alice", "leaf", "M1")
        .expect_err("refused for a phase already passed");
    assert_eq!(
        error.to_string(),
        "the current phase `M2` is past `until: M1`: the record would count for nothing"
    );

    // Assert: nothing was written, and the current phase is taken.
    assert_eq!(
        project
            .records()
            .iter()
            .filter(|r| r.until().is_some())
            .count(),
        0
    );
    project.accept_until("alice", "leaf", "M2");
}

#[test]
fn an_acceptance_whose_own_until_names_a_phase_the_project_does_not_list_is_left_out_and_said() {
    // Arrange: an accept written by hand whose `until` names no phase of
    // the project, as after a phase was renamed or removed.
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept("alice", "root");
    let accept = project.accept("bob", "leaf");
    project.append(NodeFields {
        reviewer: "alice".to_owned(),
        until: Some("M9".to_owned()),
        ..fields_of(&accept)
    });
    // bob takes his acceptance back, so that only alice's is asked of.
    project.append(NodeFields {
        label: Label::Abstain,
        ..fields_of(&accept)
    });

    // Act
    let evaluation = project.evaluate();

    // Assert: the phase cannot be placed, so the record is not shown to be
    // within it: it is left out, as `fresh(p)` leaves out a record whose
    // phase is not listed, and the evaluation goes on.
    assert_eq!(established(&evaluation), [] as [&str; 0]);
    assert_eq!(
        the_left_out(&evaluation)["until"],
        serde_json::json!({"phase": "M9", "current": "M1", "listed": false})
    );
    assert_eq!(
        inka_core::eval::left_out_entry(&evaluation.left_out[0]),
        "accept by ? alice in inka review on leaf: left out by its own until:M9: the `phases` \
         of the policy does not list it, and the current phase is `M1`"
    );
}

#[test]
fn without_a_policy_an_acceptance_that_carries_an_until_is_left_out_and_said() {
    // Arrange: a project without a policy has no phases, and records no
    // `until`; this one was written by hand, or the policy was taken away.
    let mut project = Project::new(&plain());
    project.accept("alice", "root");
    let accept = project.accept("bob", "leaf");
    project.append(NodeFields {
        reviewer: "alice".to_owned(),
        until: Some("M1".to_owned()),
        ..fields_of(&accept)
    });

    // Act
    let evaluation = project.evaluate();

    // Assert: bob's counts; alice's is left out, and listed though there
    // is no policy to leave anything out.
    assert_eq!(established(&evaluation), ["leaf", "root"]);
    assert_eq!(
        the_left_out(&evaluation)["until"],
        serde_json::json!({"phase": "M1", "current": null, "listed": false})
    );
    assert_eq!(
        inka_core::eval::left_out_entry(&evaluation.left_out[0]),
        "accept by ? alice in inka review on leaf: left out by its own until:M1: the project \
         has no phases"
    );
}

#[test]
fn a_hold_that_carries_an_until_stops_its_node_past_that_phase_as_any_hold_does() {
    // Arrange: a hold written by hand with an `until`, which no front end
    // writes: the reservation is read on an acceptance only.
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept_all("alice");
    let hold = project.hold("bob", "leaf", "not shown");
    let mut project_records = project.records();
    assert_eq!(
        project_records.pop().map(|record| record.id()),
        Some(hold.id())
    );
    let reserved = project.append(NodeFields {
        comment: Some("not shown, for now".to_owned()),
        until: Some("M1".to_owned()),
        reviewer: "carol".to_owned(),
        ..fields_of(&hold)
    });
    project.release("bob", &hold);

    // Act
    project.phase("M2");

    // Assert: carol's hold is in force, and nothing is left out.
    let evaluation = project.evaluate();
    assert_eq!(the_hold(&evaluation).id, reserved.id().to_string());
    assert_eq!(on_hold(&evaluation), ["leaf"]);
    assert_eq!(evaluation.left_out, []);
}

#[test]
fn a_page_gives_the_reviewer_the_until_of_their_own_judgement_and_the_phases_one_may_name() {
    // Arrange
    let mut project = Project::new(&plain());
    project.phase("M1");
    project.accept_until("alice", "leaf", "M2");

    // Act
    let page = serde_json::to_value(inka_core::wire::page(
        project.dir.path(),
        Some("alice"),
        inka_core::identity::Issuers::shipped(),
    ))
    .expect("a page serializes");

    // Assert
    let leaf = page["nodes"]
        .as_array()
        .expect("the page lists its nodes")
        .iter()
        .find(|node| node["id"] == "leaf")
        .expect("`leaf` is on the page");
    assert_eq!(
        leaf["own"],
        serde_json::json!({"label": "accept", "comment": "for this phase", "until": "M2"})
    );
    assert_eq!(page["deadlines"]["ahead"], serde_json::json!(["M1", "M2"]));

    // Act: the project moves on.
    project.phase("M2");
    let page = serde_json::to_value(inka_core::wire::page(
        project.dir.path(),
        Some("alice"),
        inka_core::identity::Issuers::shipped(),
    ))
    .expect("a page serializes");

    // Assert: a phase the project is past is not one a record may name.
    assert_eq!(page["deadlines"]["ahead"], serde_json::json!(["M2"]));
}

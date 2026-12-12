//! The function of the core that applies an operation, [`review::apply`]:
//! each of the five labels a record can carry, the hold a release or an
//! abstain refers to, and the reattachment of a hold, through the one
//! function every front end records through.
//!
//! The projects are held in memory, so nothing here depends on a file
//! system.

use std::path::{Path, PathBuf};

use inka_core::approvals::StoreError;
use inka_core::argument::{Argument, load_argument_with};
use inka_core::graph::Side;
use inka_core::hash::{LocalView, StoredView, ViewHash};
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::record::{Label as LabelV1, Timestamp};
use inka_core::records::{self, Records, VIEWS_DIR};
use inka_core::review::{self, DecideError, Decision, Expected, Operation, Refusal, Reviewer};
use inka_core::storage::{EntryKind, InMemory, ReadText};
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

const PROJECT: &str = "project";

/// `root` rests on `leaf` and is argued against by `doubt`, which is
/// answered by `answer`.
const ARGUMENT: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
     fiat doubt {\n    ```\n    the claim is too strong\n    ```\n    defeaters: answer\n}\n\n\
     fiat answer {\n    ```\n    the claim is as strong as the evidence\n    ```\n}\n";

/// A project of `format` held in memory, whose argument is `argument`.
fn project(format: u8, argument: &str) -> InMemory {
    let storage = InMemory::new();
    let line = if format == 1 {
        String::new()
    } else {
        format!("format = {format}\n")
    };
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        format!(
            "[project]\nname = \"t\"\n{line}\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n"
        ),
    );
    storage.put(Path::new(PROJECT).join("argument").join("a.inka"), argument);
    storage
}

/// The argument of the project `storage` holds, as it reads now.
fn argument(storage: &InMemory) -> Argument {
    // Through a reader of its own: the storage under test keeps what was
    // read through it as the condition of its writes.
    let copy = InMemory::new();
    for path in every_file(storage) {
        copy.put(&path, storage.get(&path).expect("the file is held"));
    }
    load_argument_with(Path::new(PROJECT), &copy).expect("the project loads")
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-08T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// Applies `operation` for `approver` to the project `storage` holds, the
/// way `inka review` does when a decision is given as arguments.
fn apply(
    storage: &InMemory,
    approver: &str,
    expected: impl Into<Expected>,
    operation: Operation,
    second: u32,
) -> Result<Records, DecideError> {
    let argument =
        load_argument_with(Path::new(PROJECT), storage).expect("the project loads through it");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    review::check_store(&store, argument.view.format, storage).expect("the store reads");
    let reviewer = Reviewer {
        storage,
        approvals_dir: &store,
        approver,
        key_id: None,
        phase: &argument.manifest.phases.current,
        frontend: Frontend::ReviewArgs,
    };
    review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        expected,
        operation,
        instant(second),
    )
}

/// The v2 records an operation that must be taken writes.
fn taken(storage: &InMemory, approver: &str, operation: Operation, second: u32) -> Vec<Record> {
    let shown = format!("{operation:?}");
    match apply(storage, approver, None, operation, second) {
        Ok(Records::V2(written)) => written,
        other => panic!("{shown} writes v2 records, got {other:?}"),
    }
}

/// The rule that refuses `operation`, having checked that nothing was
/// written.
fn refused(storage: &InMemory, approver: &str, operation: Operation, second: u32) -> Refusal {
    let before = every_content(storage);
    let shown = format!("{operation:?}");
    let error = apply(storage, approver, None, operation, second)
        .expect_err(&format!("{shown} is refused"));
    assert_eq!(
        every_content(storage),
        before,
        "{shown}: a refusal writes nothing"
    );
    match error {
        DecideError::Refused(refusal) => refusal,
        other => panic!("{shown}: expected a rule to refuse, got {other}"),
    }
}

/// Every file `storage` holds, by path.
fn every_file(storage: &InMemory) -> Vec<PathBuf> {
    // Listed through a reader of its own, so that looking is not reading.
    let mut found = Vec::new();
    let mut directories = vec![PathBuf::from(PROJECT)];
    while let Some(directory) = directories.pop() {
        for entry in ReadText::list(storage, &directory).unwrap_or_default() {
            if entry.kind == EntryKind::Directory {
                directories.push(entry.path);
            } else {
                found.push(entry.path);
            }
        }
    }
    found.sort();
    found
}

/// Every file `storage` holds, with its text.
fn every_content(storage: &InMemory) -> Vec<(PathBuf, String)> {
    every_file(storage)
        .into_iter()
        .map(|path| {
            let text = String::from_utf8(storage.get(&path).expect("held")).expect("text");
            (path, text)
        })
        .collect()
}

/// The lines of the record file of `approver` in a project of format 2.
fn lines(storage: &InMemory, approver: &str) -> Vec<String> {
    let path = Path::new(PROJECT)
        .join("records")
        .join(format!("{approver}.jsonl"));
    storage.get(&path).map_or_else(Vec::new, |content| {
        String::from_utf8(content)
            .expect("text")
            .lines()
            .map(str::to_owned)
            .collect()
    })
}

/// The view stored under `hash` in a project of format 2.
fn stored_view(storage: &InMemory, hash: ViewHash) -> Option<StoredView> {
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().expect("a digest");
    let path = Path::new(PROJECT)
        .join("records")
        .join(VIEWS_DIR)
        .join(format!("{hex}.json"));
    storage
        .get(&path)
        .map(|content| serde_json::from_slice(&content).expect("a stored view"))
}

fn approve(target: &str) -> Operation {
    Operation::Approve {
        target: target.to_owned(),
        comment: None,
    }
}

fn hold(target: &str, comment: &str) -> Operation {
    Operation::Hold {
        target: target.to_owned(),
        comment: Some(comment.to_owned()),
    }
}

fn as_line(record: &Record) -> String {
    serde_json::to_string(record).expect("a record serializes")
}

#[test]
fn each_of_the_five_labels_is_recorded_through_the_function_that_applies_an_operation() {
    let storage = project(2, ARGUMENT);
    let view = argument(&storage).view;
    let hash_of = |id: &str| {
        LocalView::of_node(&view, view.node(id).expect("the node"), None)
            .expect("a local view")
            .view_hash()
    };

    // An accept: an approval of a node of the pro side.
    let accept = taken(&storage, "alice", approve("leaf"), 1).remove(0);
    assert_eq!(accept.label(), Label::Accept);
    assert_eq!(accept.side(), Side::Pro);
    assert_eq!(accept.target().to_string(), "fiat:leaf");
    assert_eq!(accept.view_hash(), hash_of("leaf"));
    assert_eq!(accept.re(), None);

    // A resolved: an approval of a node of the con side.
    let resolved = taken(&storage, "alice", approve("doubt"), 2).remove(0);
    assert_eq!(resolved.label(), Label::Resolved);
    assert_eq!(resolved.side(), Side::Con);
    assert_eq!(resolved.view_hash(), hash_of("doubt"));

    // A hold, which says why.
    let placed = taken(&storage, "bob", hold("answer", "it answers nothing"), 3).remove(0);
    assert_eq!(placed.label(), Label::Hold);
    assert_eq!(placed.comment(), Some("it answers nothing"));
    assert_eq!(placed.target().to_string(), "fiat:answer");

    // An abstain on a node.
    let abstained = taken(
        &storage,
        "carol",
        Operation::Abstain {
            target: "root".to_owned(),
            comment: None,
        },
        4,
    )
    .remove(0);
    assert_eq!(abstained.label(), Label::Abstain);
    assert_eq!(abstained.re(), None);
    assert_eq!(abstained.target().to_string(), "objective:root");

    // An abstain on a hold, which names the hold and carries its target.
    let on_the_hold = taken(
        &storage,
        "carol",
        Operation::AbstainOnHold {
            hold: placed.id(),
            comment: None,
        },
        5,
    )
    .remove(0);
    assert_eq!(on_the_hold.label(), Label::Abstain);
    assert_eq!(on_the_hold.re(), Some(placed.id()));
    assert_eq!(on_the_hold.target(), placed.target());
    assert_eq!(on_the_hold.view_hash(), placed.view_hash());

    // A release, which names the hold and says why.
    let release = taken(
        &storage,
        "dave",
        Operation::Release {
            hold: placed.id(),
            comment: Some("it does answer it".to_owned()),
        },
        6,
    )
    .remove(0);
    assert_eq!(release.label(), Label::Release);
    assert_eq!(release.re(), Some(placed.id()));
    assert_eq!(release.comment(), Some("it does answer it"));

    // Each is the record a decision given as arguments writes: that front
    // end, the approver as named, unsigned, in the approver's file as the
    // line the function answered with, and — for a judgement on a node —
    // beside the local view it names.
    for (approver, record) in [
        ("alice", &accept),
        ("alice", &resolved),
        ("bob", &placed),
        ("carol", &abstained),
        ("carol", &on_the_hold),
        ("dave", &release),
    ] {
        assert_eq!(record.frontend(), Frontend::ReviewArgs, "{record:?}");
        assert_eq!(record.approver(), approver);
        assert_eq!(record.phase(), "M1");
        assert_eq!(record.signature(), None);
        assert!(
            lines(&storage, approver).contains(&as_line(record)),
            "{record:?}"
        );
    }
    assert_eq!(lines(&storage, "alice").len(), 2);
    assert_eq!(lines(&storage, "carol").len(), 2);
    for record in [&accept, &resolved, &placed, &abstained] {
        let view = stored_view(&storage, record.view_hash()).expect("the view is stored");
        assert_eq!(view.view_hash().expect("it recomputes"), record.view_hash());
    }
}

#[test]
fn a_reattachment_is_applied_as_its_two_records() {
    // Arrange: a hold on a root that is then replaced: in force on no node.
    let before = project(
        2,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    let old = taken(&before, "bob", hold("root", "too strong"), 1).remove(0);
    let storage = project(
        2,
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    for (path, text) in every_content(&before) {
        if path.starts_with(Path::new(PROJECT).join("records")) {
            storage.put(path, text);
        }
    }

    // Act
    let written = taken(
        &storage,
        "carol",
        Operation::Reattach {
            hold: old.id(),
            to: "other".to_owned(),
            comment: None,
        },
        2,
    );

    // Assert: a hold on the chosen node and the release of the old one,
    // both in the file of whoever reattached, in that order.
    let [new, release] = written.as_slice() else {
        panic!("expected a hold and a release, got {written:?}");
    };
    assert_eq!(new.label(), Label::Hold);
    assert_eq!(new.target().to_string(), "objective:other");
    assert_eq!(release.label(), Label::Release);
    assert_eq!(release.re(), Some(old.id()));
    assert_eq!(lines(&storage, "carol"), [as_line(new), as_line(release)]);
}

#[test]
fn an_operation_the_rules_refuse_writes_nothing_and_returns_the_reason() {
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);

    // An approval of a node on hold.
    let refusal = refused(&storage, "alice", approve("leaf"), 2);
    assert_eq!(
        refusal.to_string(),
        "`leaf` is on hold, and an accept is not recorded on it until every hold on it is \
         released: by bob on fiat:leaf (not given at all)"
    );
    // A hold, and a release, that do not say why.
    let refusal = refused(
        &storage,
        "alice",
        Operation::Hold {
            target: "answer".to_owned(),
            comment: None,
        },
        3,
    );
    assert_eq!(
        refusal.to_string(),
        "a hold must say why: a comment is required"
    );
    let refusal = refused(
        &storage,
        "alice",
        Operation::Release {
            hold: placed.id(),
            comment: None,
        },
        4,
    );
    assert_eq!(
        refusal.to_string(),
        "a release must say why: a comment is required"
    );
    // A second record of an approver on a target, without a reason.
    let refusal = refused(
        &storage,
        "bob",
        Operation::Abstain {
            target: "leaf".to_owned(),
            comment: None,
        },
        5,
    );
    assert!(
        matches!(refusal, Refusal::CommentRequiredAgain { .. }),
        "{refusal:?}"
    );
    // A release of something that is no hold.
    let refusal = refused(
        &storage,
        "alice",
        Operation::Release {
            hold: placed.view_hash().to_string().parse().expect("a digest"),
            comment: Some("no such hold".to_owned()),
        },
        6,
    );
    assert!(matches!(refusal, Refusal::NoSuchHold { .. }), "{refusal:?}");

    // What is not a rule is not recorded either, and writes as little: a
    // node that is not there, and a view that is no longer the one shown.
    let before = every_content(&storage);
    let error =
        apply(&storage, "alice", None, approve("missing"), 7).expect_err("there is no such node");
    assert!(
        matches!(error, DecideError::UnknownTarget { .. }),
        "{error}"
    );
    let error = apply(
        &storage,
        "alice",
        Expected {
            view_hash: Some(placed.view_hash()),
            side: Some(Side::Pro),
        },
        approve("answer"),
        8,
    )
    .expect_err("the hash is that of another node");
    assert!(matches!(error, DecideError::Changed { .. }), "{error}");
    assert_eq!(every_content(&storage), before);
}

#[test]
fn a_record_that_lands_after_the_store_was_read_stops_the_operation() {
    // Arrange: the project and its store are read through the storage, as
    // a front end does before it applies an operation.
    let storage = project(2, ARGUMENT);
    let loaded =
        load_argument_with(Path::new(PROJECT), &storage).expect("the project loads through it");
    let store = records::store_dir(Path::new(PROJECT), loaded.view.format);
    review::check_store(&store, loaded.view.format, &storage).expect("the store reads");
    let reviewer = Reviewer {
        storage: &storage,
        approvals_dir: &store,
        approver: "alice",
        key_id: None,
        phase: "M1",
        frontend: Frontend::ReviewArgs,
    };

    // Act: another writer adds a file to the store, and then the operation
    // is applied.
    storage.put(store.join("note.txt"), "left by someone else\n");
    let error = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &loaded,
        None,
        approve("leaf"),
        instant(1),
    )
    .expect_err("the store is not the one that was read");

    // Assert
    assert!(
        matches!(error, DecideError::Store(StoreError::Changed { .. })),
        "{error}"
    );
    assert_eq!(lines(&storage, "alice"), [] as [String; 0]);
}

#[test]
fn in_a_project_of_format_1_an_approval_and_a_decline_are_applied_and_nothing_else() {
    let argument_1 = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";
    let storage = project(1, argument_1);
    let record_file = Path::new(PROJECT).join("approvals").join("alice.jsonl");
    let stored = |storage: &InMemory| {
        storage
            .get(&record_file)
            .map(|content| String::from_utf8(content).expect("text"))
            .unwrap_or_default()
    };

    // An approval, and a hold, which is a decline there.
    let Ok(Records::V1(approved)) = apply(&storage, "alice", None, approve("leaf"), 1) else {
        panic!("an approval writes one v1 record");
    };
    let Ok(Records::V1(declined)) = apply(&storage, "alice", None, hold("root", "too strong"), 2)
    else {
        panic!("a hold writes one v1 record");
    };
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].label(), LabelV1::Approve);
    assert_eq!(declined.len(), 1);
    assert_eq!(declined[0].label(), LabelV1::Decline);
    assert_eq!(declined[0].comment(), Some("too strong"));
    let lines: Vec<String> = [&approved[0], &declined[0]]
        .iter()
        .map(|record| serde_json::to_string(record).expect("JSON"))
        .collect();
    assert_eq!(stored(&storage), format!("{}\n{}\n", lines[0], lines[1]));

    // The same two, asked for as the decisions they are, are the same
    // records to the byte: one write path.
    let other = project(1, argument_1);
    let loaded = load_argument_with(Path::new(PROJECT), &other).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), loaded.view.format);
    let reviewer = Reviewer {
        storage: &other,
        approvals_dir: &store,
        approver: "alice",
        key_id: None,
        phase: "M1",
        frontend: Frontend::ReviewArgs,
    };
    for (target, decision, second) in [
        ("leaf", Decision::Approve { comment: None }, 1),
        (
            "root",
            Decision::Decline {
                comment: "too strong".to_owned(),
            },
            2,
        ),
    ] {
        review::decide(
            &reviewer,
            &loaded.view,
            &loaded.evidence,
            target,
            None,
            decision,
            instant(second),
        )
        .expect("the decision is recorded");
    }
    assert_eq!(stored(&other), stored(&storage));

    // Everything else is refused, and writes nothing: that format has an
    // approval and a decline, and no more.
    let digest: inka_core::record::v2::RecordId = approved[0]
        .view_hash()
        .to_string()
        .parse()
        .expect("a digest");
    for operation in [
        Operation::Abstain {
            target: "leaf".to_owned(),
            comment: None,
        },
        Operation::AbstainOnHold {
            hold: digest,
            comment: None,
        },
        Operation::Release {
            hold: digest,
            comment: Some("why".to_owned()),
        },
        Operation::Reattach {
            hold: digest,
            to: "leaf".to_owned(),
            comment: None,
        },
    ] {
        let refusal = refused(&storage, "alice", operation, 3);
        assert_eq!(refusal, Refusal::Format1);
    }
    let refusal = refused(
        &storage,
        "alice",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: None,
        },
        4,
    );
    assert!(
        matches!(refusal, Refusal::CommentRequired { .. }),
        "{refusal:?}"
    );
}

// --- Through the request a page sends ---------------------------------------

/// A storage of its own reading over what `storage` holds, as a server
/// makes one for each request.
fn reading_of(storage: &InMemory) -> InMemory {
    let copy = InMemory::new();
    for (path, text) in every_content(storage) {
        copy.put(path, text);
    }
    copy
}

/// Sends `decision` on `target` as the page of `approver` would, naming the
/// hash of the target as it reads now, and returns the answer with the
/// project as it is afterwards.
fn send(
    storage: &InMemory,
    approver: &str,
    target: Option<&str>,
    decision: DecisionData,
    second: u32,
) -> (DecisionResponse, InMemory) {
    let view = argument(storage).view;
    // The side the page showed the target on goes with the hash.
    let side = target
        .and_then(|id| view.node(id))
        .and_then(|node| node.side);
    let view_hash = target.map(|id| {
        LocalView::of_node(&view, view.node(id).expect("the node"), None)
            .expect("a local view")
            .view_hash()
            .to_string()
    });
    let reading = reading_of(storage);
    let response = wire::decide_with(
        &reading,
        Path::new(PROJECT),
        approver,
        None,
        DecisionRequest {
            target: target.map(str::to_owned),
            view_hash,
            side,
            decision,
        },
        instant(second),
    );
    (response, reading)
}

/// The records of `approver`, parsed.
fn records_of(storage: &InMemory, approver: &str) -> Vec<Record> {
    lines(storage, approver)
        .iter()
        .map(|line| Record::from_line(line).expect("a v2 record"))
        .collect()
}

#[test]
fn a_page_asks_for_every_operation_through_one_request_and_the_server_records_it() {
    let mut storage = project(2, ARGUMENT);
    let mut step = |approver: &str, target: Option<&str>, decision: DecisionData, second: u32| {
        let (response, after) = send(&storage, approver, target, decision, second);
        storage = after;
        (response, reading_of(&storage))
    };
    let approve = || DecisionData::Approve { comment: None };

    // An approval is an accept on the pro side and a resolved on the con
    // side; a decline is a hold.
    assert!(matches!(
        step("alice", Some("leaf"), approve(), 1).0,
        DecisionResponse::Recorded { .. }
    ));
    assert!(matches!(
        step("alice", Some("doubt"), approve(), 2).0,
        DecisionResponse::Recorded { .. }
    ));
    let (response, now) = step(
        "bob",
        Some("answer"),
        DecisionData::Decline {
            comment: "it answers nothing".to_owned(),
        },
        3,
    );
    assert!(matches!(response, DecisionResponse::Recorded { .. }));
    let placed = records_of(&now, "bob").remove(0);
    // An abstain on a node, and one on the hold; then the release.
    assert!(matches!(
        step(
            "carol",
            Some("root"),
            DecisionData::Abstain {
                comment: None,
                hold: None,
            },
            4,
        )
        .0,
        DecisionResponse::Recorded { .. }
    ));
    assert!(matches!(
        step(
            "carol",
            None,
            DecisionData::Abstain {
                comment: None,
                hold: Some(placed.id().to_string()),
            },
            5,
        )
        .0,
        DecisionResponse::Recorded { .. }
    ));
    let (response, now) = step(
        "dave",
        None,
        DecisionData::Release {
            hold: placed.id().to_string(),
            comment: "it does answer it".to_owned(),
        },
        6,
    );
    assert!(matches!(response, DecisionResponse::Recorded { .. }));

    // Assert: the five labels, each written by the server's front end.
    let labels = |approver: &str| -> Vec<Label> {
        records_of(&now, approver)
            .iter()
            .map(Record::label)
            .collect()
    };
    assert_eq!(labels("alice"), [Label::Accept, Label::Resolved]);
    assert_eq!(labels("bob"), [Label::Hold]);
    assert_eq!(labels("carol"), [Label::Abstain, Label::Abstain]);
    assert_eq!(labels("dave"), [Label::Release]);
    let carols = records_of(&now, "carol");
    assert_eq!(carols[0].re(), None);
    assert_eq!(carols[1].re(), Some(placed.id()));
    assert_eq!(records_of(&now, "dave")[0].re(), Some(placed.id()));
    for approver in ["alice", "bob", "carol", "dave"] {
        for record in records_of(&now, approver) {
            assert_eq!(record.frontend(), Frontend::Serve, "{record:?}");
        }
    }
}

#[test]
fn a_request_the_rules_or_the_request_itself_rule_out_is_refused_and_writes_nothing() {
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);
    let before = every_content(&storage);
    let refused_with = |target: Option<&str>, decision: DecisionData| {
        let (response, after) = send(&storage, "alice", target, decision, 2);
        assert_eq!(every_content(&after), before, "a refusal writes nothing");
        match response {
            DecisionResponse::Refused { message, .. } => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    };

    // A rule: an approval of a node on hold.
    let message = refused_with(Some("leaf"), DecisionData::Approve { comment: None });
    assert!(message.starts_with("`leaf` is on hold"), "{message}");
    // A decision on a node that names no node.
    let message = refused_with(None, DecisionData::Approve { comment: None });
    assert_eq!(
        message,
        "a decision on a node names the node and the view hash that was shown"
    );
    // A hold named by what is no identifier, and by the identifier of none.
    let message = refused_with(
        None,
        DecisionData::Release {
            hold: "the one on leaf".to_owned(),
            comment: "why".to_owned(),
        },
    );
    assert_eq!(
        message,
        "`the one on leaf` is not the identifier of a record"
    );
    let message = refused_with(
        None,
        DecisionData::Release {
            hold: placed.view_hash().to_string(),
            comment: "why".to_owned(),
        },
    );
    assert!(
        message.starts_with("no hold has the identifier"),
        "{message}"
    );
    // A reattachment of a hold that does not fail the overall result.
    let message = refused_with(
        Some("root"),
        DecisionData::Reattach {
            hold: placed.id().to_string(),
            comment: None,
        },
    );
    assert!(
        message.contains("only a hold that fails the overall result"),
        "{message}"
    );

    // A hash that is no longer the target's is answered as a change.
    let reading = reading_of(&storage);
    let response = wire::decide_with(
        &reading,
        Path::new(PROJECT),
        "alice",
        None,
        DecisionRequest {
            target: Some("answer".to_owned()),
            view_hash: Some(placed.view_hash().to_string()),
            side: Some(Side::Pro),
            decision: DecisionData::Approve { comment: None },
        },
        instant(7),
    );
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(every_content(&reading), before);
}

#[test]
fn a_reattachment_asked_for_by_a_page_names_the_destination_as_its_target() {
    let before = project(
        2,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    let old = taken(&before, "bob", hold("root", "too strong"), 1).remove(0);
    let storage = project(
        2,
        "objective other {\n    ```\n    another claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    for (path, text) in every_content(&before) {
        if path.starts_with(Path::new(PROJECT).join("records")) {
            storage.put(path, text);
        }
    }

    let (response, after) = send(
        &storage,
        "carol",
        Some("other"),
        DecisionData::Reattach {
            hold: old.id().to_string(),
            comment: None,
        },
        2,
    );

    let written = records_of(&after, "carol");
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].target().to_string(), "objective:other");
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(old.id()));
    // The answer names the records it wrote, in the order they were written:
    // a page can tell the hold it placed from those that were there.
    assert_eq!(
        response,
        DecisionResponse::Recorded {
            defeaters: None,
            records: Some(
                written
                    .iter()
                    .map(|record| record.id().to_string())
                    .collect()
            ),
        }
    );
}

// --- What a page is given -----------------------------------------------------

/// The page of the project `storage` holds for `reviewer`, as it is sent.
fn page(storage: &InMemory, reviewer: &str) -> serde_json::Value {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let page = review::page(&argument, &store, &reading, Some(reviewer)).expect("the page reads");
    serde_json::to_value(&page.snapshot).expect("a page serializes")
}

fn node<'p>(page: &'p serde_json::Value, id: &str) -> &'p serde_json::Value {
    page["nodes"]
        .as_array()
        .expect("the page lists its nodes")
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"))
}

#[test]
fn a_page_of_format_2_gives_each_node_its_side_and_the_holds_in_force_on_it() {
    // Arrange: an argument with a node no objective reaches, and a hold on
    // the leaf.
    let storage = project(
        2,
        &format!("{ARGUMENT}\nfiat orphan {{\n    ```\n    reached by nothing\n    ```\n}}\n"),
    );
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);
    let source = Path::new(PROJECT).join("argument").join("a.inka");

    // Act
    let sent = page(&storage, "carol");

    // Assert: the side of each node, `null` for the one on neither.
    for (id, side) in [
        ("root", serde_json::json!("pro")),
        ("leaf", serde_json::json!("pro")),
        ("doubt", serde_json::json!("con")),
        ("answer", serde_json::json!("pro")),
        ("orphan", serde_json::Value::Null),
    ] {
        let node = node(&sent, id);
        assert!(
            node.as_object().expect("an object").contains_key("side"),
            "{id}"
        );
        assert_eq!(node["side"], side, "{id}");
    }
    // The hold on the leaf: who, why, what it was placed on, and the local
    // view as it was — the one stored beside the record.
    let view = stored_view(&storage, placed.view_hash()).expect("the view is stored");
    assert_eq!(
        node(&sent, "leaf")["holds"],
        serde_json::json!([{
            "id": placed.id().to_string(),
            "approver": "bob",
            "comment": "not given at all",
            "target": "fiat:leaf",
            "text": serde_json::to_value(&view).expect("JSON"),
            "abstained": false,
            "tags": [],
            "without_target": false,
            "same_as_now": true,
        }])
    );
    assert_eq!(view.description, "taken as given");
    assert_eq!(node(&sent, "root")["holds"], serde_json::json!([]));

    // Act: the leaf is reworded. The hold stays, with the text it was
    // placed on.
    storage.put(
        &source,
        format!(
            "{}\nfiat orphan {{\n    ```\n    reached by nothing\n    ```\n}}\n",
            ARGUMENT.replace("taken as given", "taken as given, more or less")
        ),
    );
    let sent = page(&storage, "carol");
    assert_eq!(
        node(&sent, "leaf")["holds"][0]["text"]["description"],
        "taken as given"
    );
    assert_eq!(node(&sent, "leaf")["holds"][0]["same_as_now"], false);

    // Act: the leaf is removed. On the node the hold moved to, it names
    // where it was placed.
    storage.put(
        &source,
        ARGUMENT
            .replace("supporters: leaf", "supporters: kept")
            .replace(
                "fiat leaf {\n    ```\n    taken as given\n    ```\n}",
                "fiat kept {\n    ```\n    something else\n    ```\n}",
            ),
    );
    let sent = page(&storage, "carol");
    assert_eq!(node(&sent, "root")["holds"][0]["target"], "fiat:leaf");
    assert_eq!(node(&sent, "root")["holds"][0]["approver"], "bob");

    // Act: the stored view is taken away.
    let spelled = placed.view_hash().to_string();
    let hex = spelled.rsplit(':').next().expect("a digest");
    storage.remove(
        &Path::new(PROJECT)
            .join("records")
            .join(VIEWS_DIR)
            .join(format!("{hex}.json")),
    );

    // Assert: the hold is still given, with no text.
    let sent = page(&storage, "carol");
    let held = &node(&sent, "root")["holds"][0];
    assert_eq!(held["id"], placed.id().to_string());
    assert_eq!(held["text"], serde_json::Value::Null);

    // Once released, it is on no node: the page of the project the release
    // was written to carries it nowhere.
    let released = reading_of(&storage);
    taken(
        &released,
        "dave",
        Operation::Release {
            hold: placed.id(),
            comment: Some("it is given".to_owned()),
        },
        2,
    );
    let sent = page(&released, "carol");
    for shown in sent["nodes"].as_array().expect("the page lists its nodes") {
        assert_eq!(shown["holds"], serde_json::json!([]), "{}", shown["id"]);
    }
    // Nor is it among the holds that fail the overall result: the page
    // has none, and leaves the key out.
    assert_eq!(sent.get("failing_holds"), None);
}

#[test]
fn a_page_gives_each_node_that_takes_a_record_its_situation() {
    // Arrange
    let storage = project(
        2,
        &format!("{ARGUMENT}\nfiat orphan {{\n    ```\n    reached by nothing\n    ```\n}}\n"),
    );

    // Act
    let sent = page(&storage, "carol");
    // The phases a defeater written from the page may name: the one phase
    // the project has, which it is in.
    assert_eq!(
        sent["deadlines"],
        serde_json::json!({"offered": ["M1"], "passed": [], "unnamable": []})
    );

    // Assert: a node of the con side that lists something takes a resolved;
    // one on neither side takes nothing.
    for (id, situation) in [
        ("root", Some("pro")),
        ("leaf", Some("pro")),
        ("doubt", Some("con_with_shape")),
        ("answer", Some("pro")),
        ("orphan", None),
    ] {
        assert_eq!(
            node(&sent, id).get("situation"),
            situation.map(serde_json::Value::from).as_ref(),
            "{id}"
        );
    }
}

#[test]
fn a_page_says_which_judgements_a_node_takes_and_which_defeaters_are_not_registered() {
    // Arrange: a counterclaim that lists nothing, and a bind of the con
    // side whose evidence is not there; no hold registers either.
    let storage = project(
        2,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    \
         defeaters: doubt, tested\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n\n\
         bind tested {\n    ```\n    the claim fails a test\n    ```\n    test: \"t::fails\"\n}\n",
    );

    // Act
    let sent = page(&storage, "carol");

    // Assert: a counterclaim with no shape to agree to takes no resolved;
    // a bind whose evidence is not there takes no resolved either, and is
    // dismissed instead.
    assert_eq!(node(&sent, "root")["situation"], "pro");
    assert_eq!(node(&sent, "doubt")["situation"], "con_without_shape");
    assert_eq!(node(&sent, "tested")["situation"], "con_without_evidence");
    // Both counterclaims wait to be registered: the bind is hashed with its
    // reference, and takes a hold.
    assert_eq!(sent["unregistered"], serde_json::json!(["doubt", "tested"]));

    // Act: a session registers it.
    taken(&storage, "carol", Operation::Register, 1);

    // Assert: the page leaves the key out.
    let sent = page(&storage, "carol");
    assert_eq!(sent.get("unregistered"), None, "{sent}");
}

#[test]
fn a_page_of_format_1_has_neither_sides_nor_holds() {
    let storage = project(
        1,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    assert!(matches!(
        apply(&storage, "alice", None, hold("leaf", "not given"), 1),
        Ok(Records::V1(_))
    ));

    let sent = page(&storage, "bob");

    // The keys are not there at all: the page is spelled as it was before
    // a project could have sides and holds.
    for id in ["root", "leaf"] {
        let node = node(&sent, id).as_object().expect("an object");
        assert!(!node.contains_key("side"), "{id}");
        assert!(!node.contains_key("holds"), "{id}");
        assert!(!node.contains_key("situation"), "{id}");
    }
    let text = sent.to_string();
    for key in ["side", "holds", "situation", "unregistered", "deadlines"] {
        assert!(!text.contains(&format!("\"{key}\"")), "{text}");
    }
}

// --- Findings of the review of the page and the request ------------------------

/// Where the view `hash` names is stored in the project.
fn view_path(hash: ViewHash) -> PathBuf {
    let spelled = hash.to_string();
    let hex = spelled.rsplit(':').next().expect("a digest");
    Path::new(PROJECT)
        .join("records")
        .join(VIEWS_DIR)
        .join(format!("{hex}.json"))
}

#[test]
fn a_request_about_a_hold_that_names_a_node_or_a_hash_is_refused_before_anything_is_read() {
    // Arrange: a hold on the leaf, and the hash the leaf has.
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);
    let before = every_content(&storage);
    let hash = placed.view_hash().to_string();
    let release = || DecisionData::Release {
        hold: placed.id().to_string(),
        comment: "it is given".to_owned(),
    };
    let abstain = || DecisionData::Abstain {
        comment: None,
        hold: Some(placed.id().to_string()),
    };
    let answer = |storage: &InMemory,
                  target: Option<&str>,
                  view_hash: Option<&str>,
                  decision: DecisionData| {
        wire::decide_with(
            storage,
            Path::new(PROJECT),
            "carol",
            None,
            DecisionRequest {
                target: target.map(str::to_owned),
                view_hash: view_hash.map(str::to_owned),
                side: None,
                decision,
            },
            instant(2),
        )
    };
    let stray = |field: &str| DecisionResponse::Refused {
        comment_required: None,
        message: format!("a decision about a hold names no node: `{field}` does not belong in it"),
    };

    // Act & Assert: a node, a hash that is one, and a hash that is none are
    // each refused, with the field that does not belong; nothing is written.
    let decisions: [&dyn Fn() -> DecisionData; 2] = [&release, &abstain];
    for decision in decisions {
        let reading = reading_of(&storage);
        assert_eq!(
            answer(&reading, Some("leaf"), Some(&hash), decision()),
            stray("target")
        );
        assert_eq!(
            answer(&reading, Some("leaf"), None, decision()),
            stray("target")
        );
        assert_eq!(
            answer(&reading, None, Some("not-a-hash"), decision()),
            stray("view_hash")
        );
        assert_eq!(every_content(&reading), before);
        // It is refused for what it says, before any project is read: where
        // there is none, the answer is the same.
        assert_eq!(
            answer(&InMemory::new(), Some("leaf"), None, decision()),
            stray("target")
        );
    }

    // Without them, the request is taken as before.
    let reading = reading_of(&storage);
    assert!(matches!(
        answer(&reading, None, None, abstain()),
        DecisionResponse::Recorded { .. }
    ));
    let reading = reading_of(&reading);
    assert!(matches!(
        answer(&reading, None, None, release()),
        DecisionResponse::Recorded { .. }
    ));
}

/// A reader over `inner` that cannot read the file at `path`.
struct Unreadable<'a> {
    inner: &'a InMemory,
    path: PathBuf,
}

impl ReadText for Unreadable<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        if path == self.path {
            Err(std::io::Error::other("the disk does not answer"))
        } else {
            ReadText::read(self.inner, path)
        }
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        ReadText::list(self.inner, dir)
    }
}

#[test]
fn a_hold_whose_stored_view_cannot_be_used_is_kept_on_the_page_with_no_text() {
    // Arrange: bob holds the leaf, and alice has accepted the answer, so
    // another view is in the store.
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);
    let other = taken(&storage, "alice", approve("answer"), 2).remove(0);
    let path = view_path(placed.view_hash());
    let stored = storage.get(&path).expect("the view of the hold is stored");
    let held = |sent: &serde_json::Value| node(sent, "leaf")["holds"][0].clone();
    assert_eq!(
        held(&page(&storage, "carol"))["text"]["description"],
        "taken as given"
    );

    // Act & Assert: a valid view of other content, stored under the hash of
    // the hold's: it is not the text the hold was placed on, and is not
    // given as if it were. The hold stays.
    storage.put(
        &path,
        storage
            .get(&view_path(other.view_hash()))
            .expect("the other view is stored"),
    );
    let sent = held(&page(&storage, "carol"));
    assert_eq!(sent["id"], placed.id().to_string());
    assert_eq!(sent["approver"], "bob");
    assert_eq!(sent["text"], serde_json::Value::Null);

    // A file that is no stored view.
    storage.put(&path, "{ this is not JSON");
    let sent = held(&page(&storage, "carol"));
    assert_eq!(sent["id"], placed.id().to_string());
    assert_eq!(sent["text"], serde_json::Value::Null);

    // A file that is there and cannot be read.
    storage.put(&path, stored);
    let reading = reading_of(&storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let unreadable = Unreadable {
        inner: &reading,
        path: path.clone(),
    };
    let sent = serde_json::to_value(
        &review::page(&argument, &store, &unreadable, Some("carol"))
            .expect("the page reads")
            .snapshot,
    )
    .expect("a page serializes");
    let sent = held(&sent);
    assert_eq!(sent["id"], placed.id().to_string());
    assert_eq!(sent["text"], serde_json::Value::Null);
    // Read as it is, the text is there again.
    assert_eq!(
        held(&page(&storage, "carol"))["text"]["description"],
        "taken as given"
    );
}

// --- A hold for each place its text stands ------------------------------------------

/// Two objectives, `p` resting on `first` and `q` on `second`, which say the
/// same thing, and `r` resting on `alone`.
const TWINS: &str = "objective p {\n    ```\n    the first claim\n    ```\n    supporters: first\n}\n\n\
     objective q {\n    ```\n    the second claim\n    ```\n    supporters: second\n}\n\n\
     objective r {\n    ```\n    the third claim\n    ```\n    supporters: alone\n}\n\n\
     fiat first {\n    ```\n    taken as given\n    ```\n}\n\n\
     fiat second {\n    ```\n    taken as given\n    ```\n}\n\n\
     fiat alone {\n    ```\n    given on its own\n    ```\n}\n";

/// The identifiers of the holds the page gives on the node `id`.
fn holds_on(storage: &InMemory, id: &str) -> Vec<String> {
    node(&page(storage, "carol"), id)["holds"]
        .as_array()
        .expect("a node of format 2 lists its holds")
        .iter()
        .map(|hold| hold["id"].as_str().expect("an identifier").to_owned())
        .collect()
}

#[test]
fn a_hold_is_recorded_for_each_place_its_text_stands_so_that_no_parent_can_drop_it_unseen() {
    // Arrange: `first` and `second` have one kind and view hash, under two
    // parents.
    let storage = project(2, TWINS);

    // Act: bob holds `first`.
    let written = taken(&storage, "bob", hold("first", "not given"), 1);

    // Assert: a hold for each of the two, in one write: each addressed to
    // its node with the ancestry of that node, and otherwise the same.
    let targets: Vec<String> = written
        .iter()
        .map(|record| record.target().to_string())
        .collect();
    assert_eq!(targets, ["fiat:first", "fiat:second"]);
    assert_eq!(
        written[0].ancestors(),
        [["p".to_owned(), "first".to_owned()]]
    );
    assert_eq!(
        written[1].ancestors(),
        [["q".to_owned(), "second".to_owned()]]
    );
    for record in &written {
        assert_eq!(record.label(), Label::Hold);
        assert_eq!(record.approver(), "bob");
        assert_eq!(record.comment(), Some("not given"));
        assert_eq!(record.view_hash(), written[0].view_hash());
        assert_eq!(record.timestamp(), written[0].timestamp());
    }
    assert_eq!(lines(&storage, "bob").len(), 2);
    // Both are in force on both nodes, by their text.
    assert_eq!(holds_on(&storage, "first").len(), 2);
    assert_eq!(holds_on(&storage, "second").len(), 2);

    // Act: `q` is given another ground, and `second` is taken out.
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        TWINS
            .replace("    supporters: second\n", "    supporters: alone\n")
            .replace(
                "fiat second {\n    ```\n    taken as given\n    ```\n}\n\n",
                "",
            ),
    );

    // Assert: the hold addressed to `second` lands on `q`, which lost it;
    // `p`, which lost nothing, carries none.
    assert_eq!(holds_on(&storage, "q"), [written[1].id().to_string()]);
    assert_eq!(holds_on(&storage, "p"), Vec::<String>::new());
    assert_eq!(holds_on(&storage, "first").len(), 2);
}

#[test]
fn a_hold_on_a_node_whose_text_stands_nowhere_else_is_the_one_record_it_always_was() {
    // Arrange & Act
    let storage = project(2, TWINS);
    let written = taken(&storage, "bob", hold("alone", "not given"), 1);

    // Assert: one record, addressed to the node, with its ancestry.
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].target().to_string(), "fiat:alone");
    assert_eq!(
        written[0].ancestors(),
        [["r".to_owned(), "alone".to_owned()]]
    );
    assert_eq!(lines(&storage, "bob"), [as_line(&written[0])]);

    // A twin under the same parent is a place the hold already names: the
    // parent lists the text while either stays.
    let together = project(
        2,
        &TWINS
            .replace(
                "    supporters: first\n",
                "    supporters:\n        first,\n        second\n",
            )
            .replace("    supporters: second\n", "    supporters: alone\n"),
    );
    let written = taken(&together, "bob", hold("first", "not given"), 1);
    assert_eq!(written.len(), 1, "{written:?}");
}

/// A hold of bob on a root that is no longer there, carried into `storage`:
/// in force on no node, and so one that can be reattached.
fn lost_hold(storage: &InMemory) -> Record {
    let before = project(
        2,
        "objective gone {\n    ```\n    a claim that was\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    let old = taken(&before, "bob", hold("gone", "too strong"), 1).remove(0);
    for (path, text) in every_content(&before) {
        if path.starts_with(Path::new(PROJECT).join("records")) {
            storage.put(path, text);
        }
    }
    old
}

#[test]
fn a_reattached_hold_is_recorded_for_each_place_the_text_of_its_destination_stands() {
    // Arrange: a hold with no node, and a destination whose text also
    // stands under another parent.
    let storage = project(2, TWINS);
    let old = lost_hold(&storage);

    // Act: it is reattached to `first`.
    let written = taken(
        &storage,
        "carol",
        Operation::Reattach {
            hold: old.id(),
            to: "first".to_owned(),
            comment: None,
        },
        2,
    );

    // Assert: a new hold for each of the two places, then the release of
    // the old one, in one write.
    let said: Vec<(Label, String)> = written
        .iter()
        .map(|record| (record.label(), record.target().to_string()))
        .collect();
    assert_eq!(
        said,
        [
            (Label::Hold, "fiat:first".to_owned()),
            (Label::Hold, "fiat:second".to_owned()),
            (Label::Release, "objective:gone".to_owned()),
        ]
    );
    assert_eq!(written[0].comment(), written[1].comment());
    assert_eq!(written[2].re(), Some(old.id()));

    // Act: `q` is given another ground, and `second` is taken out.
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        TWINS
            .replace("    supporters: second\n", "    supporters: alone\n")
            .replace(
                "fiat second {\n    ```\n    taken as given\n    ```\n}\n\n",
                "",
            ),
    );

    // Assert: the hold addressed to `second` lands on `q`.
    assert_eq!(holds_on(&storage, "q"), [written[1].id().to_string()]);
}

#[test]
fn a_reattachment_to_a_node_that_changed_side_since_it_was_shown_is_answered_as_changed() {
    // Arrange: a hold of the pro side with no node. The destination was
    // shown on the pro side, and is now listed as a defeater.
    let hash = hash_of(&project(2, AS_SUPPORTER), "leaf");
    let storage = project(2, AS_DEFEATER);
    let old = lost_hold(&storage);
    let before = every_content(&storage);
    let reattach = || Operation::Reattach {
        hold: old.id(),
        to: "leaf".to_owned(),
        comment: None,
    };
    let shown_on = |side: Side| Expected {
        view_hash: Some(hash),
        side: Some(side),
    };

    // Act & Assert: as it was shown, the node is not what it is: that is
    // said, and not that it is on the other side than the hold.
    let reading = reading_of(&storage);
    let error = apply(&reading, "carol", shown_on(Side::Pro), reattach(), 2)
        .expect_err("the destination changed side");
    assert!(
        matches!(
            &error,
            DecideError::SideChanged { id, shown: Side::Pro, current: Some(Side::Con) }
                if id == "leaf"
        ),
        "{error}"
    );
    assert_eq!(every_content(&reading), before);

    // Shown as it is, on the con side, it is refused as a node of the
    // other side than the hold; so it is with nothing shown.
    for expected in [shown_on(Side::Con), Expected::default()] {
        let reading = reading_of(&storage);
        let error = apply(&reading, "carol", expected, reattach(), 2)
            .expect_err("the hold is of the pro side");
        assert!(
            matches!(&error, DecideError::Refused(Refusal::OtherSide { .. })),
            "{error}"
        );
        assert_eq!(every_content(&reading), before);
    }

    // Shown on the side it is on, with a hash that is not its hash any
    // more: the text is not what was shown, and that is said before the
    // side of the hold is looked at.
    let stale = hash_of(&storage, "base");
    assert_ne!(stale, hash);
    let reading = reading_of(&storage);
    let error = apply(
        &reading,
        "carol",
        Expected {
            view_hash: Some(stale),
            side: Some(Side::Con),
        },
        reattach(),
        2,
    )
    .expect_err("the destination does not read as it was shown");
    assert!(
        matches!(
            &error,
            DecideError::Changed { id, expected, current }
                if id == "leaf" && *expected == stale && *current == hash
        ),
        "{error}"
    );
    assert_eq!(every_content(&reading), before);
}

// --- The side that was shown ---------------------------------------------------

/// `leaf` listed by the root as a supporter, which puts it on the pro side.
const AS_SUPPORTER: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters:\n        base,\n        leaf\n}\n\n\
     fiat base {\n    ```\n    the base\n    ```\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

/// The same blocks with `leaf` listed as a defeater: its text, and so its
/// view hash, is what it was, and it is on the con side.
const AS_DEFEATER: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: base\n    defeaters: leaf\n}\n\n\
     fiat base {\n    ```\n    the base\n    ```\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n";

/// The hash of the local view of the node `id` in the project `storage`
/// holds.
fn hash_of(storage: &InMemory, id: &str) -> ViewHash {
    let view = argument(storage).view;
    LocalView::of_node(&view, view.node(id).expect("the node"), None)
        .expect("a local view")
        .view_hash()
}

#[test]
fn an_approval_is_not_recorded_on_a_node_that_changed_sides_under_the_hash_that_was_shown() {
    // Arrange: the leaf is shown on the pro side; then it is listed as a
    // defeater instead. Its own text is untouched, and so is its hash.
    let shown = project(2, AS_SUPPORTER);
    let hash = hash_of(&shown, "leaf");
    let storage = project(2, AS_DEFEATER);
    assert_eq!(hash_of(&storage, "leaf"), hash);
    let before = every_content(&storage);
    let on = |side: Option<Side>| Expected {
        view_hash: Some(hash),
        side,
    };
    let try_with = |storage: &InMemory, expected: Expected| {
        let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
        let store = records::store_dir(Path::new(PROJECT), argument.view.format);
        let reviewer = Reviewer {
            storage,
            approvals_dir: &store,
            approver: "alice",
            key_id: None,
            phase: &argument.manifest.phases.current,
            frontend: Frontend::Serve,
        };
        review::apply(
            &reviewer,
            Path::new(PROJECT),
            &argument,
            expected,
            approve("leaf"),
            instant(1),
        )
    };

    // Act: the accept that was chosen on the pro side.
    let reading = reading_of(&storage);
    let error = try_with(&reading, on(Some(Side::Pro)))
        .expect_err("the node is not on the side it was shown on");

    // Assert: it is answered as a node that changed, and nothing is
    // written; it is not recorded as the resolved the node would take now.
    assert!(
        matches!(
            &error,
            DecideError::SideChanged { id, shown: Side::Pro, current: Some(Side::Con) }
                if id == "leaf"
        ),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        "`leaf` has changed since it was shown: it was on the pro side and is now on the con side"
    );
    // What the operation was given holds what the project held.
    assert_eq!(every_content(&reading), before);

    // A hash with no side is half of what was shown: it is refused, and
    // nothing is written, whatever side the node is on.
    for storage in [&storage, &shown] {
        let reading = reading_of(storage);
        let error = try_with(&reading, on(None)).expect_err("the side is not stated");
        assert!(
            matches!(
                &error,
                DecideError::Refused(Refusal::SideMissing { id }) if id == "leaf"
            ),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            "the side `leaf` was shown on is missing: in a project of format 2 a decision on a \
             node states the side with the view hash that was shown"
        );
        assert_eq!(every_content(&reading), every_content(storage));
    }

    // A side with no hash is the other half alone: it is refused too, and
    // nothing is written — also when the side is the one the node is on,
    // where the side would be found right and the text left unchecked.
    for (storage, side) in [
        (&storage, Side::Con),
        (&storage, Side::Pro),
        (&shown, Side::Pro),
    ] {
        let reading = reading_of(storage);
        let alone = Expected {
            view_hash: None,
            side: Some(side),
        };
        let error = try_with(&reading, alone).expect_err("the hash is not stated");
        assert!(
            matches!(
                &error,
                DecideError::Refused(Refusal::HashMissing { id }) if id == "leaf"
            ),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            "the view hash `leaf` was shown with is missing: in a project of format 2 a decision \
             on a node states the view hash with the side that was shown"
        );
        assert_eq!(every_content(&reading), every_content(storage));
    }

    // The side it is on now is taken; and an operation chosen on nothing
    // that was shown — given whole on the command line — names neither.
    let reading = reading_of(&storage);
    let written = try_with(&reading, on(Some(Side::Con))).expect("the node is as shown");
    assert!(matches!(written, Records::V2(records) if records[0].label() == Label::Resolved));
    let written = try_with(&reading_of(&shown), Expected::default()).expect("nothing was shown");
    assert!(matches!(written, Records::V2(records) if records[0].label() == Label::Accept));
}

#[test]
fn a_request_that_states_a_side_and_no_view_hash_is_refused_and_writes_nothing() {
    // Arrange: a node on the con side, and a request that names it with
    // the side it is on and no hash.
    let storage = project(2, AS_DEFEATER);
    let before = every_content(&storage);
    let reading = reading_of(&storage);
    let request = r#"{"target":"leaf","view_hash":null,"side":"con","decision":{"label":"approve","comment":null}}"#;

    // Act
    let answer = wire::decide_with(
        &reading,
        Path::new(PROJECT),
        "alice",
        None,
        serde_json::from_str(request).expect("a request"),
        instant(1),
    );

    // Assert: the side would be found right, and the text was not
    // identified: nothing is recorded on it.
    assert_eq!(
        answer,
        DecisionResponse::Refused {
            comment_required: None,
            message: "a decision on a node names the node and the view hash that was shown"
                .to_owned()
        }
    );
    assert_eq!(every_content(&reading), before);
}

#[test]
fn a_request_states_the_side_that_was_shown_and_a_changed_side_is_answered_as_changed() {
    // Arrange: as above; the page showed the leaf on the pro side.
    let hash = hash_of(&project(2, AS_SUPPORTER), "leaf").to_string();
    let storage = project(2, AS_DEFEATER);
    let before = every_content(&storage);
    let answer = |storage: &InMemory, request: &str| {
        wire::decide_with(
            storage,
            Path::new(PROJECT),
            "alice",
            None,
            serde_json::from_str(request).expect("a request"),
            instant(1),
        )
    };
    let approval = |side: &str| {
        format!(
            r#"{{"target":"leaf","view_hash":"{hash}"{side},"decision":{{"label":"approve","comment":null}}}}"#
        )
    };

    // Act & Assert: the side shown is not the node's any more.
    let reading = reading_of(&storage);
    assert_eq!(
        answer(&reading, &approval(r#","side":"pro""#)),
        DecisionResponse::Changed
    );
    assert_eq!(every_content(&reading), before);

    // A request about a hold states no side.
    let reading = reading_of(&storage);
    let placed = taken(&reading, "bob", hold("base", "not the base"), 2).remove(0);
    let release = format!(
        r#"{{"target":null,"view_hash":null,"side":"pro","decision":{{"label":"release","hold":"{}","comment":"why"}}}}"#,
        placed.id()
    );
    assert_eq!(
        answer(&reading_of(&reading), &release),
        DecisionResponse::Refused {
            comment_required: None,
            message: "a decision about a hold names no node: `side` does not belong in it"
                .to_owned()
        }
    );

    // A request on a node that states no side — the key left out, or
    // `null` — is refused in a project of format 2, with what is missing,
    // and writes nothing.
    for side in ["", r#","side":null"#] {
        let reading = reading_of(&storage);
        assert_eq!(
            answer(&reading, &approval(side)),
            DecisionResponse::Refused {
                comment_required: None,
                message: "the side `leaf` was shown on is missing: in a project of format 2 a \
                          decision on a node states the side with the view hash that was shown"
                    .to_owned()
            },
            "{side}"
        );
        assert_eq!(every_content(&reading), before);
    }
    // So are a decline and an abstain on a node.
    for decision in [
        r#"{"label":"decline","comment":"why"}"#,
        r#"{"label":"abstain","comment":null}"#,
    ] {
        let request = format!(r#"{{"target":"leaf","view_hash":"{hash}","decision":{decision}}}"#);
        let reading = reading_of(&storage);
        assert!(
            matches!(
                answer(&reading, &request),
                DecisionResponse::Refused { message, .. } if message.contains("is missing")
            ),
            "{decision}"
        );
        assert_eq!(every_content(&reading), before);
    }
    // With the side the target is on now, it is recorded.
    assert!(matches!(
        answer(&reading_of(&storage), &approval(r#","side":"con""#)),
        DecisionResponse::Recorded { .. }
    ));
    let old = project(
        1,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    let hash = hash_of(&old, "leaf");
    let request = format!(
        r#"{{"target":"leaf","view_hash":"{hash}","decision":{{"label":"approve","comment":null}}}}"#
    );
    assert!(matches!(
        answer(&reading_of(&old), &request),
        DecisionResponse::Recorded { .. }
    ));
    // A project of format 1 has no sides: a request that states one there
    // is refused, and writes nothing.
    let with_a_side = request.replace(r#","decision""#, r#","side":"pro","decision""#);
    let reading = reading_of(&old);
    assert_eq!(
        answer(&reading, &with_a_side),
        DecisionResponse::Refused {
            comment_required: None,
            message: "a project of format 1 has no sides: `side` does not belong in a decision \
                      on it"
                .to_owned()
        }
    );
    assert_eq!(every_content(&reading), every_content(&old));
}

#[test]
fn an_accept_after_a_release_on_the_same_text_is_refused_for_want_of_a_reason_and_says_so() {
    // Arrange: bob holds the leaf as it reads; carol releases the hold,
    // which is a record of hers on the leaf as it reads.
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "not given at all"), 1).remove(0);
    let (released, storage) = send(
        &storage,
        "carol",
        None,
        DecisionData::Release {
            hold: placed.id().to_string(),
            comment: "it is given".to_owned(),
        },
        2,
    );
    assert!(matches!(released, DecisionResponse::Recorded { .. }));

    // Act
    let (refused, storage) = send(
        &storage,
        "carol",
        Some("leaf"),
        DecisionData::Approve { comment: None },
        3,
    );
    let (accepted, _) = send(
        &storage,
        "carol",
        Some("leaf"),
        DecisionData::Approve {
            comment: Some("checked".to_owned()),
        },
        4,
    );

    // Assert: the refusal says that a reason is all it wants, and the same
    // decision with one is recorded.
    assert!(
        matches!(
            &refused,
            DecisionResponse::Refused { message, comment_required: Some(true) }
                if message.contains("a further record must say why")
        ),
        "{refused:?}"
    );
    assert!(
        matches!(accepted, DecisionResponse::Recorded { .. }),
        "{accepted:?}"
    );
}

// --- A defeater written from a page --------------------------------------------

/// A Raise asked for by a page, or written from the hold `from_hold`.
fn raise_asked(from_hold: Option<String>) -> DecisionData {
    DecisionData::Raise {
        id: "overreach".to_owned(),
        description: "The claim goes beyond its ground.".to_owned(),
        until: None,
        from_hold,
    }
}

/// The argument file of the project `storage` holds.
fn source_of(storage: &InMemory) -> String {
    String::from_utf8(
        storage
            .read(&Path::new(PROJECT).join("argument").join("a.inka"))
            .expect("the source reads"),
    )
    .expect("UTF-8")
}

/// A record as a line, but for the front end it was made in.
fn without_frontend(record: &Record) -> serde_json::Value {
    let mut line = serde_json::to_value(record).expect("a record serializes");
    line.as_object_mut().expect("an object").remove("frontend");
    line
}

#[test]
fn a_defeater_raised_from_a_page_is_written_as_inka_review_writes_it() {
    // Arrange: the same project twice.
    let from_page = project(2, ARGUMENT);
    let from_terminal = project(2, ARGUMENT);

    // Act: carol raises a defeater on the leaf from a page, and in a
    // terminal, at the same second.
    let (response, after) = send(&from_page, "carol", Some("leaf"), raise_asked(None), 1);
    let leaf = argument(&from_terminal)
        .view
        .node("leaf")
        .cloned()
        .expect("the leaf");
    apply(
        &from_terminal,
        "carol",
        Expected {
            view_hash: Some(hash_of(&from_terminal, "leaf")),
            side: leaf.side,
        },
        Operation::Raise(review::Raise {
            on: "leaf".to_owned(),
            id: "overreach".to_owned(),
            description: "The claim goes beyond its ground.".to_owned(),
            until: None,
            from_hold: None,
        }),
        1,
    )
    .expect("the terminal writes it");

    // Assert: the same source and the same records, but for the front end
    // each was made in; and the answer names the defeater and the records.
    assert_eq!(source_of(&after), source_of(&from_terminal));
    let page_records = records_of(&after, "carol");
    let terminal_records = records_of(&from_terminal, "carol");
    assert_eq!(
        page_records
            .iter()
            .map(without_frontend)
            .collect::<Vec<_>>(),
        terminal_records
            .iter()
            .map(without_frontend)
            .collect::<Vec<_>>()
    );
    assert_eq!(page_records[0].comment(), Some(review::RAISED_IN_REVIEW));
    assert_eq!(
        response,
        DecisionResponse::Recorded {
            records: Some(
                page_records
                    .iter()
                    .map(|record| record.id().to_string())
                    .collect()
            ),
            defeaters: Some(vec!["fiat:overreach".to_owned()]),
        }
    );
    // The source still loads, and is in the canonical layout.
    let formatted = inka_core::project::format_project(Path::new(PROJECT), &after)
        .expect("the project formats");
    assert!(
        formatted
            .files
            .iter()
            .all(|file| matches!(file.result, Ok(None))),
        "{}",
        source_of(&after)
    );
}

#[test]
fn a_hold_turned_into_a_defeater_from_a_page_is_released_in_the_same_step() {
    // Arrange
    let storage = project(2, ARGUMENT);
    let placed = taken(&storage, "bob", hold("leaf", "goes too far"), 1).remove(0);

    // Act
    let (response, after) = send(
        &storage,
        "carol",
        Some("leaf"),
        raise_asked(Some(placed.id().to_string())),
        2,
    );

    // Assert: a hold on the new defeater, and the release of the old hold,
    // whose comment names the defeater.
    assert!(
        matches!(&response, DecisionResponse::Recorded { defeaters: Some(raised), .. } if raised == &["fiat:overreach"]),
        "{response:?}"
    );
    let written = records_of(&after, "carol");
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].target().to_string(), "fiat:overreach");
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(placed.id()));
    assert_eq!(written[1].comment(), Some("turned into defeater overreach"));
}

#[test]
fn a_defeater_is_not_written_on_a_block_the_page_showed_as_it_no_longer_reads() {
    // Arrange: the page showed the leaf; it was edited since.
    let storage = project(2, ARGUMENT);
    let shown = hash_of(&storage, "leaf").to_string();
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        ARGUMENT.replace("taken as given", "taken as given, more or less"),
    );
    let before = every_content(&storage);

    // Act
    let response = wire::decide_with(
        &reading_of(&storage),
        Path::new(PROJECT),
        "carol",
        None,
        DecisionRequest {
            target: Some("leaf".to_owned()),
            view_hash: Some(shown),
            side: Some(Side::Pro),
            decision: raise_asked(None),
        },
        instant(1),
    );

    // Assert
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(every_content(&storage), before);
}

/// A storage whose every write fails having left the source as it made it:
/// what a crash of the putting back leaves.
struct LeavesTheSource<'s>(&'s InMemory);

impl ReadText for LeavesTheSource<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.0.read(path)
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        self.0.list(dir)
    }
}

impl inka_core::storage::Storage for LeavesTheSource<'_> {
    type State = inka_core::storage::ReadState;

    fn state(&self) -> Self::State {
        self.0.state()
    }

    fn take_in(&self, state: &mut Self::State, read: inka_core::storage::Read<'_>) {
        self.0.take_in(state, read);
    }

    fn take_in_written(
        &self,
        state: &mut Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) {
        self.0.take_in_written(state, files);
    }

    fn write(
        &self,
        _: &Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) -> Result<(), inka_core::storage::WriteError> {
        let source = Path::new(PROJECT).join("argument").join("a.inka");
        Err(inka_core::storage::WriteError::Left {
            path: files
                .last()
                .map_or_else(|| source.clone(), |file| file.path.to_owned()),
            source: std::io::Error::other("the disk is full"),
            left: vec![source],
            changed: Vec::new(),
            unread: Vec::new(),
        })
    }
}

#[test]
fn a_defeater_whose_write_failed_part_way_is_answered_with_what_it_left_and_what_to_do() {
    // Arrange
    let storage = project(2, ARGUMENT);
    let reading = reading_of(&storage);
    let request = DecisionRequest {
        target: Some("leaf".to_owned()),
        view_hash: Some(hash_of(&storage, "leaf").to_string()),
        side: Some(Side::Pro),
        decision: raise_asked(None),
    };

    // Act
    let response = wire::decide_with(
        &LeavesTheSource(&reading),
        Path::new(PROJECT),
        "carol",
        None,
        request,
        instant(1),
    );

    // Assert: the note `inka review` prints, from the same words.
    let DecisionResponse::Failed { message, note } = &response else {
        panic!("the write failed: {response:?}");
    };
    assert!(message.contains("the disk is full"), "{message}");
    let note = note.as_deref().expect("a note");
    assert!(
        note.starts_with(
            "note: the source was left as this write made it, with the defeater `overreach` in it"
        ),
        "{note}"
    );
    assert!(
        note.contains("inka review --path project --as carol --list"),
        "{note}"
    );
}

/// A storage over `inner` that, once an operation has pinned its state and
/// goes on reading through it, finds the file at `path` other than it is:
/// as if it were changed right then, and put back before the write. A pinned
/// state takes in the reads made through it, which is how this one knows.
struct ChangesWhileRead<'s> {
    inner: &'s InMemory,
    path: PathBuf,
    instead: &'static str,
    pinned: std::cell::Cell<bool>,
}

impl ReadText for ChangesWhileRead<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        let outcome = self.inner.read(path);
        if self.pinned.get() && path == self.path {
            return Ok(self.instead.as_bytes().to_vec());
        }
        outcome
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        self.inner.list(dir)
    }
}

impl inka_core::storage::Storage for ChangesWhileRead<'_> {
    type State = inka_core::storage::ReadState;

    fn state(&self) -> Self::State {
        self.inner.state()
    }

    fn write(
        &self,
        state: &Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) -> Result<(), inka_core::storage::WriteError> {
        self.inner.write(state, files)
    }

    fn take_in(&self, state: &mut Self::State, read: inka_core::storage::Read<'_>) {
        self.pinned.set(true);
        self.inner.take_in(state, read);
    }

    fn take_in_written(
        &self,
        state: &mut Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) {
        self.inner.take_in_written(state, files);
    }
}

#[test]
fn a_defeater_whose_values_read_otherwise_while_it_is_written_is_not_written() {
    // Arrange: the project has a value, which the defeater's text names.
    let storage = project(2, ARGUMENT);
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = [\"values.toml\"]\n",
    );
    let values = Path::new(PROJECT).join("values.toml");
    storage.put(&values, "mass = \"12 kg\"\n");
    let shown = hash_of(&storage, "leaf").to_string();
    let reading = reading_of(&storage);
    let before = every_content(&reading);
    // The values read otherwise while the defeater is built, and are back
    // as they were by the time it is written.
    let changing = ChangesWhileRead {
        inner: &reading,
        path: values,
        instead: "mass = \"13 kg\"\n",
        pinned: std::cell::Cell::new(false),
    };

    // Act
    let response = wire::decide_with(
        &changing,
        Path::new(PROJECT),
        "carol",
        None,
        DecisionRequest {
            target: Some("leaf".to_owned()),
            view_hash: Some(shown),
            side: Some(Side::Pro),
            decision: DecisionData::Raise {
                id: "overreach".to_owned(),
                description: "The mass of {$mass} is beyond its ground.".to_owned(),
                until: None,
                from_hold: None,
            },
        },
        instant(1),
    );

    // Assert: nothing is written, so no hold names the view of a text the
    // source would not render.
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(every_content(&reading), before);
}

/// A storage over `inner` on which the stored view at `path` is rewritten
/// right after a write has read it, and before that write commits.
struct RewritesAfterReading<'s> {
    inner: &'s InMemory,
    path: PathBuf,
}

impl ReadText for RewritesAfterReading<'_> {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        let outcome = self.inner.read(path);
        if path == self.path {
            self.inner.put(path, "{}\n");
        }
        outcome
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<inka_core::storage::Entry>> {
        self.inner.list(dir)
    }
}

impl inka_core::storage::Storage for RewritesAfterReading<'_> {
    type State = inka_core::storage::ReadState;

    fn state(&self) -> Self::State {
        self.inner.state()
    }

    fn write(
        &self,
        state: &Self::State,
        files: &[inka_core::storage::FileWrite<'_>],
    ) -> Result<(), inka_core::storage::WriteError> {
        self.inner.write(state, files)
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
}

#[test]
fn a_stored_view_rewritten_after_it_was_validated_stops_the_write() {
    // Arrange: alice's approval of the leaf has stored its view; bob is
    // to place a hold on the same view.
    let storage = project(2, ARGUMENT);
    let (approved, storage) = send(
        &storage,
        "alice",
        Some("leaf"),
        DecisionData::Approve { comment: None },
        1,
    );
    assert!(
        matches!(approved, DecisionResponse::Recorded { .. }),
        "{approved:?}"
    );
    let hash = hash_of(&storage, "leaf");
    let view = every_file(&storage)
        .into_iter()
        .find(|path| path.starts_with(Path::new(PROJECT).join("records").join(VIEWS_DIR)))
        .expect("the view is stored");
    let reading = reading_of(&storage);
    let rewriting = RewritesAfterReading {
        inner: &reading,
        path: view,
    };

    // Act
    let response = wire::decide_with(
        &rewriting,
        Path::new(PROJECT),
        "bob",
        None,
        DecisionRequest {
            target: Some("leaf".to_owned()),
            view_hash: Some(hash.to_string()),
            side: Some(Side::Pro),
            decision: DecisionData::Decline {
                comment: "not given".to_owned(),
            },
        },
        instant(2),
    );

    // Assert: no record names a view whose file no longer holds it.
    assert_eq!(response, DecisionResponse::Changed);
    assert_eq!(lines(&reading, "bob"), Vec::<String>::new());
}

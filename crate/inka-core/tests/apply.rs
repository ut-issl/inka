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
use inka_core::review::{self, DecideError, Decision, Operation, Refusal, Reviewer};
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
    expected: Option<ViewHash>,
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
        &argument.view,
        &argument.evidence,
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
        Some(placed.view_hash()),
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
        &loaded.view,
        &loaded.evidence,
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
    let argument_1 = "objective root {\n    ```\n    the claim\n    ```\n    children: leaf\n}\n\n\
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
    assert_eq!(
        step("alice", Some("leaf"), approve(), 1).0,
        DecisionResponse::Recorded
    );
    assert_eq!(
        step("alice", Some("doubt"), approve(), 2).0,
        DecisionResponse::Recorded
    );
    let (response, now) = step(
        "bob",
        Some("answer"),
        DecisionData::Decline {
            comment: "it answers nothing".to_owned(),
        },
        3,
    );
    assert_eq!(response, DecisionResponse::Recorded);
    let placed = records_of(&now, "bob").remove(0);
    // An abstain on a node, and one on the hold; then the release.
    assert_eq!(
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
        DecisionResponse::Recorded
    );
    assert_eq!(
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
        DecisionResponse::Recorded
    );
    let (response, now) = step(
        "dave",
        None,
        DecisionData::Release {
            hold: placed.id().to_string(),
            comment: "it does answer it".to_owned(),
        },
        6,
    );
    assert_eq!(response, DecisionResponse::Recorded);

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
            DecisionResponse::Refused { message } => message,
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

    assert_eq!(response, DecisionResponse::Recorded);
    let written = records_of(&after, "carol");
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].target().to_string(), "objective:other");
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(old.id()));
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

    // Once released, it is on no node.
    taken(
        &reading_of(&storage),
        "dave",
        Operation::Release {
            hold: placed.id(),
            comment: Some("it is given".to_owned()),
        },
        2,
    );
}

#[test]
fn a_page_of_format_1_has_neither_sides_nor_holds() {
    let storage = project(
        1,
        "objective root {\n    ```\n    the claim\n    ```\n    children: leaf\n}\n\n\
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
    }
    let text = sent.to_string();
    assert!(!text.contains("\"side\""), "{text}");
    assert!(!text.contains("\"holds\""), "{text}");
}

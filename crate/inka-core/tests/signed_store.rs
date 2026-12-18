//! A store with a signed record, read where a decision is recorded: by
//! [`review::apply`] for every operation, a defeater written with its hold
//! ([`Operation::Raise`]) among them, and by [`wire::decide_with`] for a
//! page. Each reads the store under the issuer keys it is given, and records
//! nothing on a store whose signed record does not verify under them.
//!
//! The projects are held in memory.

use std::path::{Path, PathBuf};

use inka_core::argument::{Argument, load_argument_with};
use inka_core::graph::Side;
use inka_core::hash::LocalView;
use inka_core::identity::{Issuers, SignatureError, test_issuer};
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Record, RecordFields};
use inka_core::records::{self, Records, StoreError};
use inka_core::review::{self, DecideError, Expected, Operation, Raise, Reviewer};
use inka_core::storage::{EntryKind, InMemory, ReadText};
use inka_core::wire::{self, DecisionData, DecisionRequest, DecisionResponse};

const PROJECT: &str = "project";

/// `root` rests on `leaf` and is argued against by `doubt`.
const ARGUMENT: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
     fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n";

fn project() -> InMemory {
    let storage = InMemory::new();
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\", \"M2\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
    );
    storage.put(Path::new(PROJECT).join("argument").join("a.inka"), ARGUMENT);
    storage
}

fn argument(storage: &InMemory) -> Argument {
    load_argument_with(Path::new(PROJECT), storage).expect("the project loads")
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-08T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// Every file `storage` holds, with its content, sorted by path.
fn everything(storage: &InMemory) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut directories = vec![PathBuf::from(PROJECT)];
    while let Some(directory) = directories.pop() {
        for entry in ReadText::list(storage, &directory).unwrap_or_default() {
            if entry.kind == EntryKind::Directory {
                directories.push(entry.path);
            } else {
                let content = storage.get(&entry.path).expect("held");
                found.push((entry.path, content));
            }
        }
    }
    found.sort();
    found
}

/// A storage of its own reading over what `storage` holds.
fn reading_of(storage: &InMemory) -> InMemory {
    let copy = InMemory::new();
    for (path, content) in everything(storage) {
        copy.put(path, content);
    }
    copy
}

/// Applies `operation` for `approver` on a reading of the project, with
/// the store read under `issuers` by `review::apply` alone — no check of the
/// store before it — and keeps what was written.
fn apply(
    storage: &InMemory,
    approver: &str,
    operation: Operation,
    issuers: &Issuers,
    second: u32,
) -> Result<Records, DecideError> {
    let reading = reading_of(storage);
    let argument = argument(&reading);
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &reading,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::ReviewArgs,
        issuers,
        device: None,
    };
    let written = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        Expected::from(None),
        operation,
        instant(second),
    );
    for (path, content) in everything(&reading) {
        storage.put(path, content);
    }
    written
}

/// The acceptance of `leaf`, written unsigned by `zed` and returned as
/// `carol`'s, signed under a certificate of the test issuer.
fn signed_accept(storage: &InMemory) -> Record {
    let Ok(written) = apply(
        storage,
        "zed",
        Operation::Accept {
            target: "leaf".to_owned(),
            comment: None,
        },
        Issuers::shipped(),
        1,
    ) else {
        panic!("the accept is recorded");
    };
    let written = written.into_nodes().remove(0);
    test_issuer::signed(
        RecordFields {
            approver: "carol".to_owned(),
            ..fields_of(&written)
        },
        "1001",
        1,
    )
}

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
        phase: record
            .phase()
            .expect("a record v2 names its phase")
            .to_owned(),
        until: record.until().map(str::to_owned),
        policy_hash: record.policy_hash().map(str::to_owned),
        frontend: record.frontend(),
        signature: None,
    }
}

/// `record` with a comment added after it was signed.
fn tampered(record: &Record) -> Record {
    Record::new(RecordFields {
        comment: Some("added afterwards".to_owned()),
        signature: record.signature().cloned(),
        ..fields_of(record)
    })
    .expect("a valid record")
}

/// Writes `record` as the one line of `carol`'s file.
fn put_carol(storage: &InMemory, record: &Record) {
    storage.put(
        Path::new(PROJECT).join("records").join("carol.jsonl"),
        format!("{}\n", serde_json::to_string(record).expect("JSON")),
    );
}

fn hold_on_root() -> Operation {
    Operation::Hold {
        target: "root".to_owned(),
        comment: Some("too wide".to_owned()),
    }
}

fn raise_on_root() -> Operation {
    Operation::Raise(Raise {
        on: "root".to_owned(),
        id: "too_wide".to_owned(),
        description: "the claim covers more than the evidence does".to_owned(),
        until: None,
        from_hold: None,
    })
}

/// That `result` is the refusal of a store whose signed record does not
/// verify, for `reason`.
fn assert_unverified(result: &Result<Records, DecideError>, reason: &SignatureError) {
    match result {
        Err(DecideError::Store(StoreError::Unverified {
            path,
            line,
            reason: found,
        })) => {
            assert!(path.ends_with("records/carol.jsonl"), "{}", path.display());
            assert_eq!(*line, 1);
            assert_eq!(found, reason);
        }
        other => panic!("expected the store to be refused, got {other:?}"),
    }
}

#[test]
fn a_store_whose_signed_record_does_not_verify_stops_every_operation_and_changes_nothing() {
    // Arrange
    let storage = project();
    let signed = signed_accept(&storage);
    put_carol(&storage, &tampered(&signed));
    let before = everything(&storage);

    // Act & Assert: a record, and a defeater with its hold, are each
    // refused, and no source, stored view or record file changes.
    for (operation, second) in [(hold_on_root(), 2), (raise_on_root(), 3)] {
        let shown = format!("{operation:?}");
        let result = apply(&storage, "bob", operation, Issuers::shipped(), second);
        assert_unverified(&result, &SignatureError::Mismatch);
        assert_eq!(everything(&storage), before, "{shown}");
    }
}

#[test]
fn a_store_with_a_signed_record_is_read_under_the_issuer_keys_given() {
    for (operation, second) in [(hold_on_root(), 2), (raise_on_root(), 3)] {
        // Arrange
        let storage = project();
        put_carol(&storage, &signed_accept(&storage));
        let before = everything(&storage);
        let shown = format!("{operation:?}");

        // Act & Assert: refused where no issuer key is trusted, with
        // nothing changed.
        let untrusted = apply(&storage, "bob", operation.clone(), &Issuers::none(), second);
        assert_unverified(&untrusted, &SignatureError::UntrustedCertificate);
        assert_eq!(everything(&storage), before, "{shown}");

        // Recorded where the test issuer keys are.
        let trusted = apply(&storage, "bob", operation, &test_issuer::issuers(), second);
        assert!(
            matches!(trusted, Ok(Records::V2(_))),
            "{shown}: {trusted:?}"
        );
        assert_ne!(everything(&storage), before, "{shown}");
    }
}

/// Asks, as a page would, for the acceptance of `root`, with the store read
/// under `issuers`; returns the answer and the project afterwards.
fn send(storage: &InMemory, issuers: &Issuers) -> (DecisionResponse, InMemory) {
    let view = argument(storage).view;
    let root = view.node("root").expect("the node");
    let view_hash = LocalView::of_node(&view, root, None)
        .expect("a local view")
        .view_hash()
        .to_string();
    let reading = reading_of(storage);
    let response = wire::decide_with(
        &reading,
        Path::new(PROJECT),
        "bob",
        DecisionRequest {
            target: Some("root".to_owned()),
            view_hash: Some(view_hash),
            side: Some(Side::Pro),
            decision: DecisionData::Accept { comment: None },
        },
        instant(4),
        issuers,
        None,
    );
    (response, reading)
}

#[test]
fn a_decision_from_a_page_reads_the_store_under_the_issuer_keys_given() {
    // Arrange
    let storage = project();
    put_carol(&storage, &signed_accept(&storage));
    let before = everything(&storage);

    // Act & Assert: refused where no issuer key is trusted, saying why, and
    // the store is left as it was.
    let (response, after) = send(&storage, &Issuers::none());
    match response {
        DecisionResponse::Refused { message, .. } => assert!(
            message.contains("does not verify under any of the issuer keys inka trusts"),
            "{message}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(everything(&after), before);

    // Recorded where the test issuer keys are.
    let (response, after) = send(&storage, &test_issuer::issuers());
    assert!(
        matches!(response, DecisionResponse::Recorded { .. }),
        "{response:?}"
    );
    assert!(
        after
            .get(&Path::new(PROJECT).join("records").join("bob.jsonl"))
            .is_some()
    );

    // And refused, with the store unchanged, once the signed record is
    // changed without being signed again.
    let storage = project();
    let signed = signed_accept(&storage);
    put_carol(&storage, &tampered(&signed));
    let before = everything(&storage);
    let (response, after) = send(&storage, &test_issuer::issuers());
    assert!(
        matches!(response, DecisionResponse::Refused { .. }),
        "{response:?}"
    );
    assert_eq!(everything(&after), before);
}

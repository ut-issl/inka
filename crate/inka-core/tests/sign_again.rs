//! Signing an unsigned hold again through [`review::apply`]
//! ([`Operation::SignAgain`]): a signed hold that says what the unsigned one
//! says is appended, and only for a hold that is offered.
//!
//! The projects are held in memory.

use std::path::{Path, PathBuf};

use inka_core::argument::load_argument_with;
use inka_core::identity::{Device, Issuers, Provider, Signer, test_issuer};
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record, RecordId};
use inka_core::recording::Refusal;
use inka_core::records;
use inka_core::review::{self, DecideError, Expected, Operation, Reviewer};
use inka_core::sign_again::NotOffered;
use inka_core::storage::{EntryKind, InMemory, ReadText};

const PROJECT: &str = "project";

fn project() -> InMemory {
    let storage = InMemory::new();
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    );
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n}\n",
    );
    storage
}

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

fn instant(second: u32) -> Timestamp {
    format!("2026-12-11T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

fn iwata() -> Device {
    let key = test_issuer::device_key(4);
    let certificate = test_issuer::Grant {
        reviewer: "iwata",
        provider: Provider::GitHub,
        account: "1001",
        display_name: "Iwata",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs")
}

/// Applies `operation` for `approver`, signing with `device` when given, on
/// a reading of the project, and keeps what was written.
fn apply(
    storage: &InMemory,
    approver: &str,
    device: Option<&Device>,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let reading = InMemory::new();
    for (path, content) in everything(storage) {
        reading.put(path, content);
    }
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &reading,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: Issuers::shipped(),
        device,
    };
    let written = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        Expected::default(),
        operation,
        instant(second),
    )
    .map(inka_core::records::Records::into_nodes);
    for (path, content) in everything(&reading) {
        storage.put(path, content);
    }
    written
}

fn held(storage: &InMemory) -> RecordId {
    apply(
        storage,
        "sato",
        None,
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("not given yet".to_owned()),
        },
        1,
    )
    .expect("the hold is recorded")[0]
        .id()
}

fn refusal(result: Result<Vec<Record>, DecideError>) -> Refusal {
    match result {
        Err(DecideError::Refused(refusal)) => refusal,
        other => panic!("a refusal, not {other:?}"),
    }
}

#[test]
fn a_hold_signed_again_says_what_it_says_and_the_store_keeps_every_line() {
    let storage = project();
    let id = held(&storage);
    let hold = records::load_with(
        &Path::new(PROJECT).join("records"),
        inka_core::manifest::Format::V3,
        &storage,
        Issuers::shipped(),
    )
    .map(inka_core::records::Records::into_nodes)
    .expect("the store reads")
    .remove(0);
    let before = everything(&storage);
    let device = iwata();

    let written = apply(
        &storage,
        "iwata",
        Some(&device),
        Operation::SignAgain { hold: id },
        2,
    )
    .expect("the hold is signed again");

    assert_eq!(written.len(), 1);
    let signed = &written[0];
    assert_eq!(signed.label(), Label::Hold);
    assert_eq!(signed.target(), hold.target());
    assert_eq!(signed.view_hash(), hold.view_hash());
    assert_eq!(signed.side(), hold.side());
    assert_eq!(signed.comment(), hold.comment());
    assert_eq!(signed.ancestors(), hold.ancestors());
    assert_eq!(signed.tags(), hold.tags());
    assert_eq!(signed.re(), None);
    assert_eq!(signed.frontend(), Frontend::Review);
    assert_eq!(signed.signer().map(Signer::reviewer), Some("iwata"));
    // Only the file of iwata is new; nothing else changed, no view either.
    let after = everything(&storage);
    let added: Vec<_> = after
        .iter()
        .filter(|file| !before.contains(file))
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(
        added,
        [Path::new(PROJECT).join("records").join("iwata.jsonl")]
    );
    assert_eq!(after.len(), before.len() + 1);

    // Signed again a second time, it is refused, and nothing is written.
    let before = everything(&storage);
    assert_eq!(
        refusal(apply(
            &storage,
            "iwata",
            Some(&device),
            Operation::SignAgain { hold: id },
            3,
        )),
        Refusal::NotSignedAgain {
            id,
            why: NotOffered::SignedAgain
        }
    );
    // The signed hold itself is not signed again.
    assert_eq!(
        refusal(apply(
            &storage,
            "iwata",
            Some(&device),
            Operation::SignAgain { hold: signed.id() },
            4,
        )),
        Refusal::NotSignedAgain {
            id: signed.id(),
            why: NotOffered::Signed
        }
    );
    assert_eq!(everything(&storage), before);
}

#[test]
fn without_a_device_or_on_what_is_no_hold_it_is_refused() {
    let storage = project();
    let id = held(&storage);
    let accept = apply(
        &storage,
        "sato",
        None,
        Operation::Accept {
            target: "root".to_owned(),
            comment: None,
        },
        2,
    )
    .expect("the accept is recorded")[0]
        .id();
    let before = everything(&storage);

    assert_eq!(
        refusal(apply(
            &storage,
            "iwata",
            None,
            Operation::SignAgain { hold: id },
            3
        )),
        Refusal::SignAgainUnsigned { id }
    );
    assert_eq!(
        refusal(apply(
            &storage,
            "iwata",
            Some(&iwata()),
            Operation::SignAgain { hold: accept },
            4,
        )),
        Refusal::NoSuchHold { id: accept }
    );
    assert_eq!(everything(&storage), before);
}

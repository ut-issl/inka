//! The registration of defeaters, [`Operation::Register`]: the hold a review
//! session places, when it starts, on every defeater of the source that no
//! hold registers.
//!
//! The projects are held in memory, so nothing here depends on a file
//! system.

use std::path::{Path, PathBuf};

use inka_core::argument::load_argument_with;
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::records::{self, Records};
use inka_core::review::{self, Operation, Reviewer};
use inka_core::storage::{EntryKind, InMemory, ReadText};

const PROJECT: &str = "project";

/// A project of format 2 whose root is argued against by `first` and
/// `second`, which say `first` and `second`.
fn project(first: &str, second: &str) -> InMemory {
    let storage = InMemory::new();
    storage.put(
        Path::new(PROJECT).join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n",
    );
    storage.put(
        Path::new(PROJECT).join("argument").join("a.inka"),
        format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters:\n        first,\n        second\n}}\n\n\
             fiat leaf {{\n    ```\n    taken as given\n    ```\n}}\n\n\
             fiat first {{\n    ```\n    {first}\n    ```\n}}\n\n\
             fiat second {{\n    ```\n    {second}\n    ```\n}}\n"
        ),
    );
    storage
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

/// What a session of `approver` registers when it starts, on a reading of
/// its own, kept in `storage`.
fn register(storage: &InMemory, approver: &str, second: u32) -> Vec<Record> {
    let reading = InMemory::new();
    for (path, content) in everything(storage) {
        reading.put(path, content);
    }
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &reading,
        approvals_dir: &store,
        approver,
        key_id: None,
        phase: &argument.manifest.phases.current,
        frontend: Frontend::Review,
    };
    let timestamp: Timestamp = format!("2026-12-08T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp");
    let written = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        None,
        Operation::Register,
        timestamp,
    )
    .expect("the registration is recorded");
    for (path, content) in everything(&reading) {
        storage.put(path, content);
    }
    match written {
        Records::V2(records) => records,
        Records::V1(_) => panic!("a project of format 2 writes v2 records"),
    }
}

/// The defeaters of the project that no hold registers.
fn unregistered(storage: &InMemory) -> Vec<String> {
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let Ok(Records::V2(recorded)) = records::load_with(&store, argument.view.format, storage)
    else {
        panic!("the records read");
    };
    review::unregistered(&argument.view, &argument.evidence, &recorded)
}

#[test]
fn two_defeaters_of_one_kind_and_text_are_registered_by_one_hold() {
    // Arrange: two defeaters that say the same thing, so that they have the
    // same kind and view hash.
    let storage = project("the claim is too strong", "the claim is too strong");
    assert_eq!(unregistered(&storage), ["first", "second"]);

    // Act
    let written = register(&storage, "alice", 1);

    // Assert: one hold, with the fixed comment, and both are registered by
    // it: the one it is addressed to by its id, the other by its text.
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].target().to_string(), "fiat:first");
    assert_eq!(written[0].comment(), Some("registered from source"));
    assert_eq!(unregistered(&storage), Vec::<String>::new());

    // A second session, of anyone, adds nothing.
    let before = everything(&storage);
    assert_eq!(register(&storage, "alice", 2), []);
    assert_eq!(register(&storage, "bob", 3), []);
    assert_eq!(everything(&storage), before);
}

#[test]
fn two_defeaters_of_different_text_are_registered_by_a_hold_each() {
    // Arrange
    let storage = project("the claim is too strong", "the claim is too wide");

    // Act
    let written = register(&storage, "alice", 1);

    // Assert: a hold on each, written together.
    let targets: Vec<String> = written
        .iter()
        .map(|record| record.target().to_string())
        .collect();
    assert_eq!(targets, ["fiat:first", "fiat:second"]);
    assert_ne!(written[0].view_hash(), written[1].view_hash());
    assert_eq!(unregistered(&storage), Vec::<String>::new());
    assert_eq!(register(&storage, "bob", 2), []);
}

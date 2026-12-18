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
use inka_core::records;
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
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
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
    written.into_nodes()
}

/// The defeaters of the project that no hold registers.
fn unregistered(storage: &InMemory) -> Vec<String> {
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let Ok(recorded) = records::load_with(
        &store,
        argument.view.format,
        storage,
        inka_core::identity::Issuers::shipped(),
    ) else {
        panic!("the records read");
    };
    let ruling = inka_core::counting::HoldRuling::of(&argument, &recorded).expect("the holds read");
    let recorded = recorded.into_nodes();
    review::unregistered(&ruling, &recorded)
}

#[test]
fn two_defeaters_of_one_kind_and_text_are_registered_by_a_hold_each() {
    // Arrange: two defeaters that say the same thing, so that they have the
    // same kind and view hash.
    let storage = project("the claim is too strong", "the claim is too strong");
    assert_eq!(unregistered(&storage), ["first", "second"]);

    // Act
    let written = register(&storage, "alice", 1);

    // Assert: a hold addressed to each, with the fixed comment, on the one
    // text. Each records what lists its own defeater.
    let targets: Vec<String> = written
        .iter()
        .map(|record| record.target().to_string())
        .collect();
    assert_eq!(targets, ["fiat:first", "fiat:second"]);
    assert_eq!(written[0].view_hash(), written[1].view_hash());
    assert_ne!(written[0].id(), written[1].id());
    for (record, id) in written.iter().zip(["first", "second"]) {
        assert_eq!(record.label(), Label::Hold);
        assert_eq!(record.comment(), Some("registered from source"));
        assert_eq!(record.ancestors(), [["root".to_owned(), id.to_owned()]]);
    }
    assert_eq!(unregistered(&storage), Vec::<String>::new());
    // Both holds are in force on both, which have the one kind and text: a
    // reviewer sees two holds on each.
    for id in ["first", "second"] {
        assert_eq!(holds_on(&storage, id).len(), 2, "{id}");
    }

    // A second session, of anyone, adds nothing.
    let before = everything(&storage);
    assert_eq!(register(&storage, "alice", 2), []);
    assert_eq!(register(&storage, "bob", 3), []);
    assert_eq!(everything(&storage), before);
}

/// Two objectives, `p` argued against by `first` and `q` by `second`, which
/// say the same thing.
const UNDER_TWO: &str = "objective p {\n    ```\n    the first claim\n    ```\n    supporters: leaf\n    defeaters: first\n}\n\n\
     objective q {\n    ```\n    the second claim\n    ```\n    supporters: leaf\n    defeaters: second\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n\
     fiat first {\n    ```\n    the claim is too strong\n    ```\n}\n\n\
     fiat second {\n    ```\n    the claim is too strong\n    ```\n}\n";

/// Replaces the argument `storage` holds with `source`.
fn rewrite(storage: &InMemory, source: &str) {
    storage.put(Path::new(PROJECT).join("argument").join("a.inka"), source);
}

/// The identifiers of the holds in force on the node `id`.
fn holds_on(storage: &InMemory, id: &str) -> Vec<String> {
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let page = review::page(
        &argument,
        &store,
        storage,
        None,
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
    page.snapshot
        .nodes
        .iter()
        .find(|node| node.id == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"))
        .holds
        .iter()
        .map(|hold| hold.id.clone())
        .collect()
}

#[test]
fn a_defeater_taken_from_its_parent_holds_that_parent_though_a_twin_stays_under_another() {
    // Arrange: identical defeaters under two parents, registered.
    let storage = project("x", "x");
    rewrite(&storage, UNDER_TWO);
    let written = register(&storage, "alice", 1);
    assert_eq!(written.len(), 2, "{written:?}");
    let of_second = written[1].id().to_string();
    assert_eq!(written[1].target().to_string(), "fiat:second");
    assert_eq!(holds_on(&storage, "q"), Vec::<String>::new());

    // Act: `q` no longer lists its defeater, which is taken out; the twin
    // under `p` stays.
    rewrite(
        &storage,
        &UNDER_TWO.replace("    defeaters: second\n", "").replace(
            "fiat second {\n    ```\n    the claim is too strong\n    ```\n}\n",
            "",
        ),
    );

    // Assert: the hold addressed to `second` lands on `q`, by the edge it
    // recorded, and is still in force on the twin by its text. `p`, which
    // lost nothing, is not held.
    assert_eq!(holds_on(&storage, "q"), [of_second]);
    assert_eq!(holds_on(&storage, "first").len(), 2);
    assert_eq!(holds_on(&storage, "p"), Vec::<String>::new());
}

#[test]
fn a_defeater_is_registered_for_each_node_that_lists_it() {
    // Arrange: one defeater, registered under the node that lists it.
    let storage = project("x", "x");
    let one = UNDER_TWO.replace("    defeaters: second\n", "").replace(
        "fiat second {\n    ```\n    the claim is too strong\n    ```\n}\n",
        "",
    );
    rewrite(&storage, &one);
    assert_eq!(register(&storage, "alice", 1).len(), 1);
    assert_eq!(unregistered(&storage), Vec::<String>::new());

    // A rename of the defeater keeps the registration: the hold is of it
    // by its text, and records the edge from what lists it.
    rewrite(&storage, &one.replace("first", "renamed"));
    assert_eq!(unregistered(&storage), Vec::<String>::new());

    // A second node that lists it is one no hold names: the defeater is
    // registered again, with a hold that records both.
    let shared = one.replace(
        "    the second claim\n    ```\n    supporters: leaf\n",
        "    the second claim\n    ```\n    supporters: leaf\n    defeaters: first\n",
    );
    rewrite(&storage, &shared);
    assert_eq!(unregistered(&storage), ["first"]);
    let again = register(&storage, "bob", 2);
    assert_eq!(again.len(), 1);
    assert_eq!(
        again[0].ancestors(),
        [
            ["p".to_owned(), "first".to_owned()],
            ["q".to_owned(), "first".to_owned()]
        ]
    );
    assert_eq!(unregistered(&storage), Vec::<String>::new());

    // A renamed lister is a node no hold names either.
    rewrite(&storage, &shared.replace("objective q {", "objective r {"));
    assert_eq!(unregistered(&storage), ["first"]);
    assert_eq!(register(&storage, "bob", 3).len(), 1);
    assert_eq!(unregistered(&storage), Vec::<String>::new());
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

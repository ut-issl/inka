//! A defeater written through the review, [`Operation::Raise`] of
//! [`review::apply`]: the block in
//! the source, the reviewer's hold on it, and, for a defeater written from
//! a hold, the release of that hold — in one write.
//!
//! The projects are held in memory, so nothing here depends on a file
//! system.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use inka_core::argument::load_argument_with;
use inka_core::format::format_source;
use inka_core::graph::Side;
use inka_core::identity::test_issuer::{self, Grant};
use inka_core::identity::{Device, Issuers, Provider};
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record};
use inka_core::records;
use inka_core::records::StoreError;
use inka_core::review::{
    self, DecideError, Expected, Operation, Raise, RaiseError, Refusal, Reviewer,
};
use inka_core::source::SourceMap;
use inka_core::storage::{EntryKind, InMemory, ReadText};

const PROJECT: &str = "project";

/// `root` rests on `leaf` and is argued against by `doubt`.
const ARGUMENT: &str = "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters: doubt\n}\n\n\
     fiat leaf {\n    ```\n    taken as given\n    ```\n    until: M2\n}\n\n\
     fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n";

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
            "[project]\nname = \"t\"\n{line}\n[phases]\norder = [\"M1\", \"M2\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n"
        ),
    );
    storage.put(source(), argument);
    storage
}

fn source() -> PathBuf {
    Path::new(PROJECT).join("argument").join("a.inka")
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-08T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// Every file `storage` holds, with its content, sorted by path.
fn everything(storage: &InMemory) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut directories = vec![PathBuf::from(PROJECT)];
    while let Some(directory) = directories.pop() {
        for entry in ReadText::list(storage, &directory).unwrap_or_default() {
            if entry.kind == EntryKind::Directory {
                directories.push(entry.path);
            } else {
                let text = String::from_utf8(storage.get(&entry.path).expect("held"))
                    .expect("the file is text");
                found.push((entry.path, text));
            }
        }
    }
    found.sort();
    found
}

/// A storage of its own reading over what `storage` holds: one operation
/// goes through one.
fn reading_of(storage: &InMemory) -> InMemory {
    let copy = InMemory::new();
    for (path, text) in everything(storage) {
        copy.put(path, text);
    }
    copy
}

/// Takes what `reading` holds back into `storage`.
fn keep(storage: &InMemory, reading: &InMemory) {
    for (path, text) in everything(reading) {
        storage.put(path, text);
    }
}

/// Writes the defeater `raise` describes as `approver`, on a reading of the
/// project, and keeps what was written.
fn raise(
    storage: &InMemory,
    approver: &str,
    expected: impl Into<Expected>,
    raise: &Raise,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    raise_signed(storage, approver, None, expected, raise, second)
}

/// As [`raise`], signing every record with `device` when one is given.
fn raise_signed(
    storage: &InMemory,
    approver: &str,
    device: Option<&Device>,
    expected: impl Into<Expected>,
    raise: &Raise,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let reading = reading_of(storage);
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
        device,
    };
    let written = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        expected,
        Operation::Raise(raise.clone()),
        instant(second),
    );
    keep(storage, &reading);
    written.map(inka_core::records::Records::into_nodes)
}

/// Places a hold as `approver` on `target`.
fn hold(storage: &InMemory, approver: &str, target: &str, comment: &str, second: u32) -> Record {
    let reading = reading_of(storage);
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
    let written = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        None,
        Operation::Hold {
            target: target.to_owned(),
            comment: Some(comment.to_owned()),
        },
        instant(second),
    )
    .expect("the hold is recorded");
    keep(storage, &reading);
    {
        let mut records = written.into_nodes();
        records.remove(0)
    }
}

fn defeater(on: &str, id: &str, description: &str) -> Raise {
    Raise {
        on: on.to_owned(),
        id: id.to_owned(),
        description: description.to_owned(),
        until: None,
        from_hold: None,
    }
}

/// The source as the project holds it.
fn text(storage: &InMemory) -> String {
    String::from_utf8(storage.get(&source()).expect("the source is held")).expect("text")
}

/// The page of the project for `reviewer`, as it is sent.
fn page(storage: &InMemory, reviewer: &str) -> serde_json::Value {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let page = review::page(
        &argument,
        &store,
        &reading,
        Some(reviewer),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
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

/// Whether the source is in the canonical layout.
fn is_formatted(storage: &InMemory) -> bool {
    let text = text(storage);
    let mut map = SourceMap::new();
    let file = map.add_file(source(), text.clone());
    format_source(file, &text, &HashMap::<String, String>::new()).expect("the source parses")
        == text
}

#[test]
fn a_defeater_is_written_after_the_block_it_argues_against_with_the_reviewers_hold() {
    // Arrange
    let storage = project(2, ARGUMENT);

    // Act: one on a block that lists none yet and has a deadline, one on a
    // block that lists one already.
    let on_leaf = raise(
        &storage,
        "alice",
        None,
        &defeater("leaf", "leaf_is_assumed", "nothing shows that it is given"),
        1,
    )
    .expect("the defeater is written");
    let on_root = raise(
        &storage,
        "alice",
        None,
        &Raise {
            until: Some("M2".to_owned()),
            ..defeater(
                "root",
                "too_wide",
                "the claim covers more\nthan the evidence does",
            )
        },
        2,
    )
    .expect("the defeater is written");

    // Assert: each block directly after the one it argues against, whose
    // `defeaters:` names it; nothing else has changed, and the layout is
    // the canonical one.
    assert_eq!(
        text(&storage),
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: leaf\n    defeaters:\n        doubt,\n        too_wide\n}\n\n\
         fiat too_wide {\n    ```\n    the claim covers more\n    than the evidence does\n    ```\n    until: M2\n}\n\n\
         fiat leaf {\n    ```\n    taken as given\n    ```\n    defeaters: leaf_is_assumed\n    until: M2\n}\n\n\
         fiat leaf_is_assumed {\n    ```\n    nothing shows that it is given\n    ```\n}\n\n\
         fiat doubt {\n    ```\n    the claim is too strong\n    ```\n}\n"
    );
    assert!(is_formatted(&storage));
    // One hold on each, by the reviewer, with the fixed comment.
    for (written, target) in [
        (&on_leaf, "fiat:leaf_is_assumed"),
        (&on_root, "fiat:too_wide"),
    ] {
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].label(), Label::Hold);
        assert_eq!(written[0].target().to_string(), target);
        assert_eq!(written[0].comment(), Some("raised in review"));
        assert_eq!(written[0].approver(), "alice");
    }
    let sent = page(&storage, "bob");
    let raised = node(&sent, "leaf_is_assumed");
    assert_eq!(raised["side"], "con");
    assert_eq!(raised["holds"].as_array().map(Vec::len), Some(1));
    assert_eq!(raised["holds"][0]["by"]["reviewer"], "alice");
    assert_eq!(
        raised["holds"][0]["text"]["description"],
        "nothing shows that it is given"
    );
    // It is registered by that hold: a session has nothing to add for it.
    let argument = load_argument_with(Path::new(PROJECT), &reading_of(&storage)).expect("loads");
    let Ok(recorded) = records::load_with(
        &records::store_dir(Path::new(PROJECT), argument.view.format),
        argument.view.format,
        &reading_of(&storage),
        inka_core::identity::Issuers::shipped(),
    ) else {
        panic!("the records read");
    };
    let ruling = inka_core::counting::HoldRuling::of(&argument, &recorded).expect("the holds read");
    let recorded = recorded.into_nodes();
    assert_eq!(review::unregistered(&ruling, &recorded), ["doubt"]);
}

#[test]
fn a_hold_is_turned_into_a_defeater_and_released_in_the_same_write() {
    // Arrange: bob holds the leaf.
    let storage = project(2, ARGUMENT);
    let held = hold(&storage, "bob", "leaf", "nothing shows that it is given", 1);
    assert_eq!(
        node(&page(&storage, "carol"), "leaf")["holds"][0]["by"]["reviewer"],
        "bob"
    );

    // Act
    let written = raise(
        &storage,
        "carol",
        None,
        &Raise {
            from_hold: Some(held.id()),
            ..defeater("leaf", "leaf_is_assumed", "nothing shows that it is given")
        },
        2,
    )
    .expect("the defeater is written");

    // Assert: the reviewer's hold on the defeater, and the release of the
    // old hold, whose comment names the defeater.
    assert_eq!(written.len(), 2);
    assert_eq!(written[0].label(), Label::Hold);
    assert_eq!(written[0].target().to_string(), "fiat:leaf_is_assumed");
    assert_eq!(written[0].comment(), Some("raised in review"));
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(held.id()));
    assert_eq!(
        written[1].comment(),
        Some("turned into defeater leaf_is_assumed")
    );
    // The leaf is no longer on hold, and is stopped by the defeater.
    let sent = page(&storage, "dave");
    let leaf = node(&sent, "leaf");
    assert_eq!(leaf["holds"], serde_json::json!([]));
    assert_ne!(leaf["status"]["state"], "established");
    assert_eq!(
        leaf["local"]["defeaters"]["entries"][0]["id"],
        "leaf_is_assumed"
    );
    assert_eq!(
        node(&sent, "leaf_is_assumed")["status"]["state"],
        "defeater_standing"
    );
    assert!(is_formatted(&storage));
}

#[test]
fn a_text_with_a_line_of_three_backticks_is_written_under_a_longer_fence() {
    // Arrange: a text that quotes a fence of its own.
    let storage = project(2, ARGUMENT);
    let quoted = "the claim quotes this:\n```\nnot the end of the text\n```\nand goes on";

    // Act
    raise(
        &storage,
        "alice",
        None,
        &defeater("leaf", "fenced", quoted),
        1,
    )
    .expect("the defeater is written");

    // Assert: the new block is fenced with more backticks than the text
    // has, so the line of three ends nothing; the text is read back as it
    // was typed, and the file is in the canonical layout.
    let written = text(&storage);
    let block = written
        .split_once("fiat fenced {\n")
        .expect("the new block")
        .1;
    assert!(block.starts_with("    ````\n"), "{written}");
    assert!(
        block.contains("\n    ```\n    not the end of the text\n    ```\n"),
        "{written}"
    );
    let argument = load_argument_with(Path::new(PROJECT), &storage).expect("the project loads");
    assert_eq!(
        argument
            .view
            .node("fenced")
            .expect("the defeater")
            .description,
        quoted
    );
    assert!(is_formatted(&storage));
}

#[test]
fn a_defeater_with_a_deadline_that_has_passed_is_written_and_is_blocked_at_once() {
    // Arrange: the project is at M2, past M1.
    let storage = project(2, ARGUMENT);
    let manifest = Path::new(PROJECT).join("inka.toml");
    let toml = String::from_utf8(storage.get(&manifest).expect("the manifest")).expect("UTF-8");
    storage.put(
        &manifest,
        toml.replace("current = \"M1\"", "current = \"M2\""),
    );
    let mut passed = defeater("leaf", "late", "it was due earlier");
    passed.until = Some("M1".to_owned());

    // Act: the core is asked for it, as a front end other than the walk
    // may ask.
    let written = raise(&storage, "alice", None, &passed, 1).expect("the core takes it");

    // Assert: M1 is a phase of the project, so the defeater is written
    // with it, and its hold recorded. It is past its deadline from the
    // start: no acceptance of it counts, and the review lists it as blocked.
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].label(), Label::Hold);
    assert!(text(&storage).contains("    until: M1\n"));
    let page = page(&storage, "alice");
    assert_eq!(node(&page, "late")["review"]["state"], "blocked");
    assert_eq!(
        node(&page, "late")["review"]["reasons"],
        serde_json::json!([{"cause": "until_expired", "until": "M1"}])
    );
}

#[test]
fn a_defeater_that_cannot_be_written_as_asked_writes_nothing() {
    let storage = project(2, ARGUMENT);
    let held = hold(&storage, "bob", "leaf", "not given", 1);
    let before = everything(&storage);
    let invalid = |raised: &Raise| -> String {
        let error = raise(&storage, "alice", None, raised, 2).expect_err("it is not written");
        assert_eq!(everything(&storage), before, "{raised:?} wrote something");
        match error {
            DecideError::Raise(RaiseError::Invalid { message }) => message,
            other => panic!("expected an invalid defeater, got {other}"),
        }
    };

    // An id that is taken, one that is no identifier, a phase that is none.
    let taken = invalid(&defeater("leaf", "doubt", "again"));
    assert!(taken.contains("doubt"), "{taken}");
    invalid(&defeater("leaf", "not an id", "text"));
    let phase = invalid(&Raise {
        until: Some("M9".to_owned()),
        ..defeater("leaf", "late", "text")
    });
    assert!(phase.contains("M9"), "{phase}");

    // A node that is not there, and a hold that is not.
    assert!(matches!(
        raise(
            &storage,
            "alice",
            None,
            &defeater("nowhere", "x", "text"),
            2
        ),
        Err(DecideError::UnknownTarget { .. })
    ));
    let other = hold(&reading_of(&storage), "bob", "root", "elsewhere", 3);
    assert!(matches!(
        raise(
            &storage,
            "alice",
            None,
            &Raise {
                from_hold: Some(other.id()),
                ..defeater("leaf", "x", "text")
            },
            2
        ),
        Err(DecideError::Refused(Refusal::NoSuchHold { .. }))
    ));
    // A node that no longer reads as it was shown.
    assert!(matches!(
        raise(
            &storage,
            "alice",
            Expected {
                view_hash: Some(held.view_hash()),
                side: Some(Side::Pro),
            },
            &defeater("root", "x", "text"),
            2
        ),
        Err(DecideError::Changed { .. })
    ));
    // A hash without the side it was shown on is half of what was shown.
    assert!(matches!(
        raise(
            &storage,
            "alice",
            Some(held.view_hash()),
            &defeater("leaf", "x", "text"),
            2
        ),
        Err(DecideError::Refused(Refusal::SideMissing { .. }))
    ));
    // And so is the side without the hash, also when it is the node's.
    assert!(matches!(
        raise(
            &storage,
            "alice",
            Expected {
                view_hash: None,
                side: Some(Side::Pro),
            },
            &defeater("leaf", "x", "text"),
            2
        ),
        Err(DecideError::Refused(Refusal::HashMissing { .. }))
    ));
    assert_eq!(everything(&storage), before);
}

#[test]
fn a_source_edited_after_it_was_read_stops_the_write_of_the_defeater_and_its_hold() {
    // Arrange: the project is read, and then the source gains a line.
    let storage = project(2, ARGUMENT);
    let argument = load_argument_with(Path::new(PROJECT), &storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: "alice",
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    storage.put(source(), format!("// edited meanwhile\n{ARGUMENT}"));
    let before = everything(&storage);

    // Act
    let error = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        None,
        Operation::Raise(defeater(
            "leaf",
            "leaf_is_assumed",
            "nothing shows that it is given",
        )),
        instant(1),
    )
    .expect_err("the write is conditional on the source as it was read");

    // Assert: neither the source nor a record is written.
    assert!(
        matches!(error, DecideError::Store(StoreError::Changed { .. })),
        "{error}"
    );
    assert_eq!(everything(&storage), before);
}

#[test]
fn a_defeater_handed_to_the_rules_without_the_project_is_refused_and_writes_nothing() {
    // Arrange
    let storage = project(2, ARGUMENT);
    let argument = load_argument_with(Path::new(PROJECT), &storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: "alice",
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let before = everything(&storage);

    // Act: the function of the rules, which is given the view and the
    // evidence alone, cannot write to the argument.
    let error = inka_core::recording::apply(
        &reviewer,
        &argument.view,
        &argument.evidence,
        None,
        Operation::Raise(defeater("leaf", "leaf_is_assumed", "text")),
        instant(1),
    )
    .expect_err("there is one function that applies an operation");

    // Assert
    assert!(
        matches!(error, DecideError::Raise(RaiseError::NeedsProject)),
        "{error}"
    );
    assert_eq!(everything(&storage), before);
}

#[test]
fn a_defeater_is_not_written_on_a_node_that_is_not_on_the_side_it_was_shown_on() {
    // Arrange: `doubt` is a counterclaim, on the con side; the reviewer was
    // shown a node of that name on the pro side.
    let storage = project(2, ARGUMENT);
    let argument = load_argument_with(Path::new(PROJECT), &storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: "alice",
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let before = everything(&storage);
    // What was shown is the hash and the side together.
    let node = argument.view.node("doubt").expect("the node");
    let hash = inka_core::hash::LocalView::of_node(&argument.view, node, None)
        .expect("a local view")
        .view_hash();
    let on = |side: Side| Expected {
        view_hash: Some(hash),
        side: Some(side),
    };
    let raised = || {
        Operation::Raise(defeater(
            "doubt",
            "answer",
            "it is as strong as the evidence",
        ))
    };

    // Act
    let error = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        on(Side::Pro),
        raised(),
        instant(1),
    )
    .expect_err("the node is on the other side");

    // Assert: answered as a node that changed; neither the source nor a
    // record is written. On the side it is on, the defeater is written.
    assert!(
        matches!(
            error,
            DecideError::SideChanged {
                shown: Side::Pro,
                current: Some(Side::Con),
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(everything(&storage), before);
    review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        on(Side::Con),
        raised(),
        instant(1),
    )
    .expect("the node is as it was shown");
}

#[test]
fn a_hold_is_turned_into_a_defeater_only_on_a_node_it_is_in_force_on() {
    // Arrange: bob holds the root, and nothing holds the leaf.
    let storage = project(2, ARGUMENT);
    let held = hold(&storage, "bob", "root", "too strong", 1);
    let before = everything(&storage);
    let from_the_hold = |on: &str| Raise {
        from_hold: Some(held.id()),
        ..defeater(on, "written_from_it", "the claim is too strong")
    };

    // Act: the hold is to be turned into a defeater on the leaf.
    let error = raise(&storage, "carol", None, &from_the_hold("leaf"), 2)
        .expect_err("the hold is not in force on the leaf");

    // Assert: refused, with where the hold is; the defeater is not written
    // on the leaf and the hold on the root is not released.
    assert!(
        matches!(
            &error,
            DecideError::Refused(Refusal::NotInForceOn { on, in_force_on, .. })
                if on == "leaf" && in_force_on == &["root"]
        ),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        format!(
            "the hold {} is not in force on `leaf`, it is in force on root: a hold is turned \
             into a defeater on a node it is in force on",
            held.id()
        )
    );
    assert_eq!(everything(&storage), before);

    // Act: the root is renamed, its text left alone. The hold is in force
    // on the node of the new name, though it is addressed to the old one.
    storage.put(
        source(),
        ARGUMENT.replace("objective root {", "objective top {"),
    );
    let written = raise(&storage, "carol", None, &from_the_hold("top"), 3)
        .expect("the hold is in force on the renamed node");

    // Assert: it converts there.
    assert_eq!(written.len(), 2);
    assert_eq!(written[1].label(), Label::Release);
    assert_eq!(written[1].re(), Some(held.id()));
    assert!(text(&storage).contains("    defeaters:\n        doubt,\n        written_from_it\n"));

    // A released hold is not turned into anything.
    let error = raise(
        &storage,
        "carol",
        None,
        &Raise {
            from_hold: Some(held.id()),
            ..defeater("top", "again", "text")
        },
        4,
    )
    .expect_err("the hold is released");
    assert!(
        matches!(error, DecideError::Refused(Refusal::AlreadyReleased { .. })),
        "{error}"
    );
}

#[test]
fn a_deadline_is_not_written_with_a_phase_name_the_grammar_does_not_take() {
    // Arrange: a phase the manifest takes and an `until:` cannot name.
    let storage = project(2, ARGUMENT);
    let manifest = Path::new(PROJECT).join("inka.toml");
    let text = String::from_utf8(storage.get(&manifest).expect("held")).expect("text");
    storage.put(
        &manifest,
        text.replace(
            "order = [\"M1\", \"M2\"]",
            "order = [\"M1\", \"M2\", \"phase three\"]",
        ),
    );
    assert!(inka_core::format::names_a_deadline("M2"));
    assert!(!inka_core::format::names_a_deadline("phase three"));
    assert!(!inka_core::format::names_a_deadline("M2 // later"));
    assert!(!inka_core::format::names_a_deadline(""));
    let before = everything(&storage);

    // Act
    let error = raise(
        &storage,
        "alice",
        None,
        &Raise {
            until: Some("phase three".to_owned()),
            ..defeater("leaf", "late", "text")
        },
        1,
    )
    .expect_err("the source could not be written");

    // Assert
    assert_eq!(
        error.to_string(),
        "the defeater is not written: `until:` cannot be written with the phase name `phase three`"
    );
    assert_eq!(everything(&storage), before);
}

#[test]
fn a_hold_turned_into_a_defeater_by_a_signed_session_is_signed_throughout() {
    // Arrange: bob holds the leaf; carol signs with her device.
    let storage = project(2, ARGUMENT);
    let held = hold(&storage, "bob", "leaf", "nothing shows that it is given", 1);
    let key = test_issuer::device_key(7);
    let certificate = Grant {
        reviewer: "carol",
        provider: Provider::GitHub,
        account: "1003",
        display_name: "Carol",
        valid_after: 0,
        valid_before: u64::MAX,
    }
    .issue(key.public_key(), &test_issuer::current());
    let device = Device::new(key, certificate, Issuers::shipped(), 0).expect("the device signs");

    // Act
    let written = raise_signed(
        &storage,
        "carol",
        Some(&device),
        None,
        &Raise {
            from_hold: Some(held.id()),
            ..defeater("leaf", "leaf_is_assumed", "nothing shows that it is given")
        },
        2,
    )
    .expect("the defeater is written");

    // Assert: the hold on the defeater and the release of bob's hold are
    // both carol's, signed, as written and as read back.
    assert_eq!(
        written.iter().map(Record::label).collect::<Vec<_>>(),
        [Label::Hold, Label::Release]
    );
    let own = |record: &Record| {
        record
            .signer()
            .is_some_and(|signer| signer.same_reviewer(device.signer()))
    };
    assert!(written.iter().all(own));
    let read = records::load_dir_to_record_with(
        &Path::new(PROJECT).join(records::RECORDS_DIR),
        &storage,
        Issuers::shipped(),
    )
    .expect("the store reads");
    let carol: Vec<&Record> = read
        .iter()
        .filter(|record| record.approver() == "carol")
        .collect();
    assert_eq!(carol.len(), 2);
    assert!(carol.into_iter().all(own));
}

#[test]
fn a_defeater_is_written_in_the_namespace_of_the_block_it_argues_against() {
    // Arrange: the root lists a block of `power`, which is in its own file.
    let storage = project(
        2,
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: power::bus\n}\n",
    );
    let power = Path::new(PROJECT)
        .join("argument")
        .join("power")
        .join("bus.inka");
    storage.put(
        power.clone(),
        "fiat bus {\n    ```\n    the bus holds\n    ```\n}\n",
    );

    // Act
    let written = raise(
        &storage,
        "alice",
        None,
        &defeater("power::bus", "sags", "the bus sags under load"),
        1,
    )
    .expect("the defeater is written");

    // Assert: written in the file of `power`, listed by its local id, and
    // held under its full id.
    let text = String::from_utf8(storage.get(&power).expect("held")).expect("the file is text");
    assert_eq!(
        text,
        "fiat bus {\n    ```\n    the bus holds\n    ```\n    defeaters: sags\n}\n\n\
         fiat sags {\n    ```\n    the bus sags under load\n    ```\n}\n"
    );
    assert_eq!(written[0].target().to_string(), "fiat:power::sags");
}

//! A node that comes to share the text of a hold after the hold was placed:
//! the hold stands on it by its text, and no record of it names the node
//! that lists it. A session finds the place and covers it with a hold of its
//! own (`spec.md`, Recording).
//!
//! The projects are held in memory.

use std::path::{Path, PathBuf};

use inka_core::argument::load_argument_with;
use inka_core::record::Timestamp;
use inka_core::record::v2::{Frontend, Label, Record, RecordId};
use inka_core::records;
use inka_core::review::{self, DecideError, Expected, Operation, Reviewer};
use inka_core::storage::{EntryKind, InMemory, ReadText};

const PROJECT: &str = "project";

const MANIFEST: &str = "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n";

/// The root rests on `left` and `right`; `left` on `leaf`, `right` on
/// `other` and, when `twin`, on a fiat of the same text as `leaf`.
fn argument(twin: bool) -> String {
    let right = if twin { "other, twin" } else { "other" };
    let mut text = format!(
        "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right\n}}\n\n\
         structure left {{\n    ```\n    the left half\n    ```\n    supporters: leaf\n}}\n\n\
         structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
         fiat leaf {{\n    ```\n    taken as given\n    ```\n}}\n\n\
         fiat other {{\n    ```\n    something else\n    ```\n}}\n"
    );
    if twin {
        text.push_str("\nfiat twin {\n    ```\n    taken as given\n    ```\n}\n");
    }
    text
}

fn source() -> PathBuf {
    Path::new(PROJECT).join("argument").join("a.inka")
}

fn project() -> InMemory {
    let storage = InMemory::new();
    storage.put(Path::new(PROJECT).join("inka.toml"), MANIFEST);
    storage.put(source(), argument(false));
    storage
}

fn files(storage: &InMemory, dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = storage.list(dir) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .flat_map(|entry| match entry.kind {
            EntryKind::Directory => files(storage, &entry.path),
            _ => vec![entry.path],
        })
        .collect()
}

/// A copy of what `storage` holds, read through a reader of its own.
fn reading_of(storage: &InMemory) -> InMemory {
    let copy = InMemory::new();
    for path in files(storage, Path::new(PROJECT)) {
        copy.put(&path, storage.get(&path).expect("held"));
    }
    copy
}

fn instant(second: u32) -> Timestamp {
    format!("2026-12-11T10:00:{second:02}Z")
        .parse()
        .expect("a valid timestamp")
}

/// Applies `operation` for `approver` on a reading of the project as it is
/// now, whose writes are then the project's.
fn apply(
    project: &InMemory,
    approver: &str,
    operation: Operation,
    second: u32,
) -> Result<Vec<Record>, DecideError> {
    let storage = &reading_of(project);
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let reviewer = Reviewer {
        storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend: Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let applied = review::apply(
        &reviewer,
        Path::new(PROJECT),
        &argument,
        Expected::default(),
        operation,
        instant(second),
    )
    .map(inka_core::records::Records::into_nodes);
    for path in files(storage, Path::new(PROJECT)) {
        project.put(&path, storage.get(&path).expect("held"));
    }
    applied
}

fn uncovered(storage: &InMemory) -> Vec<review::Uncovered> {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let recorded = records::load_with(
        &store,
        argument.view.format,
        &reading,
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the store reads");
    let ruling = inka_core::counting::HoldRuling::of(&argument, &recorded).expect("the holds read");
    review::uncovered(&ruling, recorded.on_nodes())
}

/// The page carol is given, as JSON.
fn page(storage: &InMemory) -> serde_json::Value {
    let reading = reading_of(storage);
    let argument = load_argument_with(Path::new(PROJECT), &reading).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let page = review::page(
        &argument,
        &store,
        &reading,
        Some("carol"),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
    serde_json::to_value(&page.snapshot).expect("a page serializes")
}

/// Who holds `id`, and with what comment, as the page has it.
fn holds_on(storage: &InMemory, id: &str) -> Vec<(String, String)> {
    let page = page(storage);
    let node = page["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == id)
        .unwrap_or_else(|| panic!("`{id}` is on the page"));
    node["holds"]
        .as_array()
        .map(|holds| {
            holds
                .iter()
                .map(|hold| {
                    (
                        hold["by"]["reviewer"]
                            .as_str()
                            .expect("an approver")
                            .to_owned(),
                        hold["comment"].as_str().expect("a comment").to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Bob's hold on the leaf, placed before the twin is written.
fn held_before_the_twin(storage: &InMemory) -> RecordId {
    let held = apply(
        storage,
        "bob",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("not given at all".to_owned()),
        },
        1,
    )
    .expect("a hold");
    assert_eq!(held.len(), 1, "the leaf has no twin yet");
    held[0].id()
}

#[test]
fn a_twin_written_after_a_hold_is_found_and_covered_by_a_hold_of_the_session() {
    // Arrange: bob's hold on the leaf; then a twin of the leaf is written
    // under `right`.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    assert_eq!(uncovered(&storage), []);
    storage.put(source(), argument(true));

    // Act: the twin is found, under the node that lists it.
    let found = uncovered(&storage);

    // Assert
    assert_eq!(
        found,
        [review::Uncovered {
            hold,
            kind: inka_core::view::Mode::Fiat,
            node: "twin".to_owned(),
            listers: vec!["structure:right".to_owned()],
            held_text: None,
        }]
    );

    // The page names it, as it names a defeater that is not registered.
    assert_eq!(
        page(&storage)["uncovered"],
        serde_json::json!([{
            "hold": hold.to_string(),
            "node": "fiat:twin",
            "listers": ["structure:right"],
        }])
    );

    // Act: a session of carol's covers it.
    let written = apply(&storage, "carol", Operation::Cover, 2).expect("covered");

    // Assert: one hold, carol's, addressed to the twin and naming its
    // lister, which says which hold it covers and where; nothing is left
    // to cover, and a second session writes nothing.
    assert_eq!(written.len(), 1);
    let cover = &written[0];
    assert_eq!(cover.label(), Label::Hold);
    assert_eq!(cover.approver(), "carol");
    assert_eq!(cover.target().to_string(), "fiat:twin");
    // Its ancestry is that of every node of its text: the twin's, and the
    // leaf's, so it is for both and reaches both their listers.
    for edge in [["right", "twin"], ["left", "leaf"]] {
        assert!(
            cover
                .ancestors()
                .iter()
                .any(|[from, to]| [from.as_str(), to.as_str()] == edge),
            "{edge:?}: {:?}",
            cover.ancestors()
        );
    }
    assert_eq!(
        cover.comment(),
        Some(format!("covers {hold} on structure:right").as_str())
    );
    assert_eq!(uncovered(&storage), []);
    assert_eq!(page(&storage)["uncovered"], serde_json::json!([]));
    assert_eq!(
        apply(&storage, "carol", Operation::Cover, 3).expect("nothing to cover"),
        []
    );
}

#[test]
fn a_covered_twin_that_is_then_removed_leaves_a_hold_on_the_node_that_listed_it() {
    // Arrange: the twin, covered by carol's session.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    storage.put(source(), argument(true));
    apply(&storage, "carol", Operation::Cover, 2).expect("covered");

    // Act: the twin is taken out of the source.
    storage.put(source(), argument(false));

    // Assert: a hold lands on `right`, which listed it: the one that covers
    // bob's. Bob's stays on the leaf.
    assert_eq!(
        holds_on(&storage, "right"),
        [(
            "carol".to_owned(),
            format!("covers {hold} on structure:right")
        )]
    );
    assert!(holds_on(&storage, "leaf").iter().any(|(by, _)| by == "bob"));
}

#[test]
fn an_uncovered_twin_that_is_removed_leaves_nothing_on_the_node_that_listed_it() {
    // The gap the session closes: without the cover, the hold lapses from
    // `right` without a trace.
    let storage = project();
    held_before_the_twin(&storage);
    storage.put(source(), argument(true));
    storage.put(source(), argument(false));
    assert_eq!(holds_on(&storage, "right"), []);
}

#[test]
fn releasing_the_covered_hold_leaves_the_hold_that_covers_it_in_force() {
    // Arrange: the twin, covered by carol's session.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    storage.put(source(), argument(true));
    apply(&storage, "carol", Operation::Cover, 2).expect("covered");

    // Act: bob releases his hold.
    apply(
        &storage,
        "bob",
        Operation::Release {
            hold,
            comment: Some("it is given now".to_owned()),
        },
        3,
    )
    .expect("a release");

    // Assert: carol's hold is one of its own: it stays in force on the
    // text, on the twin and on the leaf alike, until it is released.
    let covering = (
        "carol".to_owned(),
        format!("covers {hold} on structure:right"),
    );
    assert_eq!(holds_on(&storage, "twin"), std::slice::from_ref(&covering));
    assert_eq!(holds_on(&storage, "leaf"), [covering]);
    // Nothing is left to cover: carol's hold names the listers of both
    // nodes of its text, so a session writes no hold that covers hers.
    assert_eq!(uncovered(&storage), []);
    assert_eq!(
        apply(&storage, "dave", Operation::Cover, 4).expect("nothing to cover"),
        []
    );

    // And when the leaf is taken out, carol's hold lands on `left`, which
    // listed it, as bob's would have.
    storage.put(
        source(),
        argument(true)
            .replace("supporters: leaf", "supporters: other")
            .replace(
                "fiat leaf {\n    ```\n    taken as given\n    ```\n}\n\n",
                "",
            ),
    );
    assert_eq!(
        holds_on(&storage, "left"),
        [(
            "carol".to_owned(),
            format!("covers {hold} on structure:right")
        )]
    );
}

#[test]
fn a_hold_that_fails_the_overall_result_is_not_covered_in_its_place() {
    // Arrange: bob's hold on the leaf; then `left` is taken away, the root
    // is renamed, and the leaf is listed by `right` instead. Nothing the
    // hold recorded above the leaf is left: its branch is lost, and the
    // review asks about the hold before anything else.
    let storage = project();
    held_before_the_twin(&storage);
    storage.put(
        source(),
        argument(false)
            .replace("objective root", "objective top")
            .replace("supporters: left, right", "supporters: right")
            .replace("supporters: other", "supporters: other, leaf")
            .replace(
                "structure left {\n    ```\n    the left half\n    ```\n    supporters: leaf\n}\n\n",
                "",
            ),
    );

    // Act & Assert: no further hold is asked for beside it.
    assert_eq!(uncovered(&storage), []);
}

#[test]
fn a_hold_covering_a_nested_twin_keeps_the_place_above_the_held_node_covered_after_its_release() {
    // Arrange: the root rests on `upper`, which rests on `base`; bob holds
    // `upper`. Then `lower`, of the same text as `upper`, is put between
    // them: `upper` lists `lower`, which lists `base`. Both structures read
    // "the half" over one entry of "the half", so they share a hash, and
    // bob's hold stays on `upper`'s text.
    let storage = project();
    let nested = |lower: bool| {
        let middle = if lower {
            "structure upper {\n    ```\n    the half\n    ```\n    supporters: lower\n}\n\n\
             structure lower {\n    ```\n    the half\n    ```\n    supporters: base\n}\n\n"
        } else {
            "structure upper {\n    ```\n    the half\n    ```\n    supporters: base\n}\n\n"
        };
        format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: upper\n}}\n\n\
             {middle}fiat base {{\n    ```\n    the half\n    ```\n}}\n"
        )
    };
    storage.put(source(), nested(false));
    let hold = apply(
        &storage,
        "bob",
        Operation::Hold {
            target: "upper".to_owned(),
            comment: Some("not a half".to_owned()),
        },
        1,
    )
    .expect("a hold")[0]
        .id();
    storage.put(source(), nested(true));
    let found = uncovered(&storage);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].node, "lower");

    // Act: carol's session covers `lower`; then bob releases his hold.
    apply(&storage, "carol", Operation::Cover, 2).expect("covered");
    apply(
        &storage,
        "bob",
        Operation::Release {
            hold,
            comment: Some("it is a half".to_owned()),
        },
        3,
    )
    .expect("a release");

    // Assert: carol's hold records the edge from the root to `upper`, and
    // that place stays covered: no session has more to write.
    assert_eq!(uncovered(&storage), []);

    // And when `upper` is taken away, the root listing `lower` in its place,
    // carol's hold lands on the root, which listed `upper`.
    storage.put(
        source(),
        nested(true)
            .replace("supporters: upper", "supporters: lower")
            .replace(
                "structure upper {\n    ```\n    the half\n    ```\n    supporters: lower\n}\n\n",
                "",
            ),
    );
    assert!(
        holds_on(&storage, "root")
            .iter()
            .all(|(by, _)| by != "carol"),
        "the root lists a node of the text, so the hold is in force there and not on the root"
    );
}

#[test]
fn a_hold_covering_a_twin_two_steps_below_a_node_of_its_text_covers_that_node_as_well() {
    // Arrange: the root rests on `upper`, `upper` on `mid`, `mid` on
    // `lower`; `upper` and `lower` share a text, and bob holds `upper`
    // before `lower` is written. A hold covering `lower` names the root
    // above `upper` only through `mid`, which could stay when `upper` goes.
    let storage = project();
    let chain = |lower: bool| {
        let (mid, lower) = if lower {
            (
                "structure mid {\n    ```\n    the middle\n    ```\n    supporters: lower\n}\n\n",
                "structure lower {\n    ```\n    the half\n    ```\n    supporters: base\n}\n\n",
            )
        } else {
            (
                "structure mid {\n    ```\n    the middle\n    ```\n    supporters: base\n}\n\n",
                "",
            )
        };
        format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: upper\n}}\n\n\
             structure upper {{\n    ```\n    the half\n    ```\n    supporters: mid\n}}\n\n\
             {mid}{lower}fiat base {{\n    ```\n    the middle\n    ```\n}}\n"
        )
    };
    storage.put(source(), chain(false));
    let hold = apply(
        &storage,
        "bob",
        Operation::Hold {
            target: "upper".to_owned(),
            comment: Some("not a half".to_owned()),
        },
        1,
    )
    .expect("a hold")[0]
        .id();
    storage.put(source(), chain(true));
    assert_eq!(uncovered(&storage).len(), 1);

    // Act: carol's session covers `lower`, and bob releases his hold.
    apply(&storage, "carol", Operation::Cover, 2).expect("covered");
    apply(
        &storage,
        "bob",
        Operation::Release {
            hold,
            comment: Some("it is a half".to_owned()),
        },
        3,
    )
    .expect("a release");

    // Assert: the root's place above `upper` is asked about again: no hold
    // in force would land on the root if `upper` went and `mid` stayed.
    let found = uncovered(&storage);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].node, "upper");
    assert_eq!(found[0].listers, ["objective:root"]);
}

// --- A held node whose text changed, moved under another lister (#609) ----

/// The argument with the leaf's text edited, and the leaf listed by `right`
/// instead of `left`.
fn edited_and_moved() -> String {
    argument(false)
        .replace("taken as given", "taken as given, edited")
        .replace("supporters: leaf", "supporters: other")
        .replace(
            "supporters: other\n}\n\nfiat leaf",
            "supporters: other, leaf\n}\n\nfiat leaf",
        )
}

/// [`edited_and_moved`] with the leaf taken out.
fn edited_moved_and_removed() -> String {
    edited_and_moved()
        .replace("supporters: other, leaf", "supporters: other")
        .replace(
            "fiat leaf {\n    ```\n    taken as given, edited\n    ```\n}\n\n",
            "",
        )
}

fn the_hold(storage: &InMemory, id: RecordId) -> Record {
    let reading = reading_of(storage);
    let store = records::store_dir(Path::new(PROJECT), inka_core::manifest::Format::V2);
    let recorded = records::load_with(
        &store,
        inka_core::manifest::Format::V2,
        &reading,
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the store reads")
    .into_nodes();
    recorded
        .into_iter()
        .find(|record| record.id() == id)
        .expect("the hold is stored")
}

#[test]
fn a_held_node_edited_and_moved_under_another_lister_is_found_and_covered_with_the_held_text() {
    // Arrange: bob's hold on the leaf, then the leaf edited and moved from
    // `left` to `right`. The hold stands on the leaf by its id, and no
    // record of it names `right`.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    let bobs = the_hold(&storage, hold);
    storage.put(source(), edited_and_moved());

    // Act
    let found = uncovered(&storage);

    // Assert: the place is found, with the text of bob's hold.
    assert_eq!(
        found,
        [review::Uncovered {
            hold,
            kind: inka_core::view::Mode::Fiat,
            node: "leaf".to_owned(),
            listers: vec!["structure:right".to_owned()],
            held_text: Some((inka_core::view::Mode::Fiat, bobs.view_hash())),
        }]
    );
    assert_eq!(
        page(&storage)["uncovered"],
        serde_json::json!([{
            "hold": hold.to_string(),
            "node": "fiat:leaf",
            "listers": ["structure:right"],
        }])
    );

    // Act: carol's session covers it.
    let written = apply(&storage, "carol", Operation::Cover, 2).expect("covered");

    // Assert: one hold of carol's, addressed to the leaf with the text of
    // bob's hold, naming `right`; nothing is left to cover.
    assert_eq!(written.len(), 1);
    let cover = &written[0];
    assert_eq!(cover.approver(), "carol");
    assert_eq!(cover.target().to_string(), "fiat:leaf");
    assert_eq!(cover.view_hash(), bobs.view_hash());
    assert_eq!(
        cover.comment(),
        Some(format!("covers {hold} on structure:right").as_str())
    );
    assert!(
        cover
            .ancestors()
            .iter()
            .any(|[from, to]| from == "right" && to == "leaf")
    );
    assert_eq!(uncovered(&storage), []);
    assert_eq!(
        apply(&storage, "carol", Operation::Cover, 3).expect("nothing to cover"),
        []
    );

    // Act: the leaf is taken out.
    storage.put(source(), edited_moved_and_removed());

    // Assert: carol's hold lands on `right`, which listed the leaf last;
    // bob's stays on `left`, where it landed when the leaf moved away.
    assert_eq!(
        holds_on(&storage, "right"),
        [(
            "carol".to_owned(),
            format!("covers {hold} on structure:right")
        )]
    );
    assert!(holds_on(&storage, "left").iter().any(|(by, _)| by == "bob"));
}

#[test]
fn an_edited_and_moved_held_node_that_is_not_covered_and_then_removed_leaves_nothing_on_its_new_lister()
 {
    // The gap the session closes.
    let storage = project();
    held_before_the_twin(&storage);
    storage.put(source(), edited_and_moved());
    storage.put(source(), edited_moved_and_removed());
    assert_eq!(holds_on(&storage, "right"), []);
}

#[test]
fn a_hold_of_another_text_does_not_cover_the_place_of_a_hold_by_id() {
    // Arrange: bob's hold on the leaf; the leaf edited and moved under
    // `right`; then dave holds the leaf as it reads now, which records
    // `right`.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    storage.put(source(), edited_and_moved());
    apply(
        &storage,
        "dave",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("the edit is wrong too".to_owned()),
        },
        2,
    )
    .expect("a hold");

    // Act & Assert: dave's hold is of another text: bob's place under
    // `right` is still to be covered.
    let found = uncovered(&storage);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].hold, hold);
    assert_eq!(found[0].listers, ["structure:right"]);
}

#[test]
fn a_hold_by_id_whose_text_is_not_stored_is_told_of_and_not_covered() {
    // Arrange: bob's hold on the leaf, edited and moved; the stored view of
    // the text bob held is gone from the store.
    let storage = project();
    let hold = held_before_the_twin(&storage);
    let hash = the_hold(&storage, hold).view_hash().to_string();
    let hex = hash.rsplit(':').next().expect("a digest");
    storage.remove(
        &Path::new(PROJECT)
            .join("records")
            .join("views")
            .join(format!("{hex}.json")),
    );
    storage.put(source(), edited_and_moved());

    // Act: a session.
    let written = apply(&storage, "carol", Operation::Cover, 2).expect("nothing written");

    // Assert: nothing is written, and the place is still told of, on the
    // page too, which says that no session can cover it.
    assert_eq!(written, []);
    assert_eq!(uncovered(&storage).len(), 1);
    assert_eq!(
        page(&storage)["uncovered"],
        serde_json::json!([{
            "hold": hold.to_string(),
            "node": "fiat:leaf",
            "listers": ["structure:right"],
            "text_not_stored": true,
        }])
    );
}

#[test]
fn a_hold_by_id_that_fails_the_overall_result_is_not_covered() {
    // Arrange: bob's hold on the leaf; the leaf edited, `left` taken away
    // and the root renamed, and the leaf listed by `right`. Nothing bob's
    // hold recorded above the leaf is left: it fails the overall result.
    let storage = project();
    held_before_the_twin(&storage);
    storage.put(
        source(),
        edited_and_moved()
            .replace("objective root", "objective top")
            .replace("supporters: left, right", "supporters: right")
            .replace(
                "structure left {\n    ```\n    the left half\n    ```\n    supporters: other\n}\n\n",
                "",
            ),
    );

    // Act & Assert: the hold fails the overall result, and no further
    // hold is asked for beside it.
    assert_eq!(
        page(&storage)["failing_holds"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(uncovered(&storage), []);
}

#[test]
fn holds_of_two_texts_on_one_node_are_covered_by_a_hold_for_each_text() {
    // Arrange: bob holds the leaf; the leaf is edited and dave holds it as
    // it reads then; the leaf is edited again and moved under `right`.
    let storage = project();
    let bob = held_before_the_twin(&storage);
    storage.put(
        source(),
        argument(false).replace("taken as given", "taken as given, once"),
    );
    let dave = apply(
        &storage,
        "dave",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("still not given".to_owned()),
        },
        2,
    )
    .expect("a hold")[0]
        .id();
    storage.put(source(), edited_and_moved());

    // Act
    let written = apply(&storage, "carol", Operation::Cover, 3).expect("covered");

    // Assert: a hold for each text, each naming the hold of that text.
    let comments: Vec<&str> = written.iter().filter_map(Record::comment).collect();
    assert_eq!(
        comments,
        [
            format!("covers {bob} on structure:right"),
            format!("covers {dave} on structure:right"),
        ]
    );
    assert_ne!(written[0].view_hash(), written[1].view_hash());
    assert_eq!(uncovered(&storage), []);
}

#[test]
fn a_hold_by_id_is_covered_with_the_ancestry_of_a_node_that_keeps_the_held_text_too() {
    // Arrange: `keeper`, under `side`, has the leaf's text. Bob holds the
    // leaf, which writes a hold for each place; the leaf is then edited and
    // moved under `right`, while `keeper` keeps the held text.
    let storage = project();
    let three = |leaf: &str, left: &str, right: &str| {
        format!(
            "objective root {{\n    ```\n    the claim\n    ```\n    supporters: left, right, side\n}}\n\n\
             structure left {{\n    ```\n    the left half\n    ```\n    supporters: {left}\n}}\n\n\
             structure right {{\n    ```\n    the right half\n    ```\n    supporters: {right}\n}}\n\n\
             structure side {{\n    ```\n    the side\n    ```\n    supporters: keeper\n}}\n\n\
             fiat leaf {{\n    ```\n    {leaf}\n    ```\n}}\n\n\
             fiat other {{\n    ```\n    something else\n    ```\n}}\n\n\
             fiat keeper {{\n    ```\n    taken as given\n    ```\n}}\n"
        )
    };
    storage.put(source(), three("taken as given", "leaf", "other"));
    let held = apply(
        &storage,
        "bob",
        Operation::Hold {
            target: "leaf".to_owned(),
            comment: Some("not given at all".to_owned()),
        },
        1,
    )
    .expect("a hold");
    assert_eq!(held.len(), 2, "a hold for the leaf and for keeper");
    let on_leaf = held[0].id();
    storage.put(
        source(),
        three("taken as given, edited", "other", "other, leaf"),
    );

    // Act: carol's session covers the leaf's place under `right`.
    let written = apply(&storage, "carol", Operation::Cover, 2).expect("covered");

    // Assert: one hold, with the held text, recording the ancestry of the
    // leaf and of `keeper`, the other node of that text.
    assert_eq!(written.len(), 1, "{written:?}");
    let cover = &written[0];
    assert_eq!(cover.target().to_string(), "fiat:leaf");
    assert_eq!(cover.view_hash(), held[0].view_hash());
    for edge in [["right", "leaf"], ["side", "keeper"]] {
        assert!(
            cover
                .ancestors()
                .iter()
                .any(|[from, to]| [from.as_str(), to.as_str()] == edge),
            "{edge:?}: {:?}",
            cover.ancestors()
        );
    }

    // Act: bob releases both his holds, and `keeper` is taken out.
    for (second, hold) in (3..).zip(&held) {
        apply(
            &storage,
            "bob",
            Operation::Release {
                hold: hold.id(),
                comment: Some("given after all".to_owned()),
            },
            second,
        )
        .expect("a release");
    }
    storage.put(
        source(),
        three("taken as given, edited", "other", "other, leaf")
            .replace(
                "structure side {\n    ```\n    the side\n    ```\n    supporters: keeper\n}\n\n",
                "structure side {\n    ```\n    the side\n    ```\n    supporters: other\n}\n\n",
            )
            .replace(
                "\n\nfiat keeper {\n    ```\n    taken as given\n    ```\n}\n",
                "\n",
            ),
    );

    // Assert: carol's hold reaches `side`, which listed `keeper`.
    assert_eq!(
        holds_on(&storage, "side"),
        [(
            "carol".to_owned(),
            format!("covers {on_leaf} on structure:right")
        )]
    );
}

//! What an edit does to a v2 view hash, end to end from a project directory.
//!
//! `hash.rs` fixes this for v1. Under format 2 a node's local view also holds
//! its direct defeaters, so these fix the two promises that come with them:
//! hanging a counterclaim from a node asks for that node to be approved again
//! and no other, and rewording a counterclaim asks for it and the nodes that
//! list it, and stops there.

use std::collections::BTreeMap;
use std::fs;

use inka_core::argument::load_argument;
use inka_core::hash::{InterfaceHash, LocalView};

/// Stands in for a real evidence provider.
const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

/// Every node's view hash by id, for the argument in a project of `format`.
fn hashes(format: u8, argument: &str) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        format!(
            "[project]\nname = \"t\"\nformat = {format}\n\n\
             [phases]\norder = [\"M1\", \"M2\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n"
        ),
    )
    .expect("the manifest is written");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    fs::write(dir.path().join("argument/a.inka"), argument).expect("the argument is written");

    let argument = load_argument(dir.path())
        .unwrap_or_else(|rejected| panic!("the project should load: {:?}", rejected.diagnostics));
    let view = &argument.view;
    view.nodes
        .iter()
        .map(|node| {
            let hash = LocalView::of_node(view, node, Some(INTERFACE))
                .expect("a local view")
                .view_hash()
                .to_string();
            (node.id.clone(), hash)
        })
        .collect()
}

/// The ids whose hash differs between two arguments, or that only one has.
fn changed(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    let mut ids: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|id| before.get(*id) != after.get(*id))
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// An objective over a structure over a bind and a fiat, with one
/// counterclaim hung from the structure and an answer hung from that.
///
/// `root` lists `power`; `power` lists `checked` and `thermal` and is argued
/// against by `eclipse`; `eclipse` rests on `long_night` and is answered by
/// `battery_sized`.
const BASE: &str = "\
objective root {
    ```
    the satellite survives
    ```
    supporters: power
}

structure power {
    ```
    power holds
    ```
    supporters: checked, thermal
    defeaters: eclipse
}

bind checked {
    ```
    checked in CI
    ```
    test: \"tests/x.rs::y\"
}

fiat thermal {
    ```
    taken as given
    ```
}

structure eclipse {
    ```
    the eclipse is longer than the battery lasts
    ```
    supporters: long_night
    defeaters: battery_sized
}

fiat long_night {
    ```
    the longest eclipse lasts 35 minutes
    ```
}

fiat battery_sized {
    ```
    the battery is sized for 40 minutes
    ```
}

fiat doubt {
    ```
    the cells age faster than the model says
    ```
}
";

/// `BASE` with one piece of text replaced, which must be there once.
fn edited(from: &str, to: &str) -> String {
    assert_eq!(BASE.matches(from).count(), 1, "`{from}` should occur once");
    BASE.replace(from, to)
}

/// `BASE` is written so that `doubt` is listed nowhere: it is the block the
/// tests hang from somewhere. Listing it changes no text of its own.
fn base() -> BTreeMap<String, String> {
    hashes(2, BASE)
}

#[test]
fn adding_a_defeater_to_a_node_changes_that_node_only() {
    // Arrange & Act: each mode in turn gains `doubt` as a defeater.
    let cases = [
        (
            "root",
            edited(
                "supporters: power\n",
                "supporters: power\n    defeaters: doubt\n",
            ),
        ),
        (
            "power",
            edited(
                "defeaters: eclipse\n",
                "defeaters:\n        eclipse,\n        doubt\n",
            ),
        ),
        (
            "checked",
            edited(
                "test: \"tests/x.rs::y\"\n",
                "test: \"tests/x.rs::y\"\n    defeaters: doubt\n",
            ),
        ),
        (
            "thermal",
            edited(
                "    taken as given\n    ```\n",
                "    taken as given\n    ```\n    defeaters: doubt\n",
            ),
        ),
    ];

    for (node, argument) in cases {
        // Assert: the node that lists it, and nothing else — not the nodes
        // that list that node, and not the defeater, whose text is as it was.
        assert_eq!(changed(&base(), &hashes(2, &argument)), [node], "{node}");
    }
}

#[test]
fn adding_a_defeater_to_a_defeater_changes_that_defeater_only() {
    // Arrange & Act: `eclipse`, a defeater of `power`, gains a second answer.
    let argument = edited(
        "defeaters: battery_sized\n",
        "defeaters:\n        battery_sized,\n        doubt\n",
    );

    // Assert: `power`, which lists `eclipse`, keeps its hash, and so does
    // `root` above it.
    assert_eq!(changed(&base(), &hashes(2, &argument)), ["eclipse"]);
}

#[test]
fn editing_a_defeaters_text_changes_the_defeater_and_the_nodes_that_list_it() {
    // Arrange & Act: reword `eclipse`, which `power` lists as a defeater.
    let argument = edited(
        "the eclipse is longer than the battery lasts",
        "the eclipse outlasts the battery at the end of life",
    );

    // Assert: `root`, the parent of `power`, keeps its hash, and so do the
    // nodes `eclipse` lists.
    assert_eq!(
        changed(&base(), &hashes(2, &argument)),
        ["eclipse", "power"]
    );
}

#[test]
fn editing_a_defeater_of_a_defeater_stops_at_the_defeater_that_lists_it() {
    // Arrange & Act: reword `battery_sized`, the answer to `eclipse`.
    let argument = edited(
        "the battery is sized for 40 minutes",
        "the battery is sized for 45 minutes",
    );

    // Assert: not `power`, two lists up.
    assert_eq!(
        changed(&base(), &hashes(2, &argument)),
        ["battery_sized", "eclipse"]
    );
}

#[test]
fn a_comment_on_the_defeaters_property_or_on_an_entry_changes_the_node_that_lists() {
    // Arrange & Act
    let on_property = edited(
        "    defeaters: eclipse\n",
        "    // what argues against it\n    defeaters: eclipse\n",
    );
    let on_entry = edited(
        "    defeaters: eclipse\n",
        "    defeaters:\n        // raised at the review\n        eclipse\n",
    );

    // Assert: a comment is content of the node it is written on.
    let on_property = hashes(2, &on_property);
    let on_entry = hashes(2, &on_entry);
    assert_eq!(changed(&base(), &on_property), ["power"]);
    assert_eq!(changed(&base(), &on_entry), ["power"]);
    // The two anchors are told apart.
    assert_ne!(on_property["power"], on_entry["power"]);
}

#[test]
fn renaming_a_defeater_and_reordering_the_list_change_nothing() {
    // Arrange: `eclipse` answered by two blocks, in one order and the other,
    // and the same with one of them renamed.
    let two = edited(
        "defeaters: battery_sized\n",
        "defeaters:\n        battery_sized,\n        doubt\n",
    );
    let reordered = two.replace(
        "        battery_sized,\n        doubt\n",
        "        doubt,\n        battery_sized\n",
    );
    let renamed = two.replace("doubt", "ageing");
    assert_ne!(two, reordered);

    // Act
    let two = hashes(2, &two);
    let reordered = hashes(2, &reordered);
    let renamed = hashes(2, &renamed);

    // Assert: ids and the order of a list are filing, not contract.
    assert_eq!(changed(&two, &reordered), [] as [&str; 0]);
    assert_eq!(two["eclipse"], renamed["eclipse"]);
    assert_eq!(two["doubt"], renamed["ageing"]);
}

#[test]
fn listing_a_block_as_a_supporter_or_as_a_defeater_is_not_the_same_view() {
    // Arrange & Act: `thermal` lists nothing in `BASE`; `power` lists
    // `thermal` as a supporter. Move it to the other list.
    let moved = edited(
        "    supporters: checked, thermal\n    defeaters: eclipse\n",
        "    supporters: checked\n    defeaters: eclipse, thermal\n",
    );

    // Assert: `power` changes, and `thermal` does not although it is now on
    // the con side — the side of a node is not hashed.
    assert_eq!(changed(&base(), &hashes(2, &moved)), ["power"]);
}

#[test]
fn a_project_of_format_1_keeps_the_v1_hash_and_format_2_shares_none_of_it() {
    // Arrange: an argument both formats accept, so one without defeaters.
    let argument = "\
objective root {
    ```
    the satellite survives
    ```
    // one per hazard
    supporters: checked, thermal
}

bind checked {
    ```
    checked in CI
    ```
    test: \"tests/x.rs::y\"
}

fiat thermal {
    ```
    taken as given
    ```
    until: M2
}
";

    // Act
    let v1 = hashes(1, argument);
    let v2 = hashes(2, argument);

    // Assert: under format 1 the fiat hashes as the v1 layout says — the
    // value below is SHA-256 over `field("inka:fiat:v1") ‖ field("taken as
    // given") ‖ list(["until:M2"]) ‖ list([])`, worked out apart from inka.
    assert_eq!(
        v1["thermal"],
        "sha256:a9bb10ab777a365970902eacbf50e86a04d418506feb075a42c7aa6c84ad975f"
    );
    assert_eq!(changed(&v1, &v2).len(), 3, "every node hashes differently");
}

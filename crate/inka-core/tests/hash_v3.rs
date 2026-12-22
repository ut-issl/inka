//! What an edit of the tags does to a v3 view hash, end to end from a
//! project directory.
//!
//! A policy selects nodes by tag, so in format 3 the tags of a node are part
//! of what an acceptance of it covers. These fix the promises that come with
//! that: retagging a node asks for that node to be accepted again and no
//! other, and two nodes that differ in their tags only are two contracts.

use std::collections::BTreeMap;
use std::fs;

use inka_core::argument::load_argument;
use inka_core::hash::{InterfaceHash, LocalView};

/// Stands in for a real evidence provider.
const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

/// Every node's view hash by id, for the argument in a project.
fn hashes(argument: &str) -> BTreeMap<String, String> {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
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

/// An objective over a structure over a bind and a fiat, with a
/// counterclaim hung from the structure. `power` carries two tags and
/// `thermal` one.
const BASE: &str = "\
objective root {
    ```
    the satellite survives
    ```
    supporters: power
}

structure power #eps #safety {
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

fiat thermal #thermal {
    ```
    taken as given
    ```
}

fiat eclipse {
    ```
    the eclipse is longer than the battery lasts
    ```
}
";

/// `BASE` with one piece of text replaced, which must be there once.
fn edited(from: &str, to: &str) -> String {
    assert_eq!(BASE.matches(from).count(), 1, "`{from}` should occur once");
    BASE.replace(from, to)
}

#[test]
fn adding_a_tag_changes_the_hash_of_that_node_only() {
    // Arrange
    let before = hashes(BASE);

    // Act: `checked` is listed by `power`, and `eclipse` argues against it.
    let on_a_supporter = hashes(&edited("bind checked {", "bind checked #ci {"));
    let on_a_defeater = hashes(&edited("fiat eclipse {", "fiat eclipse #eps {"));

    // Assert
    assert_eq!(changed(&before, &on_a_supporter), ["checked"]);
    assert_eq!(changed(&before, &on_a_defeater), ["eclipse"]);
}

#[test]
fn removing_a_tag_changes_the_hash_of_that_node_only() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let one_of_two = hashes(&edited("power #eps #safety {", "power #eps {"));
    let the_only_one = hashes(&edited("thermal #thermal {", "thermal {"));

    // Assert
    assert_eq!(changed(&before, &one_of_two), ["power"]);
    assert_eq!(changed(&before, &the_only_one), ["thermal"]);
}

#[test]
fn changing_a_tag_changes_the_hash_of_that_node_only() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let after = hashes(&edited("power #eps #safety {", "power #eps #mission {"));

    // Assert
    assert_eq!(changed(&before, &after), ["power"]);
}

#[test]
fn reordering_the_tags_changes_nothing() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let after = hashes(&edited("power #eps #safety {", "power #safety #eps {"));

    // Assert
    assert_eq!(changed(&before, &after), Vec::<String>::new());
}

#[test]
fn two_nodes_with_the_same_text_and_different_tags_have_different_hashes() {
    // Arrange
    let argument = "\
objective root {
    ```
    the bus is powered
    ```
    supporters: bus, backup, plain
}

fiat bus #eps {
    ```
    the bus voltage stays within its range
    ```
}

fiat backup #thermal {
    ```
    the bus voltage stays within its range
    ```
}

fiat plain {
    ```
    the bus voltage stays within its range
    ```
}
";

    // Act
    let hashes = hashes(argument);

    // Assert
    assert_ne!(hashes["bus"], hashes["backup"]);
    assert_ne!(hashes["bus"], hashes["plain"]);
    assert_ne!(hashes["backup"], hashes["plain"]);
}

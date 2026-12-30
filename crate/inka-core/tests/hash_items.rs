//! What the terms, figures and tables a node reaches do to its view hash,
//! to its stored view and to its acceptances, end to end from a project
//! directory (`spec.md`, Hashing → Items).
//!
//! An item is contract content of every node whose description refers to
//! it, directly or through the bodies of other items: its display name, its
//! body, the comment on it and its image are in the hash of each of them,
//! and of no other node. Its id and its tags are in no hash.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use inka_core::argument::load_argument;
use inka_core::graph::Graph;
use inka_core::hash::{
    ImageHash, InterfaceHash, InvalidItems, ItemContract, LocalView, StoredView, StoredViewError,
};
use inka_core::items::Items;
use inka_core::local::LocalContent;
use inka_core::project::load_project;
use inka_core::view::{ArgumentView, ItemKind};
use sha2::Digest as _;

mod common;
use common::project::{Project, block, fiat, good};

/// Stands in for a real evidence provider.
const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

const SVG: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";
const OTHER_SVG: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"2\" height=\"2\"/></svg>";

/// `root` lists `uses`, which refers to the term `rw`, whose body refers to
/// the figure `layout`, and `plain`, which refers to nothing. `other` refers
/// to the table `budget`.
const BASE: &str = "\
objective root {
    ```
    the satellite points
    ```
    supporters: uses, plain, other
}

fiat uses {
    ```
    each {@rw} keeps its margin
    ```
}

fiat plain {
    ```
    taken as given
    ```
}

bind other {
    ```
    the {@budget} closes
    ```
    test: \"t::passes\"
}

// As the supplier names it.
term rw #aocs {
    ```
    A flywheel, mounted as in {@layout}.
    ```
    // The name a reader sees.
    name: \"reaction wheel\"
}

figure layout {
    ```
    The pyramid layout.
    ```
    name: \"Figure 1\"
    file: \"figures/layout.svg\"
}

table budget {
    ```
    | wheel | margin |
    ```
    name: \"momentum budget\"
}
";

/// A project directory with `argument` as its one argument file and
/// `image` as the file of the figure.
fn project(argument: &str, image: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    )
    .expect("the manifest is written");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    fs::create_dir(dir.path().join("figures")).expect("the figures directory is created");
    fs::write(dir.path().join("argument/a.inka"), argument).expect("the argument is written");
    fs::write(dir.path().join("figures/layout.svg"), image).expect("the image is written");
    dir
}

fn view_of(dir: &Path) -> ArgumentView {
    load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project should load: {:?}", rejected.diagnostics))
        .view
}

fn local<'a>(view: &'a ArgumentView, id: &str) -> LocalView<'a> {
    let node = view.node(id).expect("the node is defined");
    LocalView::of_node(view, node, Some(INTERFACE)).expect("a local view")
}

/// Every node's view hash by id, for `argument` with `image`.
fn hashes_with(argument: &str, image: &str) -> BTreeMap<String, String> {
    let dir = project(argument, image);
    let view = view_of(dir.path());
    view.nodes
        .iter()
        .map(|node| {
            (
                node.id.clone(),
                local(&view, &node.id).view_hash().to_string(),
            )
        })
        .collect()
}

fn hashes(argument: &str) -> BTreeMap<String, String> {
    hashes_with(argument, SVG)
}

/// The ids whose hash differs between two arguments.
fn changed(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    before
        .keys()
        .filter(|id| before.get(*id) != after.get(*id))
        .cloned()
        .collect()
}

/// `BASE` with one piece of text replaced, which must be there once.
fn edited(from: &str, to: &str) -> String {
    assert_eq!(BASE.matches(from).count(), 1, "`{from}` should occur once");
    BASE.replace(from, to)
}

// --- The hash ----------------------------------------------------------------

#[test]
fn a_node_that_refers_to_no_item_keeps_the_hash_it_has_without_items() {
    // Arrange: the same blocks, with the references written out as their
    // display names and no item defined.
    let without = "\
objective root {
    ```
    the satellite points
    ```
    supporters: uses, plain, other
}

fiat uses {
    ```
    each reaction wheel keeps its margin
    ```
}

fiat plain {
    ```
    taken as given
    ```
}

bind other {
    ```
    the momentum budget closes
    ```
    test: \"t::passes\"
}
";

    // Act
    let with = hashes(BASE);
    let without = hashes(without);

    // Assert: the nodes that refer to an item have another hash; `plain`,
    // and `root`, which only lists them, keep theirs.
    assert_eq!(changed(&without, &with), ["other", "uses"]);
}

#[test]
fn the_body_the_comment_and_the_image_of_an_item_are_in_the_hash_of_what_reaches_it() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let body = hashes(&edited("A flywheel, mounted", "A wheel, mounted"));
    let comment = hashes(&edited("// As the supplier names it.", "// As we name it."));
    let no_comment = hashes(&edited("// As the supplier names it.\n", ""));
    let image = hashes_with(BASE, OTHER_SVG);
    let caption = hashes(&edited(
        "The pyramid layout.",
        "The pyramid layout of four.",
    ));
    let table = hashes(&edited("| wheel | margin |", "| wheel | margin | unit |"));

    // Assert: the node that refers to the item, directly or through the
    // body of another, and no other: not the node that lists it.
    assert_eq!(changed(&before, &body), ["uses"]);
    assert_eq!(changed(&before, &comment), ["uses"]);
    assert_eq!(changed(&before, &no_comment), ["uses"]);
    assert_eq!(changed(&before, &image), ["uses"]);
    assert_eq!(changed(&before, &caption), ["uses"]);
    assert_eq!(changed(&before, &table), ["other"]);
}

#[test]
fn the_display_name_of_an_item_is_in_the_hash_and_in_every_description_it_expands_in() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let direct = hashes(&edited("name: \"reaction wheel\"", "name: \"wheel\""));
    let through = hashes(&edited("name: \"Figure 1\"", "name: \"Figure 2\""));

    // Assert: the description of `uses` reads differently, so the node
    // that lists it changes too; the name of the figure is in the body of
    // the term only, which `uses` reaches and `root` does not.
    assert_eq!(changed(&before, &direct), ["root", "uses"]);
    assert_eq!(changed(&before, &through), ["uses"]);
}

#[test]
fn the_id_the_tags_and_the_property_comments_of_an_item_are_in_no_hash() {
    // Arrange
    let before = hashes(BASE);

    // Act
    let renamed = hashes(
        &BASE
            .replace("term rw ", "term wheel ")
            .replace("{@rw}", "{@wheel}"),
    );
    let retagged = hashes(&edited("term rw #aocs {", "term rw #gnc #wheel {"));
    let untagged = hashes(&edited("term rw #aocs {", "term rw {"));
    let name_comment = hashes(&edited("// The name a reader sees.", "// Another note."));
    let moved = hashes(&edited(
        "file: \"figures/layout.svg\"",
        "file: \"figures/../figures/layout.svg\"",
    ));

    // Assert
    assert_eq!(changed(&before, &renamed), Vec::<String>::new());
    assert_eq!(changed(&before, &retagged), Vec::<String>::new());
    assert_eq!(changed(&before, &untagged), Vec::<String>::new());
    assert_eq!(changed(&before, &name_comment), Vec::<String>::new());
    assert_eq!(changed(&before, &moved), Vec::<String>::new());
}

#[test]
fn two_items_of_one_display_name_do_not_change_places_unseen() {
    // Arrange: two terms named alike, and a node that refers to one and
    // then the other.
    let argument = |first: &str, second: &str| {
        format!(
            "objective root {{\n```\nthe claim\n```\nsupporters: leaf\n}}\n\n\
             fiat leaf {{\n```\n{{@{first}}} and {{@{second}}}\n```\n}}\n\n\
             term flight {{\n```\nOf the flight unit.\n```\nname: \"the wheel\"\n}}\n\n\
             term spare {{\n```\nKept as a spare.\n```\nname: \"the wheel\"\n}}\n"
        )
    };

    // Act
    let one = hashes(&argument("flight", "spare"));
    let other = hashes(&argument("spare", "flight"));

    // Assert: the description is the same text, so `root` keeps its hash.
    assert_eq!(changed(&one, &other), ["leaf"]);
}

#[test]
fn the_view_numbers_the_items_as_the_walk_of_the_project_does() {
    // Arrange
    let dir = project(BASE, SVG);
    let loaded = load_project(dir.path()).result.expect("the project loads");
    let graph = Graph::build(&loaded.blocks).expect("the graph builds");
    let view = ArgumentView::of_project(&loaded, &graph);
    let items = Items::new(&loaded.items);

    for block in &loaded.blocks {
        // Act
        let common = block.common();
        let of_project: Vec<&str> = items
            .reached(&common.description)
            .iter()
            .map(|item| item.id.value.as_str())
            .collect();
        let node = view.node(&common.id.value).expect("the node is projected");
        let of_view: Vec<&str> = view
            .reached(&node.references)
            .iter()
            .map(|item| item.id.as_str())
            .collect();

        // Assert
        assert_eq!(of_view, of_project, "{}", common.id.value);
    }
    let uses = view.node("uses").expect("the node is projected");
    let reached: Vec<&str> = view
        .reached(&uses.references)
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(reached, ["rw", "layout"]);
}

// --- The stored view ------------------------------------------------------------

#[test]
fn a_stored_view_holds_the_item_table_and_the_positions_and_hashes_to_its_name() {
    // Arrange
    let dir = project(BASE, SVG);
    let view = view_of(dir.path());
    let uses = local(&view, "uses");

    // Act
    let stored = uses.stored();
    let json = serde_json::to_value(&stored).expect("a stored view is JSON");
    let read: StoredView = serde_json::from_value(json.clone()).expect("it reads back");

    // Assert: for the figure the digest of its image, not the image.
    let digest: [u8; 32] = sha2::Sha256::digest(SVG.as_bytes()).into();
    assert_eq!(
        json["items"],
        serde_json::json!([
            {
                "kind": "term",
                "name": "reaction wheel",
                "body": "A flywheel, mounted as in Figure 1.",
                "comment": "As the supplier names it.",
                "image_hash": null,
                "references": [1],
            },
            {
                "kind": "figure",
                "name": "Figure 1",
                "body": "The pyramid layout.",
                "comment": null,
                "image_hash": ImageHash::from_bytes(digest).to_string(),
                "references": [],
            },
        ])
    );
    assert_eq!(json["references"], serde_json::json!([0]));
    assert!(!json.to_string().contains("<svg"));
    assert_eq!(read.view_hash(), Ok(uses.view_hash()));
}

#[test]
fn a_stored_view_of_a_node_without_items_has_both_keys_empty() {
    // Arrange
    let dir = project(BASE, SVG);
    let view = view_of(dir.path());

    // Act
    let json = serde_json::to_value(local(&view, "plain").stored()).expect("JSON");

    // Assert
    assert_eq!(json["items"], serde_json::json!([]));
    assert_eq!(json["references"], serde_json::json!([]));
}

#[test]
fn a_file_without_the_keys_of_the_items_is_not_a_stored_view() {
    // Arrange
    let dir = project(BASE, SVG);
    let view = view_of(dir.path());
    let whole = serde_json::to_value(local(&view, "plain").stored()).expect("JSON");

    for key in ["items", "references"] {
        // Act
        let mut without = whole.clone();
        without
            .as_object_mut()
            .expect("a stored view is an object")
            .remove(key);
        let read = serde_json::from_value::<StoredView>(without);

        // Assert
        let error = read.expect_err("the key is required").to_string();
        assert!(error.contains(&format!("missing field `{key}`")), "{error}");
    }
}

fn term(references: Vec<usize>) -> ItemContract<'static> {
    ItemContract {
        kind: ItemKind::Term,
        name: "a term",
        body: "its body",
        comment: "",
        image: None,
        references,
    }
}

#[test]
fn an_item_table_that_is_not_the_one_of_a_walk_is_refused() {
    // Arrange
    let with = |table, references| LocalView::fiat("x", None).with_items(table, references);
    let figure = |image| ItemContract {
        kind: ItemKind::Figure,
        image,
        ..term(Vec::new())
    };
    let digest = Some(ImageHash::from_bytes([7; 32]));

    // Act & Assert
    assert!(with(vec![term(vec![1]), term(Vec::new())], vec![0, 1, 0]).is_ok());
    assert_eq!(
        with(vec![term(Vec::new())], vec![1]).expect_err("outside the table"),
        InvalidItems::OutOfRange {
            position: 1,
            len: 1
        }
    );
    assert_eq!(
        with(vec![term(Vec::new()), term(Vec::new())], vec![1, 0]).expect_err("out of order"),
        InvalidItems::OutOfOrder(1)
    );
    assert_eq!(
        with(vec![term(Vec::new()), term(Vec::new())], vec![0]).expect_err("not reached"),
        InvalidItems::Unreached(1)
    );
    assert_eq!(
        with(vec![figure(None)], vec![0]).expect_err("no image"),
        InvalidItems::FigureWithoutImage(0)
    );
    assert_eq!(
        with(
            vec![ItemContract {
                image: digest,
                ..term(Vec::new())
            }],
            vec![0]
        )
        .expect_err("an image on a term"),
        InvalidItems::ImageWithoutFigure(0)
    );
    assert!(with(vec![figure(digest)], vec![0]).is_ok());
}

#[test]
fn a_stored_view_whose_item_table_is_not_the_one_of_a_walk_has_no_hash() {
    // Arrange: the stored view of `uses`, with its description referring
    // to the second entry first.
    let dir = project(BASE, SVG);
    let view = view_of(dir.path());
    let mut stored = local(&view, "uses").stored();
    stored.references = vec![1];

    // Act
    let hash = stored.view_hash();

    // Assert
    assert_eq!(
        hash,
        Err(StoredViewError::Items(InvalidItems::OutOfOrder(1)))
    );
}

// --- The local view ---------------------------------------------------------------

#[test]
fn the_local_view_of_a_target_holds_the_items_it_reaches() {
    // Arrange
    let dir = project(BASE, SVG);
    let argument = load_argument(dir.path()).expect("the project loads");
    let view = &argument.view;

    // Act
    let uses = LocalContent::of(
        view,
        &argument.evidence,
        view.node("uses").expect("defined"),
    );
    let plain = LocalContent::of(
        view,
        &argument.evidence,
        view.node("plain").expect("defined"),
    );
    let root = LocalContent::of(
        view,
        &argument.evidence,
        view.node("root").expect("defined"),
    );

    // Assert: the table in the order of the hash, each item with its id,
    // and the figure with where its image is and what it hashes to.
    let digest: [u8; 32] = sha2::Sha256::digest(SVG.as_bytes()).into();
    assert_eq!(
        serde_json::to_value(&uses.items).expect("JSON"),
        serde_json::json!([
            {
                "id": "rw",
                "kind": "term",
                "name": "reaction wheel",
                "body": "A flywheel, mounted as in Figure 1.",
                "pieces": [{ "kind": "text", "text": "A flywheel, mounted as in Figure 1." }],
                "comment": "As the supplier names it.",
                "figure": null,
                "references": [1],
            },
            {
                "id": "layout",
                "kind": "figure",
                "name": "Figure 1",
                "body": "The pyramid layout.",
                "pieces": [{ "kind": "text", "text": "The pyramid layout." }],
                "comment": null,
                "figure": {
                    "path": "figures/layout.svg",
                    "media_type": "image/svg+xml",
                    "digest": ImageHash::from_bytes(digest).to_string(),
                },
                "references": [],
            },
        ])
    );
    assert_eq!(uses.references, [0]);
    assert_eq!(uses.description, "each reaction wheel keeps its margin");
    // A node shows the items its own description reaches, not those of the
    // nodes it lists.
    assert_eq!(plain.items, []);
    assert_eq!(root.items, []);
    assert_eq!(root.references, Vec::<u32>::new());
}

// --- Acceptances -------------------------------------------------------------------

/// The blocks of a project whose `uses` refers to the term `rw`, whose body
/// refers to the term `inner`; `plain` refers to nothing.
fn blocks(name: &str, body: &str, comment: &str, header: &str, inner: &str) -> Vec<String> {
    vec![
        block("objective", "root", "the claim", &["uses", "plain"], &[]),
        fiat("uses", "each {@rw} keeps its margin"),
        fiat("plain", "taken as given"),
        format!("{comment}{header} {{\n    ```\n    {body}\n    ```\n    name: \"{name}\"\n}}\n\n"),
        format!("term inner {{\n    ```\n    {inner}\n    ```\n    name: \"flywheel\"\n}}\n\n"),
    ]
}

const NAME: &str = "reaction wheel";
const BODY: &str = "A {@inner} with its electronics.";
const HEADER: &str = "term rw #aocs";
const INNER: &str = "A wheel that stores angular momentum.";

/// A project with every node accepted, then rewritten as `after`: the nodes
/// that are still in a good state.
fn good_after(after: &[String]) -> Vec<String> {
    let mut project = Project::new(&blocks(NAME, BODY, "", HEADER, INNER));
    project.accept_all("alice");
    assert_eq!(good(&project.evaluate()), ["plain", "root", "uses"]);
    project.write(after);
    good(&project.evaluate())
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_change_of_an_item_makes_the_acceptances_of_what_reaches_it_stale() {
    // Act: the display name, the body and the comment of the item the node
    // refers to, and the body of the item that one refers to.
    let name = good_after(&blocks("wheel", BODY, "", HEADER, INNER));
    let body = good_after(&blocks(
        NAME,
        "A {@inner} and its electronics.",
        "",
        HEADER,
        INNER,
    ));
    let comment = good_after(&blocks(NAME, BODY, "// As we name it.\n", HEADER, INNER));
    let through = good_after(&blocks(NAME, BODY, "", HEADER, "A wheel."));

    // Assert: `uses` is to be accepted again, and with it `root` is no
    // longer established. A new display name changes the description of
    // `uses`, which `root` lists, so the acceptance of `root` is stale too;
    // `plain` reaches no item and keeps its acceptance throughout.
    assert_eq!(name, ["plain"]);
    assert_eq!(body, ["plain"]);
    assert_eq!(comment, ["plain"]);
    assert_eq!(through, ["plain"]);
}

#[test]
fn only_the_node_that_reaches_a_changed_item_is_accepted_again() {
    // Arrange
    let mut project = Project::new(&blocks(NAME, BODY, "", HEADER, INNER));
    project.accept_all("alice");

    // Act: the body of the item changes, and `uses` alone is accepted again.
    project.write(&blocks(NAME, BODY, "", HEADER, "A wheel."));
    let stale = good(&project.evaluate())
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    project.accept("alice", "uses");

    // Assert: the acceptance of `root` still counts — its hash holds the
    // description of `uses`, which reads as it did.
    assert_eq!(stale, ["plain"]);
    assert_eq!(good(&project.evaluate()), ["plain", "root", "uses"]);
}

#[test]
fn a_change_of_the_image_of_a_figure_makes_the_acceptances_of_what_reaches_it_stale() {
    // Arrange: `uses` refers to a figure.
    let argument = vec![
        block("objective", "root", "the claim", &["uses", "plain"], &[]),
        fiat("uses", "laid out as in {@layout}"),
        fiat("plain", "taken as given"),
        "figure layout {\n    ```\n    The layout.\n    ```\n    name: \"Figure 1\"\n    \
         file: \"layout.svg\"\n}\n\n"
            .to_owned(),
    ];
    let mut project = Project::new(&argument[..3]);
    fs::write(project.dir.path().join("layout.svg"), SVG).expect("the image is written");
    project.write(&argument);
    project.accept_all("alice");
    let before = good(&project.evaluate())
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();

    // Act: the bytes of the file change, and nothing of the argument.
    fs::write(project.dir.path().join("layout.svg"), OTHER_SVG).expect("the image is written");

    // Assert
    assert_eq!(before, ["plain", "root", "uses"]);
    assert_eq!(good(&project.evaluate()), ["plain"]);
}

#[test]
fn renaming_an_item_or_changing_its_tags_leaves_every_acceptance() {
    // Act
    let renamed: Vec<String> = blocks(NAME, BODY, "", "term wheel #aocs", INNER)
        .into_iter()
        .map(|text| text.replace("{@rw}", "{@wheel}"))
        .collect();
    let renamed = good_after(&renamed);
    let retagged = good_after(&blocks(NAME, BODY, "", "term rw #gnc #wheel", INNER));
    let untagged = good_after(&blocks(NAME, BODY, "", "term rw", INNER));

    // Assert
    assert_eq!(renamed, ["plain", "root", "uses"]);
    assert_eq!(retagged, ["plain", "root", "uses"]);
    assert_eq!(untagged, ["plain", "root", "uses"]);
}

// --- What a review shows of a change ---------------------------------------------------

/// The node `id` on the page of `reviewer`.
fn node_seen_by(project: &Project, reviewer: &str, id: &str) -> inka_core::wire::NodeData {
    let page = inka_core::wire::page(
        project.dir.path(),
        Some(reviewer),
        inka_core::identity::Issuers::shipped(),
    );
    let inka_core::wire::Page::Argument(snapshot) = page else {
        panic!("the project presents: {page:?}");
    };
    snapshot
        .nodes
        .into_iter()
        .find(|node| node.id == id)
        .expect("the node is on the page")
}

#[test]
fn a_review_shows_that_the_items_changed_since_the_node_was_accepted() {
    // Arrange: alice accepts every node, and the body of the item `uses`
    // reaches through `rw` changes.
    let mut project = Project::new(&blocks(NAME, BODY, "", HEADER, INNER));
    project.accept_all("alice");
    project.write(&blocks(NAME, BODY, "", HEADER, "A wheel."));

    // Act
    let uses = node_seen_by(&project, "alice", "uses");
    let plain = node_seen_by(&project, "alice", "plain");

    // Assert: the description reads as it did, and the difference names
    // the item as it was and as it is.
    let changed = uses
        .changed_since_accepted
        .as_ref()
        .expect("the node reads differently now");
    assert_eq!(changed.description, None);
    let items = changed.items.as_ref().expect("the items changed");
    let read = |items: &[inka_core::hash::StoredItem]| -> Vec<(String, String)> {
        items
            .iter()
            .map(|item| (item.name.clone(), item.body.clone()))
            .collect()
    };
    assert_eq!(
        read(&items.removed),
        [(
            "flywheel".to_owned(),
            "A wheel that stores angular momentum.".to_owned()
        )]
    );
    assert_eq!(
        read(&items.added),
        [("flywheel".to_owned(), "A wheel.".to_owned())]
    );
    assert_eq!(items.before_references, [0]);
    assert_eq!(items.now_references, [0]);
    assert_eq!(plain.changed_since_accepted, None);
}

#[test]
fn a_review_shows_a_change_of_the_places_of_the_references_alone() {
    // Arrange: the description comes to refer to the same item twice, and
    // reads otherwise.
    let mut project = Project::new(&blocks(NAME, BODY, "", HEADER, INNER));
    project.accept_all("alice");
    let mut after = blocks(NAME, BODY, "", HEADER, INNER);
    after[1] = fiat("uses", "each {@rw} is a {@rw}");
    project.write(&after);

    // Act
    let uses = node_seen_by(&project, "alice", "uses");

    // Assert: no item is new or gone; the positions are.
    let changed = uses.changed_since_accepted.expect("the node changed");
    let items = changed.items.expect("the references changed");
    assert!(
        items.removed.is_empty() && items.added.is_empty(),
        "{items:?}"
    );
    assert_eq!(items.before_references, [0]);
    assert_eq!(items.now_references, [0, 0]);
}

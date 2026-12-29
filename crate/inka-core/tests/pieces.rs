//! The pieces a description is handed to a front end in: the text the view
//! hash is computed from, cut where its references to items stand
//! (`web-ui.md`, Contract text).
//!
//! A front end draws a reference as a link, so it has to know where one
//! stands; the expanded text does not say, since a display name is text
//! like any other. The pieces say it, and say nothing else: joined, they
//! are the hashed text byte for byte.

use std::fs;
use std::path::Path;

use inka_core::argument::{Argument, load_argument};
use inka_core::hash::{InterfaceHash, LocalView};
use inka_core::identity::Issuers;
use inka_core::local::{LocalContent, Piece};
use inka_core::wire::{Page, page};

mod common;
use common::fixture_dir;

/// Stands in for a real evidence provider.
const INTERFACE: InterfaceHash = InterfaceHash::from_bytes([0x11; 32]);

const SVG: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";

/// `root` lists `uses` and `plain`. `uses` refers to the term `rw` twice
/// and to the figure `layout` inside the text of a Markdown link; the body
/// of `rw` refers to `layout`. `plain` writes the display name of `rw` as
/// text. `budget` is referred to by nothing.
const ARGUMENT: &str = "\
objective root {
    ```
    the satellite points with each {@rw}
    ```
    supporters: uses, plain
}

fiat uses {
    ```
    Each {@rw} keeps a margin of {$margin}:

      - see [the {@layout}](https://example.org/layout)
      - a spare {@rw}   \r
    ```
}

fiat plain {
    ```
    a reaction wheel is taken as given
    ```
}

term rw {
    ```
    A flywheel, mounted as in {@layout}.
    ```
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

/// A project directory with `argument` as its one argument file.
fn project(argument: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    fs::write(
        dir.path().join("inka.toml"),
        "[project]\nname = \"t\"\n\n[values]\nfiles = [\"values.toml\"]\n",
    )
    .expect("the manifest is written");
    fs::write(dir.path().join("values.toml"), "margin = \"30 %\"\n").expect("the values");
    fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
    fs::create_dir(dir.path().join("figures")).expect("the figures directory is created");
    fs::write(dir.path().join("argument/a.inka"), argument).expect("the argument is written");
    fs::write(dir.path().join("figures/layout.svg"), SVG).expect("the image is written");
    dir
}

fn loaded(dir: &Path) -> Argument {
    load_argument(dir)
        .unwrap_or_else(|rejected| panic!("the project should load: {:?}", rejected.diagnostics))
}

fn local(argument: &Argument, id: &str) -> LocalContent {
    LocalContent::with_pieces(
        &argument.view,
        &argument.evidence,
        argument.view.node(id).expect("the node is defined"),
        &argument.pieces,
    )
}

fn joined(pieces: &[Piece]) -> String {
    pieces.iter().map(Piece::text).collect()
}

fn text(text: &str) -> Piece {
    Piece::Text {
        text: text.to_owned(),
    }
}

fn reference(item: &str, text: &str) -> Piece {
    Piece::Reference {
        item: item.to_owned(),
        text: text.to_owned(),
    }
}

/// The view hash of every node of `argument`, in the order of its nodes.
fn hashes(argument: &Argument) -> Vec<String> {
    let view = &argument.view;
    view.nodes
        .iter()
        .map(|node| {
            LocalView::of_node(view, node, Some(INTERFACE))
                .expect("a local view")
                .view_hash()
                .to_string()
        })
        .collect()
}

/// Holds every text of the local views of `argument` to its pieces: joined,
/// they are the text, and the view hashes computed from the joined pieces
/// are the ones computed from the texts.
fn assert_the_pieces_are_the_hashed_text(mut argument: Argument) {
    let before = hashes(&argument);
    let ids: Vec<String> = (argument.view.nodes.iter())
        .map(|node| node.id.clone())
        .collect();
    for id in &ids {
        let content = local(&argument, id);
        assert_eq!(joined(&content.pieces), content.description, "{id}");
        for item in &content.items {
            assert_eq!(joined(&item.pieces), item.body, "{id}: {}", item.id);
        }
        let lists = [&content.children, &content.defeaters];
        for entry in lists.into_iter().flatten().flat_map(|list| &list.entries) {
            assert_eq!(
                entry.pieces.as_deref().map(joined),
                entry.description,
                "{id}: {}",
                entry.id
            );
        }
    }
    // The texts of the view are replaced by their pieces, joined: the
    // hashes are computed from those bytes, and do not move.
    for index in 0..argument.view.nodes.len() {
        let node = &argument.view.nodes[index];
        let pieces = argument.pieces.of(&node.id, &node.description);
        argument.view.nodes[index].description = joined(&pieces);
    }
    for index in 0..argument.view.items.len() {
        let item = &argument.view.items[index];
        let pieces = argument.pieces.of(&item.id, &item.body);
        argument.view.items[index].body = joined(&pieces);
    }
    assert_eq!(hashes(&argument), before);
}

#[test]
fn the_pieces_of_a_text_joined_are_the_text_its_hash_is_computed_from() {
    // Arrange: references beside a value, an indented list, a line ending
    // in white space and a carriage return, and a link text.
    let dir = project(ARGUMENT);

    // Act & Assert
    assert_the_pieces_are_the_hashed_text(loaded(dir.path()));
}

#[test]
fn the_pieces_of_the_fixture_projects_joined_are_their_hashed_texts() {
    for name in ["aocs", "dogfood", "review-loop"] {
        assert_the_pieces_are_the_hashed_text(loaded(&fixture_dir(name)));
    }
}

#[test]
fn a_reference_is_a_piece_of_its_own_that_names_its_item() {
    // Arrange
    let dir = project(ARGUMENT);
    let argument = loaded(dir.path());

    // Act
    let uses = local(&argument, "uses");

    // Assert: the item twice referred to is two pieces, and the reference
    // inside the text of a link is one as any other — the front end decides
    // what a link text shows. The value is text.
    assert_eq!(
        uses.pieces,
        [
            text("Each "),
            reference("rw", "reaction wheel"),
            text(" keeps a margin of 30 %:\n\n  - see [the "),
            reference("layout", "Figure 1"),
            text("](https://example.org/layout)\n  - a spare "),
            reference("rw", "reaction wheel"),
        ]
    );
    assert_eq!(
        serde_json::to_value(&uses.pieces[..2]).expect("JSON"),
        serde_json::json!([
            { "kind": "text", "text": "Each " },
            { "kind": "reference", "item": "rw", "text": "reaction wheel" },
        ])
    );
}

#[test]
fn the_body_of_an_item_is_cut_where_it_refers_to_another_item() {
    // Arrange
    let dir = project(ARGUMENT);
    let argument = loaded(dir.path());

    // Act
    let uses = local(&argument, "uses");

    // Assert
    let rw = &uses.items[0];
    assert_eq!(rw.id, "rw");
    assert_eq!(
        rw.pieces,
        [
            text("A flywheel, mounted as in "),
            reference("layout", "Figure 1"),
            text("."),
        ]
    );
    assert_eq!(uses.items[1].pieces, [text("The pyramid layout.")]);
}

#[test]
fn text_that_reads_as_a_display_name_is_no_reference() {
    // Arrange
    let dir = project(ARGUMENT);
    let argument = loaded(dir.path());

    // Act
    let plain = local(&argument, "plain");

    // Assert: only the places that carry the notation are references.
    assert_eq!(plain.pieces, [text("a reaction wheel is taken as given")]);
}

#[test]
fn a_listed_node_is_cut_at_references_to_items_its_lister_does_not_reach() {
    // Arrange
    let dir = project(ARGUMENT);
    let argument = loaded(dir.path());

    // Act
    let root = local(&argument, "root");

    // Assert: `root` reaches `rw` and, through it, `layout`; the entry of
    // `uses` names them by id whether `root` reaches them or not.
    let children = root.children.expect("the supporters");
    let uses = &children.entries[0];
    assert_eq!(uses.id, "uses");
    let pieces = uses.pieces.as_ref().expect("the pieces of a defined node");
    assert_eq!(pieces[1], reference("rw", "reaction wheel"));
    assert_eq!(pieces[3], reference("layout", "Figure 1"));
}

#[test]
fn a_display_name_a_combining_mark_joins_is_left_in_the_text() {
    // Arrange: an acute accent written right after the reference composes
    // with the last letter of the display name, so the hashed text holds
    // no run that is the display name.
    let argument = ARGUMENT.replace(
        "a reaction wheel is taken as given",
        "a {@rw}\u{0301} and a {@rw}",
    );
    let dir = project(&argument);
    let argument = loaded(dir.path());

    // Act
    let plain = local(&argument, "plain");

    // Assert: the first is text, the second a reference, and the pieces
    // are still the text.
    assert_eq!(
        plain.pieces,
        [
            text("a reaction whee\u{013a} and a "),
            reference("rw", "reaction wheel"),
        ]
    );
    assert_eq!(joined(&plain.pieces), plain.description);
    assert_eq!(plain.references, [0, 0]);
}

#[test]
fn a_local_view_read_without_the_pieces_holds_each_text_as_one_piece() {
    // Arrange
    let dir = project(ARGUMENT);
    let argument = loaded(dir.path());
    let view = &argument.view;

    // Act
    let uses = LocalContent::of(
        view,
        &argument.evidence,
        view.node("uses").expect("defined"),
    );

    // Assert
    assert_eq!(uses.pieces, [text(&uses.description)]);
    assert_eq!(uses.items[0].pieces, [text(&uses.items[0].body)]);
}

#[test]
fn the_page_lists_every_item_with_the_nodes_that_refer_to_it() {
    // Arrange
    let dir = project(ARGUMENT);

    // Act
    let Page::Argument(snapshot) = page(dir.path(), None, Issuers::shipped()) else {
        panic!("the project has a page");
    };

    // Assert: in id order; `layout` is referred to by `uses` and reached by
    // `root` through `rw` alone; nothing refers to `budget`, which is
    // listed all the same.
    let listed: Vec<_> = (snapshot.items.iter())
        .map(|item| {
            (
                item.id.as_str(),
                item.name.as_str(),
                item.referred_by.as_slice(),
                item.reached_by.as_slice(),
            )
        })
        .collect();
    let none: &[String] = &[];
    assert_eq!(
        listed,
        [
            ("budget", "momentum budget", none, none),
            (
                "layout",
                "Figure 1",
                &["uses".to_owned()][..],
                &["root".to_owned()][..]
            ),
            (
                "rw",
                "reaction wheel",
                &["root".to_owned(), "uses".to_owned()][..],
                none
            ),
        ]
    );
    let rw = &snapshot.items[2];
    assert_eq!(rw.pieces[1], reference("layout", "Figure 1"));
    let figure = snapshot.items[1]
        .figure
        .as_ref()
        .expect("a figure has an image");
    assert_eq!(figure.path, "figures/layout.svg");
    assert_eq!(figure.media_type, "image/svg+xml");
    // The local view of a node is cut as the page of the items is.
    let uses = (snapshot.nodes.iter())
        .find(|node| node.id == "uses")
        .expect("the node");
    assert_eq!(uses.local.pieces[1], reference("rw", "reaction wheel"));
}

//! Subprocess tests for the items on the command line: what `inka items`
//! lists, for a person and as JSON, and what `inka export` carries of the
//! terms, figures and tables of an argument.

use std::fs;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};

/// A fresh `inka` command bound to the crate's built binary.
fn inka() -> Command {
    let mut command = Command::cargo_bin("inka").expect("the inka binary should build");
    // No key of the person running the tests is read.
    command.env(
        "INKA_CONFIG_DIR",
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/no-device"),
    );
    command
}

const IMAGE: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";

/// The digest of [`IMAGE`], as a view writes it.
const DIGEST: &str = "sha256:b131556c36b0323b4981999443b5b22f7e35032e604d152b2d6698fc072e88c1";

/// `root` lists `wheels` and `budget_ok`. `wheels` refers to the term `rw`
/// twice; `rw` refers to the figure `aocs::layout`, whose caption refers to
/// the table `budget`, which `budget_ok` refers to itself. Nothing refers
/// to the term `spare`.
const ARGUMENT: &str = "\
objective root {
    ```
    The satellite points
    ```
    supporters: wheels, budget_ok
}

fiat wheels {
    ```
    Each {@rw} keeps its margin, as a {@rw} must
    ```
}

fiat budget_ok {
    ```
    The {@budget} closes
    ```
}

// As the supplier names it.
term rw #aocs #wheel {
    ```
    A flywheel, see {@aocs::layout}.
    ```
    name: \"reaction wheel\"
}

table budget #aocs {
    ```
    | wheel | margin |
    ```
    name: \"momentum budget\"
}

term spare {
    ```
    Kept on the shelf.
    ```
    name: \"spare wheel\"
}
";

const FIGURE: &str = "\
figure layout {
    ```
    The pyramid, sized by the {@::budget}.
    ```
    name: \"Figure 1\"
    file: \"figures/layout.svg\"
}
";

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let put = |path: &str, content: &str| {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, content).expect("the file is written");
    };
    put(
        "inka.toml",
        "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
    );
    put("argument/main.inka", ARGUMENT);
    put("argument/aocs/figures.inka", FIGURE);
    put("figures/layout.svg", IMAGE);
    dir
}

/// What `inka items` with `args` writes for the project, which loads.
fn listed(args: &[&str]) -> String {
    let dir = project();
    let assert = inka()
        .arg("items")
        .arg("--path")
        .arg(dir.path())
        .args(args)
        .assert()
        .success();
    String::from_utf8(assert.get_output().stdout.clone()).expect("the listing is UTF-8")
}

fn ids(listing: &Value) -> Vec<&str> {
    listing["items"]
        .as_array()
        .expect("the items")
        .iter()
        .map(|item| item["id"].as_str().expect("an id"))
        .collect()
}

#[test]
fn items_lists_every_item_in_id_order_with_the_nodes_that_refer_to_it() {
    // Act
    let listing = listed(&[]);

    // Assert: the nodes whose description refers to the item, apart from
    // those that reach it through another item; an item nothing refers to
    // is listed with no node.
    assert_eq!(
        listing,
        "figure aocs::layout  \"Figure 1\"\n  \
         file: figures/layout.svg (image/svg+xml)\n  \
         reached through other items by: wheels\n  \
         referred to in the items: rw\n\
         table budget #aocs  \"momentum budget\"\n  \
         referred to by: budget_ok\n  \
         reached through other items by: wheels\n  \
         referred to in the items: aocs::layout\n\
         term rw #aocs #wheel  \"reaction wheel\"\n  \
         referred to by: wheels\n\
         term spare  \"spare wheel\"\n  \
         referred to by no node\n"
    );
}

#[test]
fn items_as_json_is_the_same_listing_as_one_document() {
    // Act
    let listing: Value = serde_json::from_str(&listed(&["--json"])).expect("the listing is JSON");

    // Assert
    assert_eq!(
        listing,
        json!({ "items": [
            {
                "kind": "figure",
                "id": "aocs::layout",
                "name": "Figure 1",
                "tags": [],
                "body": "The pyramid, sized by the momentum budget.",
                "comment": null,
                "figure": {
                    "file": "figures/layout.svg",
                    "media_type": "image/svg+xml",
                    "digest": DIGEST,
                },
                "references": ["budget"],
                "referred_by": [],
                "reached_by": ["wheels"],
            "referred_by_items": ["rw"],
            },
            {
                "kind": "table",
                "id": "budget",
                "name": "momentum budget",
                "tags": ["aocs"],
                "body": "| wheel | margin |",
                "comment": null,
                "figure": null,
                "references": [],
                "referred_by": ["budget_ok"],
                "reached_by": ["wheels"],
            "referred_by_items": ["aocs::layout"],
            },
            {
                "kind": "term",
                "id": "rw",
                "name": "reaction wheel",
                "tags": ["aocs", "wheel"],
                "body": "A flywheel, see Figure 1.",
                "comment": "As the supplier names it.",
                "figure": null,
                "references": ["aocs::layout"],
                "referred_by": ["wheels"],
                "reached_by": [],
            "referred_by_items": [],
            },
            {
                "kind": "term",
                "id": "spare",
                "name": "spare wheel",
                "tags": [],
                "body": "Kept on the shelf.",
                "comment": null,
                "figure": null,
                "references": [],
                "referred_by": [],
                "reached_by": [],
            "referred_by_items": [],
            },
        ]})
    );
}

#[test]
fn items_are_narrowed_by_kind_and_by_tag() {
    // Act
    let json = |args: &[&str]| -> Value {
        let args: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
        serde_json::from_str(&listed(&args)).expect("the listing is JSON")
    };
    let terms = json(&["--kind", "term"]);
    let either = json(&["--kind", "figure", "--kind", "table"]);
    let tagged = json(&["--tag", "aocs"]);
    let both_tags = json(&["--tag", "#aocs", "--tag", "wheel"]);
    let kind_and_tag = json(&["--kind", "table", "--tag", "aocs"]);
    let none = listed(&["--tag", "no-such-tag"]);

    // Assert: any of the kinds, and every one of the tags.
    assert_eq!(ids(&terms), ["rw", "spare"]);
    assert_eq!(ids(&either), ["aocs::layout", "budget"]);
    assert_eq!(ids(&tagged), ["budget", "rw"]);
    assert_eq!(ids(&both_tags), ["rw"]);
    assert_eq!(ids(&kind_and_tag), ["budget"]);
    assert_eq!(none, "");
    // What refers to an item is not narrowed with the listing.
    assert_eq!(terms["items"][0]["referred_by"], json!(["wheels"]));
    // Neither are the items that refer to it: the term that names the
    // figure is not listed with it, and is named all the same.
    let figures = json(&["--kind", "figure"]);
    assert_eq!(ids(&figures), ["aocs::layout"]);
    assert_eq!(figures["items"][0]["referred_by_items"], json!(["rw"]));
    assert_eq!(figures["items"][0]["reached_by"], json!(["wheels"]));
    assert_eq!(
        listed(&["--kind", "figure"]),
        "figure aocs::layout  \"Figure 1\"\n  \
         file: figures/layout.svg (image/svg+xml)\n  \
         reached through other items by: wheels\n  \
         referred to in the items: rw\n"
    );
}

#[test]
fn items_takes_no_kind_but_the_three() {
    inka()
        .args(["items", "--kind", "node"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "expected `term`, `figure` or `table`",
        ));
}

#[test]
fn items_of_a_project_that_does_not_load_fails_as_other_commands_do() {
    // Arrange: the image of the figure is gone.
    let dir = project();
    fs::remove_file(dir.path().join("figures/layout.svg")).expect("the image is removed");

    // Act & Assert: the finding on the error stream, and no listing.
    inka()
        .arg("items")
        .arg("--path")
        .arg(dir.path())
        .assert()
        .failure()
        .code(1)
        .stdout("")
        .stderr(predicate::str::contains(
            "the file of the figure is missing: `figures/layout.svg`",
        ));
}

#[test]
fn items_of_an_argument_without_items_lists_nothing() {
    // Arrange
    let dir = project();
    fs::remove_file(dir.path().join("argument/aocs/figures.inka")).expect("removed");
    fs::write(
        dir.path().join("argument/main.inka"),
        "objective root {\n```\nThe claim\n```\nsupporters: leaf\n}\n\nfiat leaf {\n```\nGiven\n```\n}\n",
    )
    .expect("the argument is written");
    let run = |args: &[&str]| {
        let assert = inka()
            .arg("items")
            .arg("--path")
            .arg(dir.path())
            .args(args)
            .assert()
            .success()
            .stderr("");
        String::from_utf8(assert.get_output().stdout.clone()).expect("UTF-8")
    };

    // Act & Assert
    assert_eq!(run(&[]), "");
    assert_eq!(run(&["--json"]), "{\n  \"items\": []\n}\n");
}

// --- The aocs fixture ------------------------------------------------------------

/// What `inka items` with `args` writes for the aocs fixture, which defines
/// a term, a figure and a table and refers to each.
fn aocs_items(args: &[&str]) -> String {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/aocs");
    let assert = inka()
        .args(["items", "--path", fixture])
        .args(args)
        .assert()
        .success()
        .stderr("");
    String::from_utf8(assert.get_output().stdout.clone()).expect("the listing is UTF-8")
}

#[test]
fn the_items_of_the_aocs_fixture_match_their_snapshot() {
    insta::assert_snapshot!(aocs_items(&[]));
}

#[test]
fn the_items_of_the_aocs_fixture_as_json_match_their_snapshot() {
    insta::assert_snapshot!(aocs_items(&["--json"]));
}

// --- inka export ---------------------------------------------------------------

/// The elements `inka export` writes for the project.
fn exported() -> Vec<Value> {
    let dir = project();
    let assert = inka().arg("export").arg(dir.path()).assert().success();
    serde_json::from_slice(&assert.get_output().stdout).expect("the export is JSON")
}

#[test]
fn export_carries_the_items_after_the_nodes_and_their_edges() {
    // Act
    let elements = exported();
    let data: Vec<&Value> = elements.iter().map(|element| &element["data"]).collect();

    // Assert: the three nodes and the two edges first, as an argument
    // without items exports them; then the items in id order.
    let ids: Vec<&str> = data
        .iter()
        .map(|data| data["id"].as_str().expect("an id"))
        .collect();
    assert_eq!(
        ids,
        [
            "budget_ok",
            "root",
            "wheels",
            "root->wheels",
            "root->budget_ok",
            "aocs::layout",
            "budget",
            "rw",
            "spare",
            "budget_ok@>budget",
            "wheels@>rw",
            "aocs::layout@>budget",
            "rw@>aocs::layout",
        ]
    );
    assert_eq!(
        *data[5],
        json!({
            "id": "aocs::layout",
            "item": "figure",
            "name": "Figure 1",
            "body": "The pyramid, sized by the momentum budget.",
            "tags": [],
            "figure": {
                "file": "figures/layout.svg",
                "media_type": "image/svg+xml",
                "digest": DIGEST,
            },
        })
    );
    assert_eq!(
        *data[7],
        json!({
            "id": "rw",
            "item": "term",
            "name": "reaction wheel",
            "body": "A flywheel, see Figure 1.",
            "tags": ["aocs", "wheel"],
            "comment": "As the supplier names it.",
        })
    );
    // An item has no `mode`, and a node no `item`.
    assert!(data[..3].iter().all(|node| node["item"].is_null()));
    assert!(data[5..9].iter().all(|item| item["mode"].is_null()));
}

#[test]
fn export_carries_one_reference_for_each_item_a_text_names() {
    // Act
    let elements = exported();

    // Assert: from the node or the item whose text names the item, once
    // however often it names it.
    let references: Vec<&Value> = elements
        .iter()
        .map(|element| &element["data"])
        .filter(|data| data["kind"] == "reference")
        .collect();
    assert_eq!(
        references,
        [
            &json!({"id": "budget_ok@>budget", "source": "budget_ok", "target": "budget", "kind": "reference"}),
            &json!({"id": "wheels@>rw", "source": "wheels", "target": "rw", "kind": "reference"}),
            &json!({"id": "aocs::layout@>budget", "source": "aocs::layout", "target": "budget", "kind": "reference"}),
            &json!({"id": "rw@>aocs::layout", "source": "rw", "target": "aocs::layout", "kind": "reference"}),
        ]
    );
}

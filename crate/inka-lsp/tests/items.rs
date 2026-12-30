//! Protocol-level tests for the items — terms, figures and tables — and the
//! references to them, `{@id}`: completion, hover, goto definition,
//! references, rename and semantic tokens.

use std::path::Path;

use lsp_types::request::{
    Completion, GotoDefinition, HoverRequest, PrepareRenameRequest, References, Rename,
    SemanticTokensFullRequest,
};
use lsp_types::{
    CompletionItem, CompletionTextEdit, Documentation, GotoDefinitionResponse, Hover,
    HoverContents, Location, Position, PrepareRenameResponse, Range, SemanticTokens, Uri,
    WorkspaceEdit,
};

mod common;
use common::{Client, path_of, uri_of};

const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = [\"values.toml\"]\n";

/// A value that reads like a reference: it is expanded into the text and is
/// no reference there.
const VALUES: &str = "margin = \"20 %\"\nquoted = \"see {@aocs::rw}\"\n";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// `argument/a.inka`, at the root: a node that refers to a term of `aocs`
/// and to a figure, and the figure, whose caption refers to the term. A
/// comment and the display name of the figure read like references and are
/// none.
const ROOT: &str = concat!(
    "objective root {\n",
    "  ```\n",
    "  Each {@aocs::rw} is in {@layout}; {$quoted}.\n",
    "  ```\n",
    "  supporters: aocs::wheels\n",
    "}\n",
    "\n",
    "// Literal here: {@layout}.\n",
    "figure layout {\n",
    "  ```\n",
    "  Where each {@aocs::rw} sits.\n",
    "  ```\n",
    "  name: \"Figure 1 {@aocs::rw}\"\n",
    "  file: \"figures/layout.png\"\n",
    "}\n",
);

/// `argument/aocs/wheels.inka`, in the namespace `aocs`: a node that names
/// the term in both forms and the figure from the root, the term, and a
/// table nothing refers to.
const WHEELS: &str = concat!(
    "fiat wheels {\n",
    "  ```\n",
    "  Four {@rw} units, see {@::layout} and {@aocs::rw}.\n",
    "  ```\n",
    "}\n",
    "\n",
    "term rw #hardware {\n",
    "  ```\n",
    "  A reaction wheel, with a margin of {$margin}.\n",
    "  ```\n",
    "  name: \"reaction wheel\"\n",
    "}\n",
    "\n",
    "table budget {\n",
    "  ```\n",
    "  The margins.\n",
    "  ```\n",
    "  name: \"Budget\"\n",
    "}\n",
);

const FILES: [(&str, &str); 2] = [("a.inka", ROOT), ("aocs/wheels.inka", WHEELS)];

/// The project of [`ROOT`] and [`WHEELS`], which loads.
fn project() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    std::fs::write(temp.path().join("values.toml"), VALUES).expect("values");
    std::fs::create_dir_all(temp.path().join("figures")).expect("figures dir");
    std::fs::write(temp.path().join("figures/layout.png"), PNG).expect("image");
    for (name, text) in FILES {
        let path = temp.path().join("argument").join(name);
        std::fs::create_dir_all(path.parent().expect("a file under argument/")).expect("its dir");
        std::fs::write(path, text).expect("an argument file");
    }
    inka_core::project::load_project(temp.path())
        .result
        .expect("the project loads");
    temp
}

fn uri(root: &Path, file: &str) -> Uri {
    uri_of(&root.join("argument").join(file))
}

fn text_of(file: &str) -> &'static str {
    FILES
        .iter()
        .find(|(name, _)| *name == file)
        .map(|(_, text)| *text)
        .expect("a file of the project")
}

/// Test content is ASCII, so UTF-16 columns equal byte columns.
fn position_at(text: &str, offset: usize) -> Position {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = offset - before.rfind('\n').map_or(0, |newline| newline + 1);
    Position::new(
        u32::try_from(line).expect("a short file"),
        u32::try_from(column).expect("a short line"),
    )
}

/// The range of the last `part.len()` bytes of the one place `written`
/// stands in `file`: `("Four {@rw", "rw")` is the id of that reference.
fn spot(file: &str, written: &str, part: &str) -> Range {
    let text = text_of(file);
    assert_eq!(text.matches(written).count(), 1, "`{written}` in {file}");
    assert!(written.ends_with(part));
    let end = text.find(written).expect("written once") + written.len();
    Range::new(position_at(text, end - part.len()), position_at(text, end))
}

/// The request parameters for the position one character into `range`.
fn inside(root: &Path, file: &str, range: Range) -> serde_json::Value {
    serde_json::json!({
        "textDocument": { "uri": uri(root, file) },
        "position": { "line": range.start.line, "character": range.start.character + 1 },
    })
}

fn result_of(client: &Client, id: i32) -> serde_json::Value {
    client
        .receive_response(id)
        .response_result
        .expect("the request succeeds")
}

/// The hover one character into `range` of `file`: its text and its range,
/// or `None` when the server answers `null`.
fn hover(
    client: &Client,
    id: i32,
    root: &Path,
    file: &str,
    range: Range,
) -> Option<(String, Range)> {
    client.request::<HoverRequest>(id, inside(root, file, range));
    let hover: Option<Hover> = serde_json::from_value(result_of(client, id)).expect("a hover");
    hover.map(|hover| {
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("expected markup hover contents");
        };
        (markup.value, hover.range.expect("a hover has its range"))
    })
}

/// A place in the project: the file under `argument/`, and the start and
/// the end of a range as `(line, character)`.
type Place = (String, (u32, u32), (u32, u32));

/// A list of places, sorted.
fn places(root: &Path, locations: Vec<(Uri, Range)>) -> Vec<Place> {
    let argument = root.join("argument");
    let mut places: Vec<_> = locations
        .into_iter()
        .map(|(uri, range)| {
            let file = path_of(&uri)
                .strip_prefix(&argument)
                .expect("a file under argument/")
                .to_str()
                .expect("a UTF-8 path")
                .replace('\\', "/");
            (
                file,
                (range.start.line, range.start.character),
                (range.end.line, range.end.character),
            )
        })
        .collect();
    places.sort();
    places
}

fn expected(spots: &[(&str, Range)]) -> Vec<Place> {
    let mut places: Vec<_> = spots
        .iter()
        .map(|(file, range)| {
            (
                (*file).to_owned(),
                (range.start.line, range.start.character),
                (range.end.line, range.end.character),
            )
        })
        .collect();
    places.sort();
    places
}

/// Every place `aocs::rw` is referred to, as the range of the id as written:
/// by its full name in the description at the root and in the caption of
/// the figure, and in both forms from its own namespace.
fn rw_references() -> Vec<(&'static str, Range)> {
    vec![
        ("a.inka", spot("a.inka", "Each {@aocs::rw", "aocs::rw")),
        (
            "a.inka",
            spot("a.inka", "Where each {@aocs::rw", "aocs::rw"),
        ),
        (
            "aocs/wheels.inka",
            spot("aocs/wheels.inka", "Four {@rw", "rw"),
        ),
        (
            "aocs/wheels.inka",
            spot("aocs/wheels.inka", "and {@aocs::rw", "aocs::rw"),
        ),
    ]
}

fn rw_declaration() -> (&'static str, Range) {
    (
        "aocs/wheels.inka",
        spot("aocs/wheels.inka", "term rw", "rw"),
    )
}

fn references(
    client: &Client,
    id: i32,
    root: &Path,
    file: &str,
    range: Range,
    declaration: bool,
) -> Vec<Place> {
    let mut params = inside(root, file, range);
    params["context"] = serde_json::json!({ "includeDeclaration": declaration });
    client.request::<References>(id, params);
    let locations: Vec<Location> =
        serde_json::from_value(result_of(client, id)).expect("locations come back");
    places(
        root,
        locations
            .into_iter()
            .map(|location| (location.uri, location.range))
            .collect(),
    )
}

fn request_rename(
    client: &Client,
    id: i32,
    root: &Path,
    file: &str,
    range: Range,
    new: &str,
) -> lsp_server::Response {
    let mut params = inside(root, file, range);
    params["newName"] = serde_json::json!(new);
    client.request::<Rename>(id, params);
    client.receive_response(id)
}

fn refusal(response: lsp_server::Response) -> String {
    response
        .response_result
        .expect_err("the rename is refused")
        .message
}

#[test]
fn hover_on_a_reference_shows_the_kind_the_display_name_and_the_body_of_the_item() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let reference = spot("a.inka", "Each {@aocs::rw", "aocs::rw");

    // Act
    let (text, range) = hover(&client, 2, temp.path(), "a.inka", reference).expect("a hover");

    // Assert: the body as it reads with its value, and not who uses the
    // item, which is said at its block.
    assert!(
        text.starts_with("**term** `aocs::rw` — reaction wheel\n\n"),
        "{text}"
    );
    assert!(
        text.contains("A reaction wheel, with a margin of 20 %."),
        "{text}"
    );
    assert!(!text.contains("used by"), "{text}");
    assert_eq!(range, reference);

    client.shutdown();
}

#[test]
fn hover_on_a_reference_to_a_figure_also_shows_its_file() {
    // Arrange: the reference from a namespace to the figure at the root.
    let temp = project();
    let client = Client::start();
    let reference = spot("aocs/wheels.inka", "see {@::layout", "::layout");

    // Act
    let (text, _) = hover(&client, 2, temp.path(), "aocs/wheels.inka", reference).expect("a hover");

    // Assert: the display name as written, and the caption with its
    // reference expanded.
    assert!(
        text.starts_with("**figure** `layout` — Figure 1 {@aocs::rw}\n\n"),
        "{text}"
    );
    assert!(text.contains("Where each reaction wheel sits."), "{text}");
    assert!(text.contains("file: \"figures/layout.png\""), "{text}");

    client.shutdown();
}

#[test]
fn hover_on_the_id_of_an_item_also_names_the_nodes_that_use_it() {
    // Arrange
    let temp = project();
    let client = Client::start();

    // Act
    let (term, _) = hover(
        &client,
        2,
        temp.path(),
        rw_declaration().0,
        rw_declaration().1,
    )
    .expect("a hover on the term");
    let (figure, _) = hover(
        &client,
        3,
        temp.path(),
        "a.inka",
        spot("a.inka", "figure layout", "layout"),
    )
    .expect("a hover on the figure");
    let (table, _) = hover(
        &client,
        4,
        temp.path(),
        "aocs/wheels.inka",
        spot("aocs/wheels.inka", "table budget", "budget"),
    )
    .expect("a hover on the table");

    // Assert: both nodes name the term and the figure themselves, and no
    // node reaches the table.
    assert!(
        term.starts_with("**term** `aocs::rw` — reaction wheel\n\n"),
        "{term}"
    );
    assert!(
        term.contains("used by 2 nodes: `root`, `aocs::wheels`"),
        "{term}"
    );
    assert!(figure.contains("file: \"figures/layout.png\""), "{figure}");
    assert!(
        figure.contains("used by 2 nodes: `root`, `aocs::wheels`"),
        "{figure}"
    );
    assert!(
        table.starts_with("**table** `aocs::budget` — Budget"),
        "{table}"
    );
    assert!(table.contains("used by no node"), "{table}");

    client.shutdown();
}

#[test]
fn a_node_that_reaches_an_item_through_the_body_of_another_uses_it() {
    // Arrange: `leaf` names the figure only, whose caption names the term.
    let temp = project();
    let leaf = "fiat leaf {\n  ```\n  As in {@layout}.\n  ```\n}\n";
    std::fs::write(temp.path().join("argument/leaf.inka"), leaf).expect("leaf.inka");
    let client = Client::start();

    // Act
    let (term, _) = hover(
        &client,
        2,
        temp.path(),
        rw_declaration().0,
        rw_declaration().1,
    )
    .expect("a hover on the term");

    // Assert
    assert!(
        term.contains("used by 3 nodes: `root`, `aocs::wheels`, `leaf`"),
        "{term}"
    );

    client.shutdown();
}

#[test]
fn goto_definition_jumps_from_a_reference_to_the_block_of_the_item() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let (file, declaration) = rw_declaration();

    // Act & Assert: from a description, and from the body of an item, in
    // another file than the term.
    for (id, written) in [(2, "Each {@aocs::rw"), (3, "Where each {@aocs::rw")] {
        client.request::<GotoDefinition>(
            id,
            inside(temp.path(), "a.inka", spot("a.inka", written, "aocs::rw")),
        );
        let response: GotoDefinitionResponse =
            serde_json::from_value(result_of(&client, id)).expect("a definition comes back");
        let GotoDefinitionResponse::Scalar(location) = response else {
            panic!("{written}: expected one definition location");
        };
        assert_eq!(location.uri, uri(temp.path(), file), "{written}");
        assert_eq!(location.range, declaration, "{written}");
    }

    client.shutdown();
}

#[test]
fn references_of_an_item_are_every_reference_in_the_descriptions_and_the_bodies() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let (file, declaration) = rw_declaration();
    let mut with_declaration = rw_references();
    with_declaration.push(rw_declaration());

    // Act: from the id of the block with the declaration, and from a
    // reference without it.
    let from_block = references(&client, 2, temp.path(), file, declaration, true);
    let from_reference = references(
        &client,
        3,
        temp.path(),
        "aocs/wheels.inka",
        spot("aocs/wheels.inka", "Four {@rw", "rw"),
        false,
    );

    // Assert: across both files, in a description and in a caption; not the
    // `{@aocs::rw}` of the display name, nor the one in the value.
    assert_eq!(from_block, expected(&with_declaration));
    assert_eq!(from_reference, expected(&rw_references()));

    client.shutdown();
}

#[test]
fn a_reference_in_a_comment_in_a_display_name_or_in_a_value_is_no_symbol() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let literal = [
        spot("a.inka", "Literal here: {@layout", "layout"),
        spot("a.inka", "Figure 1 {@aocs::rw", "aocs::rw"),
        spot("a.inka", "{$quoted", "quoted"),
    ];

    // Act & Assert: nothing to hover, to jump from, to list or to rename.
    for (index, range) in literal.into_iter().enumerate() {
        let id = i32::try_from(index).expect("three places") * 10 + 10;
        assert_eq!(hover(&client, id, temp.path(), "a.inka", range), None);
        client.request::<GotoDefinition>(id + 1, inside(temp.path(), "a.inka", range));
        assert_eq!(result_of(&client, id + 1), serde_json::Value::Null);
        let mut params = inside(temp.path(), "a.inka", range);
        params["context"] = serde_json::json!({ "includeDeclaration": true });
        client.request::<References>(id + 2, params);
        assert_eq!(result_of(&client, id + 2), serde_json::Value::Null);
        client.request::<PrepareRenameRequest>(id + 3, inside(temp.path(), "a.inka", range));
        assert_eq!(result_of(&client, id + 3), serde_json::Value::Null);
        let refused = refusal(request_rename(
            &client,
            id + 4,
            temp.path(),
            "a.inka",
            range,
            "other",
        ));
        assert!(refused.contains("no reference to one"), "{refused}");
    }

    client.shutdown();
}

#[test]
fn prepare_rename_offers_the_last_segment_of_the_id_of_an_item_and_of_a_reference() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let (file, declaration) = rw_declaration();
    let asked = [
        (file, declaration, declaration),
        (
            "a.inka",
            spot("a.inka", "Each {@aocs::rw", "aocs::rw"),
            spot("a.inka", "Each {@aocs::rw", "rw"),
        ),
        (
            "aocs/wheels.inka",
            spot("aocs/wheels.inka", "see {@::layout", "::layout"),
            spot("aocs/wheels.inka", "see {@::layout", "layout"),
        ),
    ];

    // Act & Assert
    for (index, (file, at, offered)) in asked.into_iter().enumerate() {
        let id = i32::try_from(index).expect("three places") + 2;
        client.request::<PrepareRenameRequest>(id, inside(temp.path(), file, at));
        let prepared: PrepareRenameResponse =
            serde_json::from_value(result_of(&client, id)).expect("a range comes back");
        let PrepareRenameResponse::Range(range) = prepared else {
            panic!("expected a plain range");
        };
        assert_eq!(range, offered, "{file} {at:?}");
    }

    client.shutdown();
}

#[test]
fn renaming_an_item_rewrites_its_block_and_each_reference_as_it_is_written() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let mut segments: Vec<(&str, Range)> = vec![
        ("a.inka", spot("a.inka", "Each {@aocs::rw", "rw")),
        ("a.inka", spot("a.inka", "Where each {@aocs::rw", "rw")),
        (
            "aocs/wheels.inka",
            spot("aocs/wheels.inka", "Four {@rw", "rw"),
        ),
        (
            "aocs/wheels.inka",
            spot("aocs/wheels.inka", "and {@aocs::rw", "rw"),
        ),
    ];
    segments.push(rw_declaration());

    // Act: once from the block, once from a qualified reference.
    let asked = [
        (rw_declaration().0, rw_declaration().1),
        ("a.inka", spot("a.inka", "Each {@aocs::rw", "aocs::rw")),
    ];
    let mut edits = Vec::new();
    for (index, (file, at)) in asked.into_iter().enumerate() {
        let id = i32::try_from(index).expect("two places") + 2;
        let response = request_rename(&client, id, temp.path(), file, at, "wheel");
        let edit: WorkspaceEdit =
            serde_json::from_value(response.response_result.expect("the rename succeeds"))
                .expect("a workspace edit");
        edits.push(edit);
    }

    // Assert: the last segment at each place, so a reference written with
    // its namespace keeps it.
    for edit in &edits {
        // `Uri` hashes by its string; the interior mutability clippy sees is
        // a parse cache inside fluent-uri, and `WorkspaceEdit` fixes this
        // key type.
        #[allow(clippy::mutable_key_type)]
        let changes = edit.changes.as_ref().expect("edits use the changes form");
        assert!(
            changes
                .values()
                .flatten()
                .all(|edit| edit.new_text == "wheel")
        );
        let rewritten = changes
            .iter()
            .flat_map(|(uri, edits)| edits.iter().map(|edit| (uri.clone(), edit.range)))
            .collect();
        assert_eq!(places(temp.path(), rewritten), expected(&segments));
    }

    // And the project still loads with the edits made: every reference
    // names the renamed term.
    apply(&edits[0]);
    let root = std::fs::read_to_string(temp.path().join("argument/a.inka")).expect("a.inka");
    let wheels =
        std::fs::read_to_string(temp.path().join("argument/aocs/wheels.inka")).expect("wheels");
    assert!(root.contains("Each {@aocs::wheel} is in"), "{root}");
    assert!(root.contains("name: \"Figure 1 {@aocs::rw}\""), "{root}");
    assert!(wheels.contains("Four {@wheel} units"), "{wheels}");
    assert!(wheels.contains("term wheel #hardware {"), "{wheels}");
    let project = inka_core::project::load_project(temp.path())
        .result
        .expect("the renamed project loads");
    assert!(
        project
            .items
            .iter()
            .any(|item| item.id.value == "aocs::wheel")
    );

    client.shutdown();
}

/// Makes the edits of a rename in the files. Test content is ASCII, so
/// UTF-16 columns equal byte columns.
fn apply(edit: &WorkspaceEdit) {
    // `Uri` hashes by its string; the interior mutability clippy sees is a
    // parse cache inside fluent-uri, and `WorkspaceEdit` fixes this key type.
    #[allow(clippy::mutable_key_type)]
    let changes = edit.changes.as_ref().expect("edits use the changes form");
    for (uri, edits) in changes {
        let path = path_of(uri);
        let mut text = std::fs::read_to_string(&path).expect("edited file exists");
        let mut ordered: Vec<_> = edits.iter().collect();
        ordered.sort_by_key(|edit| (edit.range.start.line, edit.range.start.character));
        for edit in ordered.into_iter().rev() {
            let offset = |position: Position| {
                text.split_inclusive('\n')
                    .take(position.line as usize)
                    .map(str::len)
                    .sum::<usize>()
                    + position.character as usize
            };
            let (start, end) = (offset(edit.range.start), offset(edit.range.end));
            text.replace_range(start..end, &edit.new_text);
        }
        std::fs::write(path, text).expect("edited file writes back");
    }
}

#[test]
fn renaming_onto_the_id_of_a_node_or_of_an_item_is_refused() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let (file, term) = rw_declaration();
    let node = spot("aocs/wheels.inka", "fiat wheels", "wheels");
    let figure = spot("a.inka", "figure layout", "layout");

    // Act: the term onto a node and onto a table of its namespace, a node
    // onto the term, and the figure onto a node of the root.
    let onto_node = refusal(request_rename(
        &client,
        2,
        temp.path(),
        file,
        term,
        "wheels",
    ));
    let onto_item = refusal(request_rename(
        &client,
        3,
        temp.path(),
        file,
        term,
        "budget",
    ));
    let node_onto_item = refusal(request_rename(&client, 4, temp.path(), file, node, "rw"));
    let figure_onto_node = refusal(request_rename(
        &client,
        5,
        temp.path(),
        "a.inka",
        figure,
        "root",
    ));

    // Assert
    assert!(
        onto_node.contains("`aocs::wheels` is already defined"),
        "{onto_node}"
    );
    assert!(
        onto_item.contains("`aocs::budget` is already defined"),
        "{onto_item}"
    );
    assert!(
        node_onto_item.contains("`aocs::rw` is already defined"),
        "{node_onto_item}"
    );
    assert!(
        figure_onto_node.contains("`root` is already defined"),
        "{figure_onto_node}"
    );

    client.shutdown();
}

#[test]
fn renaming_an_item_takes_the_checks_of_renaming_a_node() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let (file, term) = rw_declaration();

    // Act
    let namespace = refusal(request_rename(
        &client,
        2,
        temp.path(),
        file,
        term,
        "power::rw",
    ));
    let invalid = refusal(request_rename(&client, 3, temp.path(), file, term, "1st"));
    let same = request_rename(&client, 4, temp.path(), file, term, "rw");
    // The words of the items are no keywords: one is an id like another.
    let word = request_rename(&client, 5, temp.path(), file, term, "table");

    // Assert
    assert!(
        namespace.contains("does not move a block between namespaces"),
        "{namespace}"
    );
    assert!(invalid.contains("not a valid id"), "{invalid}");
    assert_eq!(
        same.response_result.expect("no refusal"),
        serde_json::Value::Null
    );
    assert!(word.response_result.is_ok());

    client.shutdown();
}

fn complete(client: &Client, id: i32, uri: &Uri, at: Position) -> Vec<CompletionItem> {
    client.request::<Completion>(
        id,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": at,
        }),
    );
    serde_json::from_value(result_of(client, id)).expect("a completion list")
}

/// The labels in the order the editor shows them: by the sort text, or the
/// label where there is none.
fn in_order(items: &[CompletionItem]) -> Vec<&str> {
    let mut sorted: Vec<&CompletionItem> = items.iter().collect();
    sorted.sort_by_key(|item| item.sort_text.as_deref().unwrap_or(&item.label));
    sorted.into_iter().map(|item| item.label.as_str()).collect()
}

/// The position right after the one place `written` stands in `text`.
fn after(text: &str, written: &str) -> Position {
    assert_eq!(text.matches(written).count(), 1, "`{written}`");
    position_at(
        text,
        text.find(written).expect("written once") + written.len(),
    )
}

#[test]
fn a_description_offers_the_items_after_the_at_sign_as_a_reference_from_the_file_writes_them() {
    // Arrange: a reference being typed in the description at the root.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = ROOT.replace("Each {@aocs::rw} is", "Each {@aocs::rw} and {@ is");
    client.open(&uri, &text);

    // Act
    let items = complete(&client, 2, &uri, after(&text, "and {@"));

    // Assert: the figure of the root first, by its bare id, and the items
    // of `aocs` by their full ids.
    assert_eq!(in_order(&items), ["layout", "aocs::budget", "aocs::rw"]);
    let rw = items
        .iter()
        .find(|item| item.label == "aocs::rw")
        .expect("the term");
    assert_eq!(rw.detail.as_deref(), Some("term \"reaction wheel\""));
    let Some(Documentation::MarkupContent(body)) = &rw.documentation else {
        panic!("expected the body, got {:?}", rw.documentation);
    };
    assert_eq!(body.value, "A reaction wheel, with a margin of {$margin}.");
    let Some(CompletionTextEdit::Edit(edit)) = &rw.text_edit else {
        panic!("expected a text edit, got {:?}", rw.text_edit);
    };
    assert_eq!(edit.new_text, "aocs::rw}");
    let figure = items
        .iter()
        .find(|item| item.label == "layout")
        .expect("the figure");
    assert_eq!(
        figure.detail.as_deref(),
        Some("figure \"Figure 1 {@aocs::rw}\"")
    );

    client.shutdown();
}

#[test]
fn a_reference_from_a_namespace_is_offered_the_bare_id_there_and_the_root_with_its_colons() {
    // Arrange: a reference being typed in the description of `aocs::wheels`,
    // with the namespace already written, inside braces the editor closed.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "aocs/wheels.inka");
    let text = WHEELS.replace("Four {@rw} units", "Four {@rw} units of {@aocs::b}");
    client.open(&uri, &text);

    // Act
    let at = after(&text, "of {@aocs::b");
    let items = complete(&client, 2, &uri, at);

    // Assert: every item, for the editor to filter by what is typed; the
    // edit replaces the whole id as written and adds no second brace.
    assert_eq!(in_order(&items), ["budget", "rw", "::layout"]);
    let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else {
        panic!("expected a text edit, got {:?}", items[0].text_edit);
    };
    assert_eq!(
        edit.range,
        Range::new(after(&text, "of {@"), at),
        "the id as written is what the completion replaces"
    );
    assert!(items.iter().all(|item| {
        matches!(&item.text_edit, Some(CompletionTextEdit::Edit(edit)) if edit.new_text == item.label)
    }));

    client.shutdown();
}

/// The text edit of the candidate labelled `label`.
fn edit_of<'a>(items: &'a [CompletionItem], label: &str) -> &'a lsp_types::TextEdit {
    let item = items
        .iter()
        .find(|item| item.label == label)
        .unwrap_or_else(|| panic!("`{label}` is offered"));
    let Some(CompletionTextEdit::Edit(edit)) = &item.text_edit else {
        panic!("expected a text edit, got {:?}", item.text_edit);
    };
    edit
}

#[test]
fn completing_inside_a_reference_replaces_the_whole_id_and_keeps_its_brace() {
    // Arrange: the cursor inside the id of `{@rw}` and at its end, in the
    // namespace of the term.
    let temp = project();
    let client = Client::start();
    let wheels = uri(temp.path(), "aocs/wheels.inka");
    client.open(&wheels, WHEELS);
    let id = spot("aocs/wheels.inka", "Four {@rw", "rw");
    let middle = Position::new(id.start.line, id.start.character + 1);

    // Act
    let inside_id = complete(&client, 2, &wheels, middle);
    let at_end = complete(&client, 3, &wheels, id.end);

    // Assert: `{@r|w}` and `{@rw|}` both become `{@rw}`, not `{@rw}w}`.
    for (asked, items) in [("inside", &inside_id), ("at the end", &at_end)] {
        let edit = edit_of(items, "rw");
        assert_eq!(edit.range, id, "{asked}");
        assert_eq!(edit.new_text, "rw", "{asked}");
    }

    client.shutdown();
}

#[test]
fn completing_inside_a_qualified_reference_replaces_its_namespaces_too() {
    // Arrange: the cursor before the last letter of `{@aocs::rw}`, at the
    // root.
    let temp = project();
    let client = Client::start();
    let root = uri(temp.path(), "a.inka");
    client.open(&root, ROOT);
    let id = spot("a.inka", "Each {@aocs::rw", "aocs::rw");
    let at = Position::new(id.end.line, id.end.character - 1);

    // Act
    let items = complete(&client, 2, &root, at);

    // Assert
    let edit = edit_of(&items, "aocs::rw");
    assert_eq!(edit.range, id);
    assert_eq!(edit.new_text, "aocs::rw");

    client.shutdown();
}

#[test]
fn completing_a_reference_that_has_no_brace_leaves_the_text_after_the_cursor() {
    // Arrange: `{@r` typed in front of words of the description.
    let temp = project();
    let client = Client::start();
    let wheels = uri(temp.path(), "aocs/wheels.inka");
    let text = WHEELS.replace("Four {@rw} units", "Four {@rw} units {@rand so on");
    client.open(&wheels, &text);
    let at = after(&text, "units {@r");

    // Act
    let items = complete(&client, 2, &wheels, at);

    // Assert: the edit ends at the cursor and closes the reference.
    let edit = edit_of(&items, "rw");
    assert_eq!(edit.range, Range::new(after(&text, "units {@"), at));
    assert_eq!(edit.new_text, "rw}");

    client.shutdown();
}

#[test]
fn an_item_is_found_by_its_id_in_the_spelling_that_is_being_typed() {
    // Arrange: in `aocs`, the table `aocs::budget` being named by its bare
    // id, by its full id and from the root.
    let temp = project();
    let client = Client::start();
    let wheels = uri(temp.path(), "aocs/wheels.inka");

    for (index, typed) in ["b", "aocs::b", "::aocs::b"].into_iter().enumerate() {
        let text = WHEELS.replace(
            "Four {@rw} units",
            &format!("Four {{@rw}} units of {{@{typed}}}"),
        );
        if index == 0 {
            client.open(&wheels, &text);
        } else {
            client.change(&wheels, i32::try_from(index).expect("three") + 1, &text);
        }

        // Act
        let at = after(&text, &format!("of {{@{typed}"));
        let items = complete(
            &client,
            i32::try_from(index).expect("three") + 2,
            &wheels,
            at,
        );

        // Assert: `budget` is offered, the editor filters it by a text the
        // typed id is a prefix of, and what is inserted is the bare id over
        // all that was typed.
        let budget = items
            .iter()
            .find(|item| item.label == "budget")
            .unwrap_or_else(|| panic!("{typed}: `budget` is offered"));
        let filter = budget.filter_text.as_deref().unwrap_or(&budget.label);
        assert!(filter.starts_with(typed), "{typed}: filtered by `{filter}`");
        let edit = edit_of(&items, "budget");
        assert_eq!(edit.range, Range::new(after(&text, "of {@"), at), "{typed}");
        assert_eq!(edit.new_text, "budget", "{typed}");
        // An item of the root is found the same way.
        let figure = items
            .iter()
            .find(|item| item.label == "::layout")
            .unwrap_or_else(|| panic!("{typed}: `::layout` is offered"));
        let expected = match typed {
            "b" => None,
            "aocs::b" => Some("layout"),
            _ => Some("::layout"),
        };
        assert_eq!(figure.filter_text.as_deref(), expected, "{typed}");
    }

    client.shutdown();
}

#[test]
fn the_items_of_the_file_are_offered_while_a_new_fence_is_not_closed() {
    // Arrange: after the complete blocks of the file, a description that
    // ends in `{@`, its fence still open.
    let temp = project();
    let client = Client::start();
    let wheels = uri(temp.path(), "aocs/wheels.inka");
    let text = format!("{WHEELS}\nfiat next {{\n  ```\n  See {{@");
    client.open(&wheels, &text);

    // Act
    let items = complete(&client, 2, &wheels, position_at(&text, text.len()));

    // Assert: the term and the table declared above in this very file.
    assert_eq!(in_order(&items), ["budget", "rw", "::layout"]);
    assert_eq!(edit_of(&items, "rw").new_text, "rw}");

    client.shutdown();
}

#[test]
fn the_body_of_an_item_offers_the_other_items() {
    // Arrange: a reference being typed in the body of the term.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "aocs/wheels.inka");
    let text = WHEELS.replace("A reaction wheel,", "A reaction wheel {@,");
    client.open(&uri, &text);

    // Act
    let items = complete(&client, 2, &uri, after(&text, "A reaction wheel {@"));

    // Assert: not the term itself, which a reference would make a cycle.
    assert_eq!(in_order(&items), ["budget", "::layout"]);

    client.shutdown();
}

#[test]
fn a_comment_a_display_name_and_plain_text_offer_no_item() {
    // Arrange: `{@` typed in a comment, in a display name, and in a
    // description behind a word.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = ROOT
        .replace("// Literal here: {@layout}.", "// Literal here: {@")
        .replace("name: \"Figure 1 {@aocs::rw}\"", "name: \"Figure 1 {@\"")
        .replace("Where each {@aocs::rw} sits.", "Where each {@a b sits.");
    client.open(&uri, &text);

    // Act
    let comment = complete(&client, 2, &uri, after(&text, "Literal here: {@"));
    let name = complete(&client, 3, &uri, after(&text, "Figure 1 {@"));
    let prose = complete(&client, 4, &uri, after(&text, "Where each {@a b"));

    // Assert
    assert!(comment.is_empty(), "{comment:?}");
    assert!(name.is_empty(), "{name:?}");
    assert!(prose.is_empty(), "{prose:?}");

    client.shutdown();
}

#[test]
fn a_project_of_another_version_offers_no_item() {
    // Arrange
    let temp = project();
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\ninka-version = \"0.0.0\""),
    )
    .expect("manifest");
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = ROOT.replace("Each {@aocs::rw} is", "Each {@aocs::rw} and {@ is");
    client.open(&uri, &text);

    // Act
    let items = complete(&client, 2, &uri, after(&text, "and {@"));

    // Assert
    assert!(items.is_empty(), "{items:?}");

    client.shutdown();
}

#[test]
fn between_blocks_the_words_of_the_items_are_offered_after_the_modes() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = format!("{ROOT}\nt");
    client.open(&uri, &text);

    // Act
    let items = complete(&client, 2, &uri, position_at(&text, text.len()));

    // Assert
    assert_eq!(
        in_order(&items),
        [
            "bind",
            "fiat",
            "objective",
            "structure",
            "figure",
            "table",
            "term"
        ]
    );

    client.shutdown();
}

#[test]
fn an_item_is_offered_its_name_and_a_figure_also_its_file_and_no_property_of_a_node() {
    // Arrange: a figure and a term with their bodies only, and a figure
    // that has its name.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = concat!(
        "figure f {\n  ```\n  x\n  ```\n  \n}\n",
        "\n",
        "term t {\n  ```\n  x\n  ```\n  \n}\n",
        "\n",
        "figure g {\n  ```\n  x\n  ```\n  name: \"G\"\n  \n}\n",
    );
    client.open(&uri, text);

    // Act
    let figure = complete(&client, 2, &uri, Position::new(4, 2));
    let term = complete(&client, 3, &uri, Position::new(11, 2));
    let named = complete(&client, 4, &uri, Position::new(19, 2));

    // Assert
    assert_eq!(in_order(&figure), ["name", "file"]);
    let Some(CompletionTextEdit::Edit(edit)) = &figure[0].text_edit else {
        panic!("expected a text edit, got {:?}", figure[0].text_edit);
    };
    assert_eq!(edit.new_text, "name: ");
    assert_eq!(in_order(&term), ["name"]);
    assert_eq!(in_order(&named), ["file"]);

    client.shutdown();
}

#[test]
fn semantic_tokens_color_the_words_the_properties_and_the_references_of_the_items() {
    // Arrange
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");

    // Act
    client.request::<SemanticTokensFullRequest>(
        2,
        serde_json::json!({ "textDocument": { "uri": uri } }),
    );
    let tokens: SemanticTokens =
        serde_json::from_value(result_of(&client, 2)).expect("valid semantic tokens");

    // Assert: legend order is type=0, …, keyword=6, property=7; the
    // declaration modifier (bit 0) marks a definition. The `{@layout}` of
    // the comment and the `{@aocs::rw}` of the display name are no tokens.
    let mut absolute = Vec::new();
    let (mut line, mut start) = (0, 0);
    for token in &tokens.data {
        line += token.delta_line;
        start = if token.delta_line == 0 {
            start + token.delta_start
        } else {
            token.delta_start
        };
        absolute.push((
            line,
            start,
            token.length,
            token.token_type,
            token.token_modifiers_bitset,
        ));
    }
    assert_eq!(
        absolute,
        [
            (0, 10, 4, 0, 1),  // `root`, a type declaration
            (2, 9, 8, 0, 0),   // `aocs::rw` of `{@aocs::rw}`, a type reference
            (2, 27, 6, 0, 0),  // `layout` of `{@layout}`
            (4, 14, 12, 0, 0), // `aocs::wheels`, a type reference
            (8, 0, 6, 6, 0),   // `figure`, a keyword
            (8, 7, 6, 0, 1),   // `layout`, a type declaration
            (10, 15, 8, 0, 0), // `aocs::rw` in the caption
            (12, 2, 4, 7, 0),  // `name`, a property
            (13, 2, 4, 7, 0),  // `file`, a property
        ]
    );

    client.shutdown();
}

#[test]
fn a_reference_inside_markup_is_a_token_of_its_own_between_the_parts_of_the_markup() {
    // Arrange: a reference in bold text.
    let temp = project();
    let client = Client::start();
    let uri = uri(temp.path(), "a.inka");
    let text = ROOT.replace("Each {@aocs::rw} is", "**Each {@aocs::rw} is**");
    client.open(&uri, &text);
    client.receive_diagnostics();

    // Act
    client.request::<SemanticTokensFullRequest>(
        2,
        serde_json::json!({ "textDocument": { "uri": uri } }),
    );
    let tokens: SemanticTokens =
        serde_json::from_value(result_of(&client, 2)).expect("valid semantic tokens");

    // Assert: on line 2, bold up to the id, the id as a type, and bold
    // again to the end of the markup — no token overlaps another.
    let on_line: Vec<(u32, u32, u32)> = tokens
        .data
        .iter()
        .scan((0, 0), |(line, start), token| {
            *line += token.delta_line;
            *start = if token.delta_line == 0 {
                *start + token.delta_start
            } else {
                token.delta_start
            };
            Some((*line, *start, token.length, token.token_type))
        })
        .filter(|(line, ..)| *line == 2)
        .map(|(_, start, length, token_type)| (start, length, token_type))
        .collect();
    assert_eq!(
        on_line,
        [
            (2, 9, 2),  // `**Each {@`
            (11, 8, 0), // `aocs::rw`
            (19, 6, 2), // `} is**`
            (31, 6, 0), // `layout`
        ]
    );

    client.shutdown();
}

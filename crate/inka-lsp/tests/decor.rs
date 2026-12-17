//! Protocol-level coverage of the decoration surfaces: semantic tokens,
//! inlay hints, and code lenses, plus the code-lens refresh nudge.

mod common;

use std::path::{Path, PathBuf};

use lsp_server::Message;
use lsp_types::notification::DidChangeWatchedFiles;
use lsp_types::request::{CodeLensRequest, InlayHintRequest, SemanticTokensFullRequest};
use lsp_types::{
    CodeLens, InlayHint, InlayHintLabel, InlayHintTooltip, MarkupKind, Position, Range,
    SemanticTokens, Uri,
};

use inka_core::hash::LocalView;
use inka_core::storage::WorkingTree;

use common::{Client, MANIFEST, uri_of};

/// An argument whose description carries `CommonMark` worth tokenizing.
const MARKED_ARGUMENT: &str = concat!(
    "objective root {\n",
    "  ```\n",
    "  # Goal\n",
    "\n",
    "  holds **firmly** with `margin`\n",
    "  ```\n",
    "  supporters: leaf\n",
    "}\n",
);

const FIAT_ARGUMENT: &str = "fiat leaf {\n  ```\n  taken as given\n  ```\n}\n";

/// A two-file project: `a.inka` holds the marked objective, `b.inka` the leaf.
fn marked_project() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    let a = temp.path().join("argument/a.inka");
    let b = temp.path().join("argument/b.inka");
    std::fs::write(&a, MARKED_ARGUMENT).expect("a.inka");
    std::fs::write(&b, FIAT_ARGUMENT).expect("b.inka");
    (temp, a, b)
}

/// Undoes the wire's delta encoding into absolute
/// `(line, start, length, type, modifiers)` tuples.
fn decode(tokens: &SemanticTokens) -> Vec<(u32, u32, u32, u32, u32)> {
    let mut absolute = Vec::new();
    let (mut line, mut start) = (0, 0);
    for token in &tokens.data {
        line += token.delta_line;
        if token.delta_line == 0 {
            start += token.delta_start;
        } else {
            start = token.delta_start;
        }
        absolute.push((
            line,
            start,
            token.length,
            token.token_type,
            token.token_modifiers_bitset,
        ));
    }
    absolute
}

fn document(uri: &Uri) -> serde_json::Value {
    serde_json::json!({ "textDocument": { "uri": uri } })
}

#[test]
fn semantic_tokens_color_ids_and_description_markup() {
    // Arrange
    let (_temp, a, _b) = marked_project();
    let client = Client::start();
    let uri = uri_of(&a);
    client.open(&uri, MARKED_ARGUMENT);
    client.receive_diagnostics();

    // Act
    client.request::<SemanticTokensFullRequest>(2, document(&uri));
    let response = client.receive_response(2);

    // Assert: legend order is type=0, heading=1, bold=2, italic=3, code=4;
    // the declaration modifier (bit 0) marks the definition only.
    let tokens: SemanticTokens =
        serde_json::from_value(response.response_result.expect("tokens are answered"))
            .expect("valid semantic tokens");
    assert_eq!(
        decode(&tokens),
        [
            (0, 10, 4, 0, 1), // `root`, a type declaration
            (2, 2, 6, 1, 0),  // `# Goal`, a heading
            (4, 8, 10, 2, 0), // `**firmly**`, bold
            (4, 24, 8, 4, 0), // "`margin`", inline code
            (6, 14, 4, 0, 0), // `leaf`, a type reference
        ]
    );

    client.shutdown();
}

/// Whether `hint` is the one before a block's keyword that names its side,
/// which the tests of the hints on references leave aside.
fn names_a_side(hint: &InlayHint) -> bool {
    matches!(&hint.label, InlayHintLabel::String(label) if label == "(pro)" || label == "(con)")
}

#[test]
fn inlay_hints_carry_the_referenced_first_contract_line() {
    // Arrange
    let (_temp, a, _b) = marked_project();
    let client = Client::start();
    let uri = uri_of(&a);

    // Act: the visible range covers the whole file.
    client.request::<InlayHintRequest>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 7, "character": 1 },
            },
        }),
    );
    let response = client.receive_response(2);

    // Assert: one hint, right after the `leaf` reference, padded off the id,
    // beside the hints that name each block's side.
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    let hints: Vec<InlayHint> = hints
        .into_iter()
        .filter(|hint| !names_a_side(hint))
        .collect();
    assert_eq!(hints.len(), 1, "got {hints:?}");
    assert_eq!(hints[0].position, Position::new(6, 18));
    let InlayHintLabel::String(label) = &hints[0].label else {
        panic!("expected a plain string label, got {:?}", hints[0].label);
    };
    assert_eq!(label, "taken as given");
    assert_eq!(hints[0].padding_left, Some(true));

    client.shutdown();
}

#[test]
fn an_inlay_hint_follows_a_defeaters_entry_as_it_does_a_supporters_one() {
    // Arrange: a project of format 2 whose root lists `doubt` as a defeater.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(
        &a,
        concat!(
            "objective root {\n  ```\n  goal\n  ```\n  supporters: leaf\n  defeaters: doubt\n}\n",
            "fiat leaf {\n  ```\n  taken as given\n  ```\n}\n",
            "fiat doubt {\n  ```\n  the goal is too strong\n  and more\n  ```\n}\n",
        ),
    )
    .expect("a.inka");
    let client = Client::start();

    // Act: only the line of the `defeaters:` property is asked for.
    client.request::<InlayHintRequest>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&a) },
            "range": {
                "start": { "line": 5, "character": 0 },
                "end": { "line": 5, "character": 18 },
            },
        }),
    );
    let response = client.receive_response(2);

    // Assert: one hint, right after the `doubt` reference, padded off the
    // id, carrying the first line of the counterclaim.
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    assert_eq!(hints.len(), 1, "got {hints:?}");
    assert_eq!(hints[0].position, Position::new(5, 18));
    let InlayHintLabel::String(label) = &hints[0].label else {
        panic!("expected a plain string label, got {:?}", hints[0].label);
    };
    assert_eq!(label, "the goal is too strong");
    assert_eq!(hints[0].padding_left, Some(true));

    client.shutdown();
}

#[test]
fn inlay_hints_annotate_every_child_on_one_line() {
    // Arrange: one `supporters:` line naming two leaves.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(
        &a,
        concat!(
            "objective root {\n  ```\n  goal\n  ```\n  supporters: one, two\n}\n",
            "fiat one {\n  ```\n  first leaf\n  ```\n}\n",
            "fiat two {\n  ```\n  second leaf\n  and **more**\n  ```\n}\n",
        ),
    )
    .expect("a.inka");
    let client = Client::start();

    // Act
    client.request::<InlayHintRequest>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&a) },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 16, "character": 0 },
            },
        }),
    );
    let response = client.receive_response(2);

    // Assert: both references carry their own leaf's first line; only the
    // two-line contract, which the label cannot show whole, gets a Markdown
    // tooltip.
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    let seen: Vec<(Position, String, Option<String>)> = hints
        .into_iter()
        .filter(|hint| !names_a_side(hint))
        .map(|hint| {
            let InlayHintLabel::String(label) = hint.label else {
                panic!("expected a string label, got {:?}", hint.label);
            };
            let tooltip = hint.tooltip.map(|tooltip| {
                let InlayHintTooltip::MarkupContent(content) = tooltip else {
                    panic!("expected a Markdown tooltip, got {tooltip:?}");
                };
                assert_eq!(content.kind, MarkupKind::Markdown);
                content.value
            });
            (hint.position, label, tooltip)
        })
        .collect();
    assert_eq!(
        seen,
        [
            (Position::new(4, 17), "first leaf".to_owned(), None),
            (
                Position::new(4, 22),
                "second leaf".to_owned(),
                Some("second leaf\nand **more**".to_owned())
            ),
        ]
    );

    client.shutdown();
}

/// A project of format 2 with one file per entry of `files`, under
/// `argument/`. The paths come back in the order of `files`.
fn project_v2(files: &[(&str, &str)]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let paths = files
        .iter()
        .map(|(name, text)| {
            let path = temp.path().join("argument").join(name);
            std::fs::write(&path, text).expect("argument file");
            path
        })
        .collect();
    (temp, paths)
}

/// A block of `mode` whose contract is `id`, with the two lists as given
/// (an empty list is left out).
fn block(mode: &str, id: &str, supporters: &str, defeaters: &str) -> String {
    let list = |name: &str, entries: &str| {
        if entries.is_empty() {
            String::new()
        } else {
            format!("  {name}: {entries}\n")
        }
    };
    let lists = list("supporters", supporters) + &list("defeaters", defeaters);
    format!("{mode} {id} {{\n  ```\n  {id}\n  ```\n{lists}}}\n")
}

/// The side hints of the whole document at `uri`, as `(position, label)` in
/// document order. A side hint is told from an entry's hint by its label.
fn side_hints(client: &Client, id: i32, uri: &Uri) -> Vec<(Position, String)> {
    client.request::<InlayHintRequest>(
        id,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 1000, "character": 0 },
            },
        }),
    );
    let response = client.receive_response(id);
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    let mut sides: Vec<(Position, String)> = hints
        .into_iter()
        .filter_map(|hint| {
            let InlayHintLabel::String(label) = &hint.label else {
                panic!("expected a string label, got {:?}", hint.label);
            };
            if label != "(pro)" && label != "(con)" {
                return None;
            }
            // Before the keyword and padded off it, as in `(con) fiat`.
            assert_eq!(hint.padding_left, None, "{hint:?}");
            assert_eq!(hint.padding_right, Some(true), "{hint:?}");
            assert!(hint.tooltip.is_none(), "{hint:?}");
            Some((hint.position, label.clone()))
        })
        .collect();
    sides.sort_by_key(|(position, _)| (position.line, position.character));
    sides
}

#[test]
fn a_block_carries_its_side_before_its_keyword_also_across_files() {
    // Arrange: `root` rests on `leaf` and is argued against by `doubt`,
    // which is defined in another file, under a comment.
    let a_text = [
        block("objective", "root", "leaf", "doubt"),
        block("fiat", "leaf", "", ""),
    ]
    .concat();
    let b_text = format!("// a doubt\n{}", block("fiat", "doubt", "", ""));
    let (_temp, paths) = project_v2(&[("a.inka", &a_text), ("b.inka", &b_text)]);
    let client = Client::start();

    // Act
    let a = side_hints(&client, 2, &uri_of(&paths[0]));
    let b = side_hints(&client, 3, &uri_of(&paths[1]));

    // Assert: each hint is at the first column of the block's keyword, not
    // of the comment above it. The side of `doubt` follows from a list in
    // the other file.
    assert_eq!(
        a,
        [
            (Position::new(0, 0), "(pro)".to_owned()), // objective root
            (Position::new(7, 0), "(pro)".to_owned()), // fiat leaf
        ]
    );
    assert_eq!(b, [(Position::new(1, 0), "(con)".to_owned())]);

    client.shutdown();
}

#[test]
fn a_side_hint_is_answered_only_for_a_keyword_in_the_asked_range() {
    // Arrange
    let text = [
        block("objective", "root", "leaf", "doubt"),
        block("fiat", "leaf", "", ""),
        block("fiat", "doubt", "", ""),
    ]
    .concat();
    let (_temp, paths) = project_v2(&[("a.inka", &text)]);
    let client = Client::start();

    // Act: only the lines of `doubt` are asked for.
    client.request::<InlayHintRequest>(
        2,
        serde_json::json!({
            "textDocument": { "uri": uri_of(&paths[0]) },
            "range": {
                "start": { "line": 12, "character": 0 },
                "end": { "line": 17, "character": 0 },
            },
        }),
    );
    let response = client.receive_response(2);

    // Assert
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    assert_eq!(hints.len(), 1, "got {hints:?}");
    assert_eq!(hints[0].position, Position::new(12, 0));
    let InlayHintLabel::String(label) = &hints[0].label else {
        panic!("expected a plain string label, got {:?}", hints[0].label);
    };
    assert_eq!(label, "(con)");

    client.shutdown();
}

#[test]
fn a_supporter_of_a_defeater_is_hinted_con_and_a_defeater_of_a_defeater_pro() {
    // Arrange: `doubt` argues against `root`; `ground` supports `doubt`, and
    // `answer` argues against it.
    let text = [
        block("objective", "root", "leaf", "doubt"),
        block("structure", "doubt", "ground", "answer"),
        block("fiat", "ground", "", ""),
        block("fiat", "answer", "", ""),
        block("fiat", "leaf", "", ""),
    ]
    .concat();
    let (_temp, paths) = project_v2(&[("a.inka", &text)]);
    let client = Client::start();

    // Act
    let sides = side_hints(&client, 2, &uri_of(&paths[0]));

    // Assert
    assert_eq!(
        sides,
        [
            (Position::new(0, 0), "(pro)".to_owned()), // objective root
            (Position::new(7, 0), "(con)".to_owned()), // structure doubt
            (Position::new(14, 0), "(con)".to_owned()), // fiat ground
            (Position::new(19, 0), "(pro)".to_owned()), // fiat answer
            (Position::new(24, 0), "(pro)".to_owned()), // fiat leaf
        ]
    );

    client.shutdown();
}

#[test]
fn a_block_reachable_on_both_sides_gets_no_side_hint() {
    // Arrange: `shared` supports `root`, on the pro side, and supports
    // `doubt`, on the con side.
    let text = [
        block("objective", "root", "shared", "doubt"),
        block("structure", "doubt", "shared", ""),
        block("fiat", "shared", "", ""),
    ]
    .concat();
    let (_temp, paths) = project_v2(&[("a.inka", &text)]);
    let client = Client::start();

    // Act
    let sides = side_hints(&client, 2, &uri_of(&paths[0]));

    // Assert: the other blocks keep their hints; `shared`, at line 13, has
    // none.
    assert_eq!(
        sides,
        [
            (Position::new(0, 0), "(pro)".to_owned()), // objective root
            (Position::new(7, 0), "(con)".to_owned()), // structure doubt
        ]
    );

    client.shutdown();
}

#[test]
fn editing_a_defeaters_list_updates_the_side_hints_of_the_blocks_that_changed_side() {
    // Arrange: `claim` supports `root`, and `detail` supports `claim`, which
    // is defined in another file. `base` supports `root` throughout, as an
    // objective must list a supporter.
    let argument = |supporters: &str, defeaters: &str| {
        [
            block("objective", "root", supporters, defeaters),
            block("fiat", "detail", "", ""),
            block("fiat", "base", "", ""),
        ]
        .concat()
    };
    let b_text = block("structure", "claim", "detail", "");
    let before = argument("base, claim", "");
    let (_temp, paths) = project_v2(&[("a.inka", &before), ("b.inka", &b_text)]);
    let client = Client::start_with(serde_json::json!({
        "workspace": { "inlayHint": { "refreshSupport": true } }
    }));
    let (a, b) = (uri_of(&paths[0]), uri_of(&paths[1]));
    let pro = |line| (Position::new(line, 0), "(pro)".to_owned());
    let con = |line| (Position::new(line, 0), "(con)".to_owned());
    assert_eq!(side_hints(&client, 2, &a), [pro(0), pro(6), pro(11)]);
    assert_eq!(side_hints(&client, 3, &b), [pro(0)]);

    // Act: in the open buffer, `claim` moves from `supporters:` to
    // `defeaters:`.
    client.open(&a, &argument("base", "claim"));

    // Assert: the client is asked to pull its hints again, and both `claim`,
    // in the file that was not edited, and `detail` under it are now on the
    // con side. The list adds a line to `root`.
    assert_eq!(
        next_server_request(&client).method,
        "workspace/inlayHint/refresh"
    );
    assert_eq!(side_hints(&client, 4, &a), [pro(0), con(7), pro(12)]);
    assert_eq!(side_hints(&client, 5, &b), [con(0)]);

    // Act: the entry is removed from the list.
    client.change(&a, 2, &argument("base", ""));

    // Assert: no objective reaches the two blocks, so they have no side.
    assert_eq!(
        next_server_request(&client).method,
        "workspace/inlayHint/refresh"
    );
    assert_eq!(side_hints(&client, 6, &a), [pro(0), pro(11)]);
    assert_eq!(side_hints(&client, 7, &b), []);

    client.shutdown();
}

/// Every hint of the whole document at `uri`, as `(position, label)` in
/// document order.
fn all_hints(client: &Client, id: i32, uri: &Uri) -> Vec<(Position, String)> {
    client.request::<InlayHintRequest>(
        id,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 1000, "character": 0 },
            },
        }),
    );
    let response = client.receive_response(id);
    let hints: Vec<InlayHint> =
        serde_json::from_value(response.response_result.expect("hints are answered"))
            .expect("valid inlay hints");
    let mut seen: Vec<(Position, String)> = hints
        .into_iter()
        .map(|hint| {
            let InlayHintLabel::String(label) = hint.label else {
                panic!("expected a string label, got {:?}", hint.label);
            };
            (hint.position, label)
        })
        .collect();
    seen.sort_by_key(|(position, _)| (position.line, position.character));
    seen
}

#[test]
fn a_duplicated_id_takes_the_side_hint_from_its_definitions_and_the_blocks_below_them() {
    // Arrange: a project of format 2 that defines `mid` twice, so the graph
    // does not build. The first definition lists `first`, the second
    // `second`; `kept` and `doubt` are listed by `root` alone.
    let text = [
        block("objective", "root", "mid, kept", "doubt"),
        block("structure", "mid", "first", ""),
        block("structure", "mid", "second", ""),
        block("fiat", "first", "", ""),
        block("fiat", "second", "", ""),
        block("fiat", "kept", "", ""),
        block("fiat", "doubt", "", ""),
    ]
    .concat();
    let (_temp, paths) = project_v2(&[("a.inka", &text)]);
    let client = Client::start();

    // Act
    let hints = all_hints(&client, 2, &uri_of(&paths[0]));

    // Assert: the blocks no definition of `mid` leads to keep their side.
    // Neither definition of `mid` (lines 7 and 13) carries one, nor do
    // `first` (line 19) and `second` (line 24) below them. The entries
    // naming a block defined once keep their hints; the one naming `mid`
    // has none, as it had before sides were hinted.
    assert_eq!(
        hints,
        [
            (Position::new(0, 0), "(pro)".to_owned()), // objective root
            (Position::new(4, 23), "kept".to_owned()),
            (Position::new(5, 18), "doubt".to_owned()),
            (Position::new(11, 19), "first".to_owned()),
            (Position::new(17, 20), "second".to_owned()),
            (Position::new(29, 0), "(pro)".to_owned()), // fiat kept
            (Position::new(34, 0), "(con)".to_owned()), // fiat doubt
        ]
    );

    client.shutdown();
}

#[test]
fn a_reference_to_nothing_takes_no_side_hint_away() {
    // Arrange: a project of format 2 whose root lists `ghost`, which no
    // block defines, so the graph does not build. No block lists `lost`.
    let text = [
        block("objective", "root", "leaf, ghost", "doubt"),
        block("fiat", "leaf", "", ""),
        block("fiat", "doubt", "", ""),
        block("fiat", "lost", "", ""),
    ]
    .concat();
    let (_temp, paths) = project_v2(&[("a.inka", &text)]);
    let client = Client::start();

    // Act
    let hints = all_hints(&client, 2, &uri_of(&paths[0]));

    // Assert: every block a defined entry leads to carries its side, and
    // the entries naming them keep their hints. `lost` (line 17), which no
    // objective reaches, has no side: the entry that names nothing is not
    // taken to mean it.
    assert_eq!(
        hints,
        [
            (Position::new(0, 0), "(pro)".to_owned()), // objective root
            (Position::new(4, 18), "leaf".to_owned()),
            (Position::new(5, 18), "doubt".to_owned()),
            (Position::new(7, 0), "(pro)".to_owned()), // fiat leaf
            (Position::new(12, 0), "(con)".to_owned()), // fiat doubt
        ]
    );

    client.shutdown();
}

#[test]
fn code_lenses_follow_the_acceptance_state() {
    // Arrange
    let (temp, a, b) = marked_project();
    let client = Client::start();
    let uri = uri_of(&a);

    // Act & Assert: not accepted, the objective is blamed for itself.
    let lenses = request_lenses(&client, 2, &uri);
    assert_eq!(lenses.len(), 1);
    assert_eq!(
        lenses[0].range,
        Range::new(Position::new(0, 10), Position::new(0, 14))
    );
    assert_eq!(
        lens_title(&lenses[0]),
        "✗ no acceptance covers the current content"
    );

    // Both nodes accepted, both files read established.
    accept_all(temp.path(), "alice");
    let accepted = request_lenses(&client, 3, &uri);
    assert_eq!(lens_title(&accepted[0]), "✓ established");
    let leaf = request_lenses(&client, 4, &uri_of(&b));
    assert_eq!(lens_title(&leaf[0]), "✓ established");

    client.shutdown();
}

/// The argument of the format-2 lens test: `root` rests on `leaf`, `leaf` is
/// argued against by `doubt`, and `doubt` is answered by `answer`.
fn argued(doubt: &str) -> String {
    format!(
        "objective root {{\n  ```\n  the goal\n  ```\n  supporters: leaf\n}}\n\
         fiat leaf {{\n  ```\n  taken as given\n  ```\n  defeaters: doubt\n}}\n\
         fiat doubt {{\n  ```\n  {doubt}\n  ```\n  defeaters: answer\n}}\n\
         fiat answer {{\n  ```\n  it was measured\n  ```\n}}\n"
    )
}

#[test]
fn in_a_project_of_format_2_a_lens_follows_the_hash_that_covers_the_direct_defeaters() {
    // Arrange: a project of format 2, every node accepted the way the served
    // page records an acceptance — through the core, so the record is whatever
    // this format's store takes and names the hash this format computes.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(&a, argued("it was never given")).expect("a.inka");
    let argument = inka_core::argument::load_argument(temp.path()).expect("the project loads");
    for node in &argument.view.nodes {
        let hash = LocalView::of_node(&argument.view, node, None)
            .expect("nodes here carry no evidence")
            .view_hash();
        let response = inka_core::wire::decide(
            temp.path(),
            "alice",
            inka_core::wire::DecisionRequest {
                target: Some(node.id.clone()),
                view_hash: Some(hash.to_string()),
                side: node.side,
                decision: match node.side {
                    Some(inka_core::graph::Side::Con) => {
                        inka_core::wire::DecisionData::Resolved { comment: None }
                    }
                    _ => inka_core::wire::DecisionData::Accept { comment: None },
                },
            },
            "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
            inka_core::identity::Issuers::shipped(),
            None,
        );
        assert!(
            matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
            "{}",
            node.id
        );
    }
    let client = Client::start();
    let uri = uri_of(&a);
    let titles = |id: i32| -> Vec<String> {
        request_lenses(&client, id, &uri)
            .iter()
            .map(lens_title)
            .collect()
    };

    // Act & Assert: the acceptances name the hashes of this format, so every
    // block reads established — in file order: root, leaf, doubt, answer.
    assert_eq!(titles(2), ["✓ established"; 4]);

    // Act: reword the direct defeater of `leaf`, in the open buffer.
    client.open(&uri, &argued("it was never shown to be given"));

    // Assert: the defeater's own acceptance is of the earlier text, and so is
    // the acceptance of the node that lists it, whose local view holds that
    // text. The root lists `leaf`, whose text did not change: its acceptance
    // stands, and it fails only through what it lists. The answer is as it
    // was.
    let stale = "✗ changed since accepted: ? alice in inka serve accepted an earlier version";
    assert_eq!(
        titles(3),
        [
            "✗ a child is not established",
            stale,
            stale,
            "✓ established"
        ]
    );

    client.shutdown();
}

/// Records `decision` on `target` by `approver` the way the served page
/// does, in the project of format 2 at `root`.
fn decide_v2(root: &Path, approver: &str, target: &str, decision: inka_core::wire::DecisionData) {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    let node = argument.view.node(target).expect("the target is projected");
    let hash = LocalView::of_node(&argument.view, node, None)
        .expect("nodes here carry no evidence")
        .view_hash();
    let response = inka_core::wire::decide(
        root,
        approver,
        inka_core::wire::DecisionRequest {
            target: Some(target.to_owned()),
            view_hash: Some(hash.to_string()),
            side: node.side,
            decision,
        },
        "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
        inka_core::identity::Issuers::shipped(),
        None,
    );
    assert!(
        matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
        "{target}"
    );
}

#[test]
fn in_a_project_of_format_2_a_lens_follows_a_hold_from_its_record_to_its_release() {
    use inka_core::record::v2::{Label, Record as RecordV2, RecordFields as FieldsV2};
    use inka_core::records;
    use inka_core::wire::DecisionData;

    // Arrange: a project of format 2 with every node accepted.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(&a, argued("it was never given")).expect("a.inka");
    for id in ["root", "leaf", "doubt", "answer"] {
        // The counterclaim is on the con side, and takes a resolved.
        let decision = if id == "doubt" {
            DecisionData::Resolved { comment: None }
        } else {
            DecisionData::Accept { comment: None }
        };
        decide_v2(temp.path(), "alice", id, decision);
    }
    let client = Client::start();
    let uri = uri_of(&a);
    let titles = |id: i32| -> Vec<String> {
        request_lenses(&client, id, &uri)
            .iter()
            .map(lens_title)
            .collect()
    };
    // In file order: root, leaf, doubt, answer.
    assert_eq!(titles(2), ["✓ established"; 4]);

    // Act: bob holds the root.
    decide_v2(
        temp.path(),
        "bob",
        "root",
        DecisionData::Hold {
            comment: "the goal is too wide".to_owned(),
        },
    );

    // Assert: the lens of the root gives the hold as the reason, whatever
    // accepts the root, and no other lens moves.
    assert_eq!(
        titles(3),
        [
            "✗ on hold by ? bob in inka serve, placed on objective:root: the goal is too wide",
            "✓ established",
            "✓ established",
            "✓ established",
        ]
    );

    // Act: a release that names the hold, which no command writes yet.
    let store = temp.path().join(records::RECORDS_DIR);
    let hold = records::load_dir(&store, inka_core::identity::Issuers::shipped())
        .expect("the store loads")
        .into_iter()
        .find(|record| record.label() == Label::Hold)
        .expect("the hold was written");
    let release = RecordV2::new(FieldsV2 {
        target: hold.target().clone(),
        view_hash: hold.view_hash(),
        side: hold.side(),
        label: Label::Release,
        comment: Some("the goal was narrowed in review".to_owned()),
        re: Some(hold.id()),
        ancestors: hold.ancestors().to_vec(),
        tags: hold.tags().to_vec(),
        approver: "carol".to_owned(),
        timestamp: "2026-11-05T00:00:00Z".parse().expect("valid timestamp"),
        phase: hold
            .phase()
            .expect("a record v2 names its phase")
            .to_owned(),
        until: None,
        policy_hash: None,
        frontend: hold.frontend(),
        signature: None,
    })
    .expect("a valid release");
    records::append(&WorkingTree::new(temp.path()), &store, &release).expect("the release appends");

    // Assert: the acceptances of the root count again.
    assert_eq!(titles(4), ["✓ established"; 4]);

    client.shutdown();
}

#[test]
fn a_policy_that_is_not_formal_is_one_lens_above_the_verdicts() {
    // Arrange: a project of format 3 under a policy no one has accepted.
    let (temp, a, _b) = marked_project();
    std::fs::write(
        temp.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("manifest");
    std::fs::write(
        temp.path().join("project.inkapolicy"),
        "role chief { carol }\n",
    )
    .expect("policy");
    let client = Client::start();
    let uri = uri_of(&a);

    // Act: before any part of the policy is accepted, after the first, and
    // after each.
    let before = request_lenses(&client, 2, &uri);
    let argument = inka_core::argument::load_argument(temp.path()).expect("the project loads");
    let policy = argument.policy_canonical.as_ref().expect("a policy");
    let store = inka_core::records::store_dir(temp.path(), argument.view.format);
    let storage = WorkingTree::new(temp.path());
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: "founder",
        phase: "",
        policy_canonical: Some(policy),
        frontend: inka_core::record::v2::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    let mut after_the_first = Vec::new();
    for (part, id) in policy.parts.iter().zip(3..) {
        inka_core::recording::apply_on_part(
            &reviewer,
            inka_core::recording::PartOperation::Accept {
                part: part.name.clone(),
                comment: None,
            },
            inka_core::recording::Replaced::None,
            "2026-12-01T00:00:00Z".parse().expect("valid timestamp"),
        )
        .expect("the part is accepted");
        if after_the_first.is_empty() {
            after_the_first = request_lenses(&client, id, &uri);
        }
    }
    let after = request_lenses(&client, 9, &uri);

    // Assert: the notice is pinned to the first line, and the verdict of
    // the block is still given below it.
    let titles = |lenses: &[CodeLens]| -> Vec<String> { lenses.iter().map(lens_title).collect() };
    assert_eq!(
        titles(&before),
        [
            "✗ the policy is not accepted: no acceptance of a part names a version to replace yet",
            "✗ no acceptance covers the current content"
        ]
    );
    assert_eq!(
        titles(&after_the_first),
        [
            "✗ the policy is not accepted: acceptances are missing of list",
            "✗ no acceptance covers the current content"
        ]
    );
    assert_eq!(before[0].range, Range::default());
    assert_eq!(
        titles(&after),
        ["✗ no acceptance covers the current content"]
    );

    client.shutdown();
}

/// The hash of the version of the policy in the file of the project at
/// `root`.
fn policy_version(root: &Path) -> inka_core::hash::ViewHash {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    argument.policy_canonical.expect("a policy").version
}

/// Records `operation` on a part of the policy in the file of the project
/// at `root` for `reviewer`, the record naming the version `replaced`
/// states.
fn record_on_part(
    root: &Path,
    reviewer: &str,
    operation: inka_core::recording::PartOperation,
    replaced: inka_core::recording::Replaced,
) {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    let policy = argument.policy_canonical.as_ref().expect("a policy");
    let store = inka_core::records::store_dir(root, argument.view.format);
    let storage = WorkingTree::new(root);
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: reviewer,
        phase: "",
        policy_canonical: Some(policy),
        frontend: inka_core::record::v2::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    inka_core::recording::apply_on_part(
        &reviewer,
        operation,
        replaced,
        "2026-12-01T00:00:00Z".parse().expect("valid timestamp"),
    )
    .expect("the record on the part is written");
}

#[test]
fn a_version_named_as_replaced_that_is_not_formal_is_said_in_the_lens_of_the_policy() {
    use inka_core::recording::{PartOperation, Replaced};

    // Arrange: a project of format 3 whose first version of the policy is
    // formal, each part accepted under no policy. A second version adds a
    // chief, and a third one more, each accepted to replace the one
    // before.
    let (temp, a, _b) = marked_project();
    let root = temp.path();
    std::fs::write(
        root.join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("manifest");
    let policy = root.join("project.inkapolicy");
    let accept = |part: &str| PartOperation::Accept {
        part: part.to_owned(),
        comment: None,
    };
    std::fs::write(&policy, "role chief { carol }\n").expect("policy");
    let first = policy_version(root);
    for part in ["role:chief", "list"] {
        record_on_part(root, "founder", accept(part), Replaced::None);
    }
    std::fs::write(&policy, "role chief { carol, dave }\n").expect("policy");
    let second = policy_version(root);
    record_on_part(
        root,
        "carol",
        accept("role:chief"),
        Replaced::Version(first),
    );
    std::fs::write(&policy, "role chief { carol, dave, erin }\n").expect("policy");
    record_on_part(
        root,
        "carol",
        accept("role:chief"),
        Replaced::Version(second),
    );
    let client = Client::start();
    let uri = uri_of(&a);

    // Act: the list, which every version has with the same hash, is held
    // with the first version in the file. The hold names that version: the
    // second, which the acceptance of the third names, is kept out, and
    // the third with it.
    let adopted = request_lenses(&client, 2, &uri);
    std::fs::write(&policy, "role chief { carol }\n").expect("policy");
    record_on_part(
        root,
        "erin",
        PartOperation::Hold {
            part: "list".to_owned(),
            comment: Some("not yet".to_owned()),
        },
        Replaced::None,
    );
    std::fs::write(&policy, "role chief { carol, dave, erin }\n").expect("policy");
    let held = request_lenses(&client, 3, &uri);

    // Assert: nothing is said of the policy while it is formal; then that
    // the version named is not formal, with the part whose hold keeps it
    // out, and the part of the version in the file that is on hold.
    let titles = |lenses: &[CodeLens]| -> Vec<String> { lenses.iter().map(lens_title).collect() };
    assert_eq!(
        titles(&adopted),
        ["✗ no acceptance covers the current content"]
    );
    assert_eq!(
        titles(&held),
        [
            "✗ the policy is not accepted; a version named as replaced is not formal, kept out \
             by holds on list; on hold: list",
            "✗ no acceptance covers the current content"
        ]
    );

    client.shutdown();
}

#[test]
fn an_unreadable_records_file_is_one_loud_lens() {
    // Arrange: a record line no loader accepts.
    let (temp, a, _b) = marked_project();
    std::fs::create_dir_all(temp.path().join("records")).expect("records dir");
    std::fs::write(temp.path().join("records/broken.jsonl"), "not a record\n")
        .expect("broken records");
    let client = Client::start();

    // Act
    let lenses = request_lenses(&client, 2, &uri_of(&a));

    // Assert: the file-level notice replaces every per-block verdict.
    assert_eq!(lenses.len(), 1);
    assert_eq!(lenses[0].range, Range::default());
    let title = lens_title(&lenses[0]);
    assert!(title.starts_with("records unreadable:"), "got: {title}");

    client.shutdown();
}

#[test]
fn a_signed_record_that_does_not_verify_is_one_loud_lens_until_it_is_replaced() {
    use inka_core::record::v2::{Record as RecordV2, RecordFields as FieldsV2};

    // Arrange: a project of format 2 whose one record is the acceptance of
    // `answer` by carol, signed, with a comment added after it was signed.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(&a, argued("it was never given")).expect("a.inka");
    decide_v2(
        temp.path(),
        "zed",
        "answer",
        inka_core::wire::DecisionData::Accept { comment: None },
    );
    let zed = temp.path().join("records/zed.jsonl");
    let unsigned = std::fs::read_to_string(&zed).expect("zed's file");
    std::fs::remove_file(&zed).expect("the file is removed");
    let written = RecordV2::from_line(unsigned.trim_end()).expect("the record reads");
    let fields = FieldsV2 {
        target: written.target().clone(),
        view_hash: written.view_hash(),
        side: written.side(),
        label: written.label(),
        comment: None,
        re: None,
        ancestors: written.ancestors().to_vec(),
        tags: written.tags().to_vec(),
        approver: "carol".to_owned(),
        timestamp: written.timestamp().clone(),
        phase: written
            .phase()
            .expect("a record v2 names its phase")
            .to_owned(),
        until: None,
        policy_hash: None,
        frontend: written.frontend(),
        signature: None,
    };
    let signed = inka_core::identity::test_issuer::signed(fields.clone(), "1001", 1);
    let tampered = RecordV2::new(FieldsV2 {
        comment: Some("added afterwards".to_owned()),
        signature: signed.signature().cloned(),
        ..fields
    })
    .expect("a valid record");
    let carol = temp.path().join("records/carol.jsonl");
    std::fs::write(
        &carol,
        format!("{}\n", serde_json::to_string(&tampered).expect("JSON")),
    )
    .expect("carol's file");
    let client = Client::start();
    let uri = uri_of(&a);

    // Act & Assert: one file-level notice that names the file and the line,
    // and no verdict of any node.
    let lenses = request_lenses(&client, 2, &uri);
    assert_eq!(lenses.len(), 1);
    assert_eq!(lenses[0].range, Range::default());
    let title = lens_title(&lenses[0]);
    assert!(title.starts_with("records unreadable:"), "got: {title}");
    assert!(
        title.contains("carol.jsonl:1: the signature of the record does not verify"),
        "got: {title}"
    );

    // Act: the record replaced by a valid unsigned one.
    std::fs::remove_file(&carol).expect("the file is removed");
    std::fs::write(&zed, unsigned).expect("zed's file");

    // Assert: a verdict on each block again, in file order: root, leaf,
    // doubt, answer.
    let titles: Vec<String> = request_lenses(&client, 3, &uri)
        .iter()
        .map(lens_title)
        .collect();
    assert_eq!(titles.len(), 4, "{titles:?}");
    assert!(
        titles.iter().all(|title| title.starts_with(['✓', '✗'])),
        "{titles:?}"
    );
    assert_eq!(titles[3], "✓ established");

    client.shutdown();
}

#[test]
fn a_watched_change_nudges_a_refresh_capable_client() {
    // Arrange: the client declares workspace/codeLens/refresh support.
    let (temp, _a, _b) = marked_project();
    let client = Client::start_with(serde_json::json!({
        "workspace": { "codeLens": { "refreshSupport": true } }
    }));

    // Act: an acceptance record appears on disk.
    accept_all(temp.path(), "alice");
    client.notify::<DidChangeWatchedFiles>(serde_json::json!({
        "changes": [{ "uri": uri_of(&temp.path().join("records/alice.jsonl")), "type": 1 }]
    }));

    // Assert: the server asks this client to re-request its lenses, as a
    // parameterless request.
    let request = next_server_request(&client);
    assert_eq!(request.method, "workspace/codeLens/refresh");
    assert!(request.params.is_null(), "got {:?}", request.params);

    client.shutdown();
}

#[test]
fn an_edit_in_another_file_nudges_both_lens_and_hint_refresh() {
    // Arrange: `a.inka`'s hint and lens depend on `leaf`, defined in `b.inka`.
    let (_temp, _a, b) = marked_project();
    let client = Client::start_with(serde_json::json!({
        "workspace": {
            "codeLens": { "refreshSupport": true },
            "inlayHint": { "refreshSupport": true },
        }
    }));

    // Act: an unsaved edit to the child's contract.
    client.open(&uri_of(&b), "fiat leaf {\n  ```\n  reworded\n  ```\n}\n");

    // Assert: both pulled surfaces are asked to re-request, so `a.inka`
    // picks up the new wording and hash without being touched.
    let methods = [
        next_server_request(&client).method,
        next_server_request(&client).method,
    ];
    assert_eq!(
        methods,
        ["workspace/codeLens/refresh", "workspace/inlayHint/refresh"]
    );

    client.shutdown();
}

#[test]
fn a_client_without_refresh_support_receives_no_requests() {
    // Arrange
    let (_temp, a, _b) = marked_project();
    let client = Client::start();
    let uri = uri_of(&a);

    // Act: an edit, then an ordinary request as a fence.
    client.open(&uri, MARKED_ARGUMENT);
    client.request::<CodeLensRequest>(2, document(&uri));

    // Assert: everything before the fence's response is a notification;
    // `receive_response` panics on any server-to-client request.
    let response = client.receive_response(2);
    assert!(response.response_result.is_ok());

    client.shutdown();
}

/// The next server-to-client request, skipping notifications.
#[test]
fn in_a_project_of_format_3_a_lens_follows_the_rules_of_the_policy() {
    // Arrange: a project of format 3 whose policy asks two reviewers of every
    // node, and one acceptance of each node.
    let temp = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
    std::fs::write(
        temp.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = []\n\n\
         [policy]\nfile = \"project.inkapolicy\"\n",
    )
    .expect("manifest");
    std::fs::write(
        temp.path().join("project.inkapolicy"),
        "phases { p0 }\ncurrent p0\n\naccept * {\n    require: any(2)\n}\n",
    )
    .expect("policy");
    let a = temp.path().join("argument/a.inka");
    std::fs::write(&a, format!("{MARKED_ARGUMENT}{FIAT_ARGUMENT}")).expect("a.inka");
    found_policy(temp.path(), "founder");
    accept_all(temp.path(), "alice");
    let client = Client::start();
    let uri = uri_of(&a);
    let titles = |id: i32| -> Vec<String> {
        request_lenses(&client, id, &uri)
            .iter()
            .map(lens_title)
            .collect()
    };

    // Act
    let by_one = titles(2);
    accept_all(temp.path(), "bob");
    let by_two = titles(3);

    // Assert: each lens names the rule that is not met, by its heading — in
    // file order: root, leaf.
    assert_eq!(
        by_one,
        ["✗ the acceptances do not meet the rule `accept *` of the policy"; 2]
    );
    assert_eq!(by_two, ["✓ established"; 2]);

    client.shutdown();
}

fn next_server_request(client: &Client) -> lsp_server::Request {
    loop {
        match client.receive() {
            Message::Request(request) => return request,
            Message::Notification(_) => {}
            Message::Response(response) => panic!("unexpected response: {response:?}"),
        }
    }
}

fn request_lenses(client: &Client, id: i32, uri: &Uri) -> Vec<CodeLens> {
    client.request::<CodeLensRequest>(id, document(uri));
    let response = client.receive_response(id);
    serde_json::from_value(response.response_result.expect("lenses are answered"))
        .expect("valid code lenses")
}

fn lens_title(lens: &CodeLens) -> String {
    let command = lens.command.as_ref().expect("a lens carries its title");
    assert!(command.command.is_empty(), "lenses are read-only");
    command.title.clone()
}

/// Accepts every node as `approver`, with hashes computed the way eval
/// computes them.
fn accept_all(root: &Path, approver: &str) {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    for node in &argument.view.nodes {
        let hash = LocalView::of_node(&argument.view, node, None)
            .expect("nodes here carry no evidence")
            .view_hash();
        let response = inka_core::wire::decide(
            root,
            approver,
            inka_core::wire::DecisionRequest {
                target: Some(node.id.clone()),
                view_hash: Some(hash.to_string()),
                side: node.side,
                decision: match node.side {
                    Some(inka_core::graph::Side::Con) => {
                        inka_core::wire::DecisionData::Resolved { comment: None }
                    }
                    _ => inka_core::wire::DecisionData::Accept { comment: None },
                },
            },
            "2026-11-04T00:00:00Z".parse().expect("valid timestamp"),
            inka_core::identity::Issuers::shipped(),
            None,
        );
        assert!(
            matches!(response, inka_core::wire::DecisionResponse::Recorded { .. }),
            "{}: {response:?}",
            node.id
        );
    }
}

/// Makes the policy of the project of format 3 at `root` formal as a first
/// version: `founder` accepts each of its parts, under no policy. Until then
/// a lens on the first line says that the policy is not accepted.
fn found_policy(root: &Path, founder: &str) {
    let argument = inka_core::argument::load_argument(root).expect("the project loads");
    let policy = argument
        .policy_canonical
        .as_ref()
        .expect("the project has a policy");
    let store = inka_core::records::store_dir(root, argument.view.format);
    let storage = inka_core::storage::WorkingTree::new(root);
    let reviewer = inka_core::review::Reviewer {
        storage: &storage,
        records_dir: &store,
        approver: founder,
        phase: &argument.manifest.phases.current,
        policy_canonical: Some(policy),
        frontend: inka_core::record::v2::Frontend::Review,
        issuers: inka_core::identity::Issuers::shipped(),
        device: None,
    };
    for (part, second) in policy.parts.iter().zip(0..) {
        inka_core::recording::apply_on_part(
            &reviewer,
            inka_core::recording::PartOperation::Accept {
                part: part.name.clone(),
                comment: None,
            },
            inka_core::recording::Replaced::None,
            format!("2026-12-01T00:00:{second:02}Z")
                .parse()
                .expect("valid timestamp"),
        )
        .expect("the part is accepted");
    }
}

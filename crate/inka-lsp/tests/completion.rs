//! Protocol-level tests for `textDocument/completion`: the editor gets block
//! ids, phases, and value keys from the open text even while it does not
//! parse, and nothing inside free text.

use lsp_types::request::Completion;
use lsp_types::{CompletionItem, CompletionTextEdit, Position, Range, Uri};

mod common;
use common::{Client, scenario_project, uri_of};

const MANIFEST: &str = concat!(
    "[project]\nname = \"t\"\n\n",
    "[phases]\norder = [\"PDR\", \"CDR\"]\ncurrent = \"PDR\"\n\n",
    "[values]\nfiles = [\"values.toml\"]\n",
);

/// A sibling file declaring a block that is still missing its `supporters:`,
/// so it does not parse — it is a child to offer all the same.
const SIBLING: &str = "structure half {\n    ```\n    Half written\n    ```\n}\n";

fn complete(client: &Client, id: i32, uri: &Uri, at: Position) -> Vec<CompletionItem> {
    client.request::<Completion>(
        id,
        serde_json::json!({
            "textDocument": { "uri": uri },
            "position": at,
        }),
    );
    let result = client
        .receive_response(id)
        .response_result
        .expect("the request succeeds");
    serde_json::from_value(result).expect("a completion list")
}

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    let mut labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    labels.sort_unstable();
    labels
}

/// A project with the manifest above, one value, and the sibling file; the
/// returned uri is the scenario's own argument file.
fn project() -> (tempfile::TempDir, Uri) {
    let (temp, argument) = scenario_project();
    std::fs::write(temp.path().join("inka.toml"), MANIFEST).expect("manifest");
    std::fs::write(temp.path().join("values.toml"), "mass = \"12 kg\"\n").expect("values");
    std::fs::write(temp.path().join("argument/b.inka"), SIBLING).expect("sibling");
    (temp, uri_of(&argument))
}

#[test]
fn supporters_offer_the_other_blocks_while_the_list_is_unfinished() {
    // Arrange: a trailing comma — the text does not parse.
    let (_temp, uri) = project();
    let client = Client::start();
    let text = concat!(
        "objective root {\n    ```\n    ok\n    ```\n    supporters:\n        leaf,\n        \n}\n",
        "\n",
        "fiat leaf {\n    ```\n    ok\n    ```\n}\n",
    );
    client.open(&uri, text);

    // Act
    let items = complete(&client, 2, &uri, Position::new(6, 8));

    // Assert: `half` from the sibling file; not `leaf` (listed) or `root`.
    assert_eq!(labels(&items), ["half"]);
    let half = &items[0];
    assert_eq!(half.detail.as_deref(), Some("structure"));
    client.shutdown();
}

#[test]
fn a_typed_prefix_is_what_the_completion_replaces() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    let text = concat!(
        "objective root {\n    ```\n    ok\n    ```\n    supporters: ha\n}\n",
        "\n",
        "fiat leaf {\n    ```\n    ok\n    ```\n}\n",
    );
    client.open(&uri, text);

    // Act
    let items = complete(&client, 2, &uri, Position::new(4, 18));

    // Assert: the editor filters by the prefix; the edit spans it.
    let half = items
        .iter()
        .find(|item| item.label == "half")
        .expect("`half` is offered");
    assert_eq!(
        half.text_edit,
        Some(CompletionTextEdit::Edit(lsp_types::TextEdit {
            range: Range::new(Position::new(4, 16), Position::new(4, 18)),
            new_text: "half".to_owned(),
        }))
    );
    client.shutdown();
}

#[test]
fn until_offers_the_phases_in_order() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(
        &uri,
        "fiat leaf {\n    ```\n    ok\n    ```\n    until: \n}\n",
    );

    // Act
    let items = complete(&client, 2, &uri, Position::new(4, 11));

    // Assert
    let phases: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|item| (item.label.as_str(), item.detail.as_deref()))
        .collect();
    assert_eq!(
        phases,
        [("PDR", Some("phase (current)")), ("CDR", Some("phase"))]
    );
    client.shutdown();
}

#[test]
fn a_block_body_offers_the_properties_its_mode_still_lacks() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(
        &uri,
        "bind b {\n    ```\n    ok\n    ```\n    until: PDR\n    \n}\n",
    );

    // Act
    let items = complete(&client, 2, &uri, Position::new(5, 4));

    // Assert: until: is there; defeaters:/test:/veriq: remain, inserted
    // with a colon.
    assert_eq!(labels(&items), ["defeaters", "test", "veriq"]);
    let test = items
        .iter()
        .find(|item| item.label == "test")
        .expect("test is offered");
    let Some(CompletionTextEdit::Edit(edit)) = &test.text_edit else {
        panic!("expected a text edit, got {:?}", test.text_edit);
    };
    assert_eq!(edit.new_text, "test: ");
    client.shutdown();
}

#[test]
fn a_structure_is_offered_supporters_and_not_its_earlier_name() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(&uri, "structure s {\n    ```\n    ok\n    ```\n    \n}\n");

    // Act
    let items = complete(&client, 2, &uri, Position::new(4, 4));

    // Assert: no `children`.
    assert_eq!(labels(&items), ["defeaters", "supporters", "until"]);
    client.shutdown();
}

#[test]
fn a_block_that_has_its_supporters_is_not_offered_them_again() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(
        &uri,
        "structure s {\n    ```\n    ok\n    ```\n    supporters: half\n    \n}\n",
    );

    // Act
    let items = complete(&client, 2, &uri, Position::new(5, 4));

    // Assert: the block has its supporters.
    assert_eq!(labels(&items), ["defeaters", "until"]);
    client.shutdown();
}

#[test]
fn a_project_of_format_2_is_offered_defeaters_on_every_mode() {
    // Arrange
    let (temp, uri) = project();
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\nformat = 2"),
    )
    .expect("manifest");
    let client = Client::start();
    let bodies = [
        (
            "objective o",
            vec!["defeaters", "promote", "supporters", "until"],
        ),
        ("structure s", vec!["defeaters", "supporters", "until"]),
        ("bind b", vec!["defeaters", "test", "until", "veriq"]),
        ("fiat f", vec!["defeaters", "promote", "until"]),
    ];

    for (id, (header, expected)) in (2..).zip(bodies) {
        client.open(
            &uri,
            &format!("{header} {{\n    ```\n    ok\n    ```\n    \n}}\n"),
        );

        // Act
        let items = complete(&client, id, &uri, Position::new(4, 4));

        // Assert
        assert_eq!(labels(&items), expected, "{header}");
    }
    client.shutdown();
}

#[test]
fn defeaters_offer_the_blocks_the_block_does_not_list_yet() {
    // Arrange: `leaf` is a supporter already, so it is no defeater to offer.
    let (_temp, uri) = project();
    let client = Client::start();
    let text = concat!(
        "objective root {\n    ```\n    ok\n    ```\n    supporters: leaf\n    defeaters: \n}\n",
        "\n",
        "fiat leaf {\n    ```\n    ok\n    ```\n}\n",
        "\n",
        "fiat doubt {\n    ```\n    ok\n    ```\n}\n",
    );
    client.open(&uri, text);

    // Act
    let items = complete(&client, 2, &uri, Position::new(5, 15));

    // Assert
    assert_eq!(labels(&items), ["doubt", "half"]);
    client.shutdown();
}

#[test]
fn a_description_offers_value_keys_after_the_dollar_only() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(
        &uri,
        "fiat leaf {\n    ```\n    Mass {$ and text\n    ```\n}\n",
    );

    // Act
    let keys = complete(&client, 2, &uri, Position::new(2, 11));
    let prose = complete(&client, 3, &uri, Position::new(2, 20));

    // Assert
    assert_eq!(labels(&keys), ["mass"]);
    assert_eq!(keys[0].detail.as_deref(), Some("12 kg"));
    let Some(CompletionTextEdit::Edit(edit)) = &keys[0].text_edit else {
        panic!("expected a text edit, got {:?}", keys[0].text_edit);
    };
    assert_eq!(edit.new_text, "mass}");
    assert!(prose.is_empty(), "plain text takes nothing, got {prose:?}");
    client.shutdown();
}

#[test]
fn a_project_of_another_version_offers_no_value_keys() {
    // Arrange: the same project, naming a version no inka is.
    let (temp, uri) = project();
    std::fs::write(
        temp.path().join("inka.toml"),
        MANIFEST.replace("name = \"t\"", "name = \"t\"\ninka-version = \"0.0.0\""),
    )
    .expect("manifest");
    let client = Client::start();
    client.open(
        &uri,
        "fiat leaf {\n    ```\n    Mass {$ and text\n    ```\n}\n",
    );

    // Act
    let keys = complete(&client, 2, &uri, Position::new(2, 11));

    // Assert: the values file is there, and this inka does not read it.
    assert!(keys.is_empty(), "no key is read, got {keys:?}");
    client.shutdown();
}

#[test]
fn between_blocks_the_mode_keywords_are_offered() {
    // Arrange
    let (_temp, uri) = project();
    let client = Client::start();
    client.open(&uri, "fiat leaf {\n    ```\n    ok\n    ```\n}\n\nst");

    // Act
    let items = complete(&client, 2, &uri, Position::new(6, 2));

    // Assert
    assert_eq!(labels(&items), ["bind", "fiat", "objective", "structure"]);
    client.shutdown();
}

/// A policy file in the root of the scenario project, open in the client
/// with `text`; the argument tags `#power` and `#safety`.
fn policy(client: &Client, text: &str) -> (tempfile::TempDir, Uri) {
    let (temp, _) = project();
    std::fs::write(
        temp.path().join("argument/tagged.inka"),
        "fiat tagged #power #safety {\n    ```\n    ok\n    ```\n}\n",
    )
    .expect("tagged file");
    let uri = uri_of(&temp.path().join("project.inkapolicy"));
    client.open(&uri, text);
    (temp, uri)
}

#[test]
fn a_policy_requirement_offers_the_roles_it_declares() {
    // Arrange: the rule is unfinished, so the file does not parse.
    let client = Client::start();
    let text = "role chief { alice }\nrole lead { bob }\naccept * {\n    require: role(\n";
    let (_temp, uri) = policy(&client, text);

    // Act
    let items = complete(&client, 2, &uri, Position::new(3, 18));

    // Assert
    assert_eq!(labels(&items), ["chief", "lead"]);
    client.shutdown();
}

#[test]
fn a_policy_offers_its_phases_in_order_after_current_and_in_fresh() {
    // Arrange
    let client = Client::start();
    let text = "phases { design, test, flight }\ncurrent \naccept * {\n    only: fresh(\n";
    let (_temp, uri) = policy(&client, text);

    // Act
    let after_current = complete(&client, 2, &uri, Position::new(1, 8));
    let in_fresh = complete(&client, 3, &uri, Position::new(3, 16));

    // Assert: in the order of `phases`, which the sort text keeps.
    for mut items in [after_current, in_fresh] {
        items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
        let names: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(names, ["design", "test", "flight"]);
    }
    client.shutdown();
}

#[test]
fn a_policy_tag_offers_the_tags_of_the_argument_and_of_the_policy() {
    // Arrange: `#late` is only in the policy; `#sa` is being typed.
    let client = Client::start();
    let text = "hold * held #late { only: signed }\naccept fiat * #sa";
    let (_temp, uri) = policy(&client, text);

    // Act
    let items = complete(&client, 2, &uri, Position::new(1, 17));

    // Assert: the names without `#`, replacing what follows it.
    assert_eq!(labels(&items), ["late", "power", "safety"]);
    let Some(CompletionTextEdit::Edit(edit)) = &items[0].text_edit else {
        panic!("a text edit");
    };
    assert_eq!(
        edit.range,
        Range::new(Position::new(1, 15), Position::new(1, 17))
    );
    client.shutdown();
}

#[test]
fn a_new_name_in_a_policy_is_offered_nothing() {
    // Arrange
    let client = Client::start();
    let (_temp, uri) = policy(&client, "role ");

    // Act
    let items = complete(&client, 2, &uri, Position::new(0, 5));

    // Assert
    assert!(items.is_empty(), "{items:?}");
    client.shutdown();
}

#[test]
fn a_policy_tag_still_offers_the_readable_tags_when_an_argument_file_is_broken() {
    // Arrange: a sibling that does not lex (an unclosed fence) and one that is
    // not UTF-8, beside the tagged file `policy` writes.
    let client = Client::start();
    let (temp, uri) = policy(
        &client,
        "hold * held #late { only: signed }\naccept fiat * #",
    );
    let argument = temp.path().join("argument");
    std::fs::write(
        argument.join("open.inka"),
        "fiat open #lost {\n    ```\n    never closed\n",
    )
    .expect("unlexable file");
    std::fs::write(argument.join("bytes.inka"), [0xff, 0xfe]).expect("non-UTF-8 file");

    // Act
    let items = complete(&client, 2, &uri, Position::new(1, 15));

    // Assert: the readable file's tags and the policy's.
    assert_eq!(labels(&items), ["late", "power", "safety"]);
    client.shutdown();
}

#[test]
fn a_policy_tag_offers_the_policy_tags_when_the_argument_cannot_be_listed() {
    // Arrange: `argument/` is gone.
    let client = Client::start();
    let (temp, uri) = policy(
        &client,
        "hold * held #late { only: signed }\naccept fiat * #",
    );
    std::fs::remove_dir_all(temp.path().join("argument")).expect("remove argument/");

    // Act
    let items = complete(&client, 2, &uri, Position::new(1, 15));

    // Assert
    assert_eq!(labels(&items), ["late"]);
    client.shutdown();
}

#[test]
fn until_in_a_project_of_format_3_offers_the_phases_of_its_policy_in_order() {
    // Arrange: the phases are in the policy that `[policy]` names.
    let (temp, uri) = project();
    std::fs::write(
        temp.path().join("inka.toml"),
        "[project]\nname = \"t\"\nformat = 3\n\n[values]\nfiles = [\"values.toml\"]\n\n\
         [policy]\nfile = \"review.inkapolicy\"\n",
    )
    .expect("manifest");
    std::fs::write(
        temp.path().join("review.inkapolicy"),
        "phases { design, test, flight }\ncurrent test\n",
    )
    .expect("policy");
    let client = Client::start();
    client.open(
        &uri,
        "fiat leaf {\n    ```\n    ok\n    ```\n    until: \n}\n",
    );

    // Act
    let mut items = complete(&client, 2, &uri, Position::new(4, 11));

    // Assert: in the order of `phases`, with `current` marked.
    items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
    let phases: Vec<(&str, Option<&str>)> = items
        .iter()
        .map(|item| (item.label.as_str(), item.detail.as_deref()))
        .collect();
    assert_eq!(
        phases,
        [
            ("design", Some("phase")),
            ("test", Some("phase (current)")),
            ("flight", Some("phase")),
        ]
    );
    client.shutdown();
}

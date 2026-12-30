use std::collections::HashMap;

use super::format_source;
use crate::source::SourceMap;

/// The values every test project defines.
const VALUES: [(&str, &str); 1] = [("pointing_accuracy", "0.1 deg")];

fn format(text: &str) -> String {
    try_format(text).expect("the text should parse")
}

fn try_format(text: &str) -> Result<String, Vec<String>> {
    let values: HashMap<String, String> = VALUES
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    let mut map = SourceMap::new();
    let file_id = map.add_file("test.inka".into(), text.to_owned());
    format_source(file_id, text, &values)
        .map_err(|errors| errors.iter().map(ToString::to_string).collect())
}

/// Asserts that `input` formats to `expected` and that `expected` is a fixed
/// point.
fn assert_formats(input: &str, expected: &str) {
    assert_eq!(format(input), expected);
    assert_eq!(format(expected), expected, "formatting must be idempotent");
}

#[test]
fn lays_out_the_formatting_page_example() {
    let input = concat!(
        "// File comment.\n",
        "\n",
        "structure pointing_ok   #mission #aocs { // Comment on the block.\n",
        "  ```\n",
        "  In steady-state observation mode, the pointing control error is at most {$pointing_accuracy}\n",
        "  ```\n",
        "  supporters: attitude_knowledge_ok, // Comment on this child.\n",
        "    control_law_ok, mass_properties_valid // Comment on the last child.\n",
        "}\n",
        "fiat mass_properties_valid {\n",
        "  promote: bind\n",
        "  until: M3 // Awaiting the mass-properties test.\n",
        "  ```\n",
        "  The mass properties used by the control design match the flight model\n",
        "  ```\n",
        "}\n",
        "structure single {\n",
        "```\n",
        "...\n",
        "```\n",
        "supporters: only_child }\n",
    );
    let expected = concat!(
        "// File comment.\n",
        "\n",
        "// Comment on the block.\n",
        "structure pointing_ok #mission #aocs {\n",
        "    ```\n",
        "    In steady-state observation mode, the pointing control error is at most {$pointing_accuracy}\n",
        "    ```\n",
        "    supporters:\n",
        "        // Comment on this child.\n",
        "        attitude_knowledge_ok,\n",
        "        control_law_ok,\n",
        "        // Comment on the last child.\n",
        "        mass_properties_valid\n",
        "}\n",
        "\n",
        "fiat mass_properties_valid {\n",
        "    ```\n",
        "    The mass properties used by the control design match the flight model\n",
        "    ```\n",
        "    // Awaiting the mass-properties test.\n",
        "    until: M3\n",
        "    promote: bind\n",
        "}\n",
        "\n",
        "structure single {\n",
        "    ```\n",
        "    ...\n",
        "    ```\n",
        "    supporters: only_child\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn a_fence_naming_an_undefined_value_keeps_its_content_as_written() {
    // Interpolation errors are not parse errors, so the block is formatted,
    // but its contract cannot be rendered to prove re-indenting is safe.
    let input = "fiat f {\n  ```\n  uses {$undefined}\n  ```\n}\n";
    let expected = "fiat f {\n    ```\n  uses {$undefined}\n    ```\n}\n";

    assert_formats(input, expected);
}

#[test]
fn a_comment_on_children_is_written_above_the_property() {
    let input = concat!(
        "structure s {\n",
        "```\n",
        "x\n",
        "```\n",
        "// why these children\n",
        "supporters: a, b\n",
        "}\n",
    );
    let expected = concat!(
        "structure s {\n",
        "    ```\n",
        "    x\n",
        "    ```\n",
        "    // why these children\n",
        "    supporters:\n",
        "        a,\n",
        "        b\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn a_single_child_with_a_comment_goes_on_its_own_line() {
    let input = "structure s {\n```\nx\n```\nsupporters: a // the only one\n}\n";
    let expected = concat!(
        "structure s {\n",
        "    ```\n",
        "    x\n",
        "    ```\n",
        "    supporters:\n",
        "        // the only one\n",
        "        a\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn namespaced_children_are_written_as_written() {
    let input = "objective root {\n```\nx\n```\nsupporters: power::battery, thermal::radiator\n}\n";
    let expected = concat!(
        "objective root {\n",
        "    ```\n",
        "    x\n",
        "    ```\n",
        "    supporters:\n",
        "        power::battery,\n",
        "        thermal::radiator\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn bind_sources_and_objective_promotion_are_written_in_order() {
    let input = concat!(
        "objective root { promote: structure\n",
        "until: CDR\n",
        "```\n",
        "goal\n",
        "```\n",
        "supporters: a }\n",
        "bind a { veriq: \"aocs.check\" // the check\n",
        "```\n",
        "a\n",
        "```\n",
        "}\n",
        "bind b {\n",
        "```\n",
        "b\n",
        "```\n",
        "test: \"tests/b.rs::b\"\n",
        "until: PDR\n",
        "}\n",
    );
    let expected = concat!(
        "objective root {\n",
        "    ```\n",
        "    goal\n",
        "    ```\n",
        "    supporters: a\n",
        "    until: CDR\n",
        "    promote: structure\n",
        "}\n",
        "\n",
        "bind a {\n",
        "    ```\n",
        "    a\n",
        "    ```\n",
        "    // the check\n",
        "    veriq: \"aocs.check\"\n",
        "}\n",
        "\n",
        "bind b {\n",
        "    ```\n",
        "    b\n",
        "    ```\n",
        "    test: \"tests/b.rs::b\"\n",
        "    until: PDR\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn dangling_comments_move_above_the_block_header() {
    let input = concat!(
        "fiat f {\n",
        "```\n",
        "f\n",
        "```\n",
        "// dangling before the brace\n",
        "}\n",
    );
    let expected = concat!(
        "// dangling before the brace\n",
        "fiat f {\n",
        "    ```\n",
        "    f\n",
        "    ```\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn comments_after_the_last_block_join_the_file_comment_at_the_top() {
    let input = concat!(
        "// header\n",
        "\n",
        "fiat f {\n",
        "```\n",
        "f\n",
        "```\n",
        "}\n",
        "\n",
        "// footer\n",
    );
    let expected = concat!(
        "// header\n",
        "// footer\n",
        "\n",
        "fiat f {\n",
        "    ```\n",
        "    f\n",
        "    ```\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn comment_lines_keep_their_text_and_empty_lines() {
    let input = concat!(
        "//   indented text\n",
        "//\n",
        "//second\n",
        "fiat f {\n",
        "```\n",
        "f\n",
        "```\n",
        "}\n",
    );
    let expected = concat!(
        "//   indented text\n",
        "//\n",
        "// second\n",
        "fiat f {\n",
        "    ```\n",
        "    f\n",
        "    ```\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn a_file_of_only_comments_keeps_them_without_a_blank_line() {
    assert_formats("// just a note\n\n", "// just a note\n");
}

#[test]
fn an_empty_file_stays_empty() {
    assert_formats("\n\n", "");
}

#[test]
fn fences_keep_their_length_and_info_string() {
    let input = concat!(
        "fiat f {\n",
        "  ````md  \n",
        "  ```\n",
        "  inner fence\n",
        "  ```\n",
        "  `````\n",
        "}\n",
    );
    let expected = concat!(
        "fiat f {\n",
        "    ````md\n",
        "    ```\n",
        "    inner fence\n",
        "    ```\n",
        "    ````\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn an_info_string_starting_with_a_backtick_stays_apart_from_the_fence() {
    // Written directly after the fence, "`x" would lengthen it to four
    // backticks and the three-backtick closing fence would no longer close.
    let input = "fiat f {\n``` `x\nhello\n```\n}\n";
    let expected = "fiat f {\n    ``` `x\n    hello\n    ```\n}\n";

    assert_formats(input, expected);
}

#[test]
fn a_multi_word_info_string_is_kept_verbatim() {
    let input = "fiat f {\n```  rust ignore \nhello\n```\n}\n";
    let expected = "fiat f {\n    ```rust ignore\n    hello\n    ```\n}\n";

    assert_formats(input, expected);
}

#[test]
fn crlf_input_is_written_with_lf() {
    let input = "fiat f {\r\n```\r\nf\r\n```\r\n}\r\n";
    let expected = "fiat f {\n    ```\n    f\n    ```\n}\n";

    assert_formats(input, expected);
}

#[test]
fn blocks_are_separated_by_exactly_one_blank_line() {
    let input = "fiat a {\n```\na\n```\n}\n\n\n\nfiat b {\n```\nb\n```\n}";
    let expected = concat!(
        "fiat a {\n",
        "    ```\n",
        "    a\n",
        "    ```\n",
        "}\n",
        "\n",
        "fiat b {\n",
        "    ```\n",
        "    b\n",
        "    ```\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn a_text_with_a_parse_error_is_not_formatted() {
    let errors = try_format("fiat f {\n```\nf\n```\nreason: x\n}\n")
        .expect_err("an unknown property is a parse error");

    assert!(
        errors
            .iter()
            .any(|error| error.contains("unknown property"))
    );
}

#[test]
fn a_text_with_a_lex_error_is_not_formatted() {
    let errors = try_format("fiat f {\n```\nunclosed\n").expect_err("an unclosed fence");

    assert!(errors.iter().any(|error| error.contains("unclosed fenced")));
}

#[test]
fn supporters_are_written_with_their_comments() {
    let input = concat!(
        "structure s {\n",
        "```\n",
        "x\n",
        "```\n",
        "// why these\n",
        "supporters: a, // the first\n",
        "  b\n",
        "}\n",
        "structure t {\n",
        "```\n",
        "y\n",
        "```\n",
        "supporters: a\n",
        "}\n",
    );
    let expected = concat!(
        "structure s {\n",
        "    ```\n",
        "    x\n",
        "    ```\n",
        "    // why these\n",
        "    supporters:\n",
        "        // the first\n",
        "        a,\n",
        "        b\n",
        "}\n",
        "\n",
        "structure t {\n",
        "    ```\n",
        "    y\n",
        "    ```\n",
        "    supporters: a\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn defeaters_follow_supporters_or_the_source_and_precede_the_deadline() {
    let input = concat!(
        "objective o {\n",
        "until: M3\n",
        "defeaters: d1, ns::d2 // on d2\n",
        "promote: structure\n",
        "supporters: a\n",
        "```\n",
        "o\n",
        "```\n",
        "}\n",
        "bind b {\n",
        "defeaters: d1 // on the only one\n",
        "until: M3\n",
        "test: \"tests/x.rs::y\"\n",
        "```\n",
        "b\n",
        "```\n",
        "}\n",
        "fiat f { // on f\n",
        "until: M3\n",
        "// on the list\n",
        "defeaters: d1\n",
        "```\n",
        "f\n",
        "```\n",
        "}\n",
        "structure s {\n",
        "```\n",
        "s\n",
        "```\n",
        "defeaters: d1\n",
        "supporters: a\n",
        "}\n",
    );
    let expected = concat!(
        "objective o {\n",
        "    ```\n",
        "    o\n",
        "    ```\n",
        "    supporters: a\n",
        "    defeaters:\n",
        "        d1,\n",
        "        // on d2\n",
        "        ns::d2\n",
        "    until: M3\n",
        "    promote: structure\n",
        "}\n",
        "\n",
        "bind b {\n",
        "    ```\n",
        "    b\n",
        "    ```\n",
        "    test: \"tests/x.rs::y\"\n",
        "    defeaters:\n",
        "        // on the only one\n",
        "        d1\n",
        "    until: M3\n",
        "}\n",
        "\n",
        "// on f\n",
        "fiat f {\n",
        "    ```\n",
        "    f\n",
        "    ```\n",
        "    // on the list\n",
        "    defeaters: d1\n",
        "    until: M3\n",
        "}\n",
        "\n",
        "structure s {\n",
        "    ```\n",
        "    s\n",
        "    ```\n",
        "    supporters: a\n",
        "    defeaters: d1\n",
        "}\n",
    );

    assert_formats(input, expected);
}

// --- A defeater written into a source ---------------------------------------

mod defeater {
    use std::collections::HashMap;
    use std::fmt::Write as _;

    use proptest::prelude::*;

    use super::super::{
        List, NewDefeater, Printer, adds_one_defeater, format_source, lex_and_parse, with_defeater,
    };
    use crate::source::{FileId, SourceMap};

    fn file() -> FileId {
        SourceMap::new().add_file("test.inka".into(), String::new())
    }

    fn no_values() -> HashMap<String, String> {
        HashMap::new()
    }

    const NEW: NewDefeater<'static> = NewDefeater {
        id: "raised",
        description: "it does not hold\nin eclipse",
        until: Some("FM"),
    };

    /// `text` with [`NEW`] written on the block `on`.
    fn edited(text: &str, on: &str) -> String {
        with_defeater(file(), text, on, &NEW, &no_values())
            .expect("the edit parses")
            .expect("the block is in the text")
    }

    fn formatted(text: &str) -> String {
        format_source(file(), text, &no_values()).expect("the text parses")
    }

    /// The new block as the formatter prints it.
    fn new_block() -> String {
        "fiat raised {\n    ```\n    it does not hold\n    in eclipse\n    ```\n    until: FM\n}\n"
            .to_owned()
    }

    #[test]
    fn a_description_is_told_by_its_bytes_not_as_the_core_reads_it() {
        // Decomposed Unicode, and blank lines around the text, are written
        // as typed; the change is still the one written.
        let text = "fiat leaf {\n    ```\n    given\n    ```\n}\n";
        for description in [
            "cafe\u{301}",
            "\nleading and trailing\n\n",
            "a\n\n  indented\nb",
        ] {
            let new = NewDefeater {
                id: "raised",
                description,
                until: None,
            };
            let after = with_defeater(file(), text, "leaf", &new, &no_values())
                .expect("the edit parses")
                .expect("the block is in the text");
            assert_eq!(
                adds_one_defeater(file(), text, &after, &no_values()),
                Ok("raised".to_owned()),
                "{description:?}"
            );
        }
    }

    #[test]
    fn a_description_kept_verbatim_by_the_formatter_is_the_change_written() {
        // A value of several lines, interpolated after an indent: the
        // formatter keeps the fence as it was typed, leading spaces and all.
        let values: HashMap<String, String> =
            [("v".to_owned(), "a\nb".to_owned())].into_iter().collect();
        let text = "fiat leaf {\n    ```\n    given\n    ```\n}\n";
        let new = NewDefeater {
            id: "raised",
            description: "  {$v}",
            until: None,
        };
        let after = with_defeater(file(), text, "leaf", &new, &values)
            .expect("the edit parses")
            .expect("the block is in the text");
        assert_eq!(
            adds_one_defeater(file(), text, &after, &values),
            Ok("raised".to_owned())
        );
    }

    #[test]
    fn a_file_whose_lines_end_with_a_lone_cr_takes_the_change_as_written() {
        let new = NewDefeater {
            id: "raised",
            description: "cafe\u{301}\nsecond",
            until: None,
        };
        for ending in ["\r", "\n"] {
            let text = "fiat leaf {\n    ```\n    given\n    ```\n}\n".replace('\n', ending);
            let after = with_defeater(file(), &text, "leaf", &new, &no_values())
                .expect("the edit parses")
                .expect("the block is in the text");
            assert_eq!(
                adds_one_defeater(file(), &text, &after, &no_values()),
                Ok("raised".to_owned()),
                "{ending:?}"
            );
        }
    }

    #[test]
    fn one_defeater_written_as_it_is_written_is_the_change_a_page_may_make() {
        let text = "objective root {\n    ```\n    holds\n    ```\n    supporters: leaf\n}\n\n\
                    fiat leaf {\n    ```\n    given\n    ```\n}\n";
        let after = edited(text, "leaf");
        assert_eq!(
            adds_one_defeater(file(), text, &after, &no_values()),
            Ok("raised".to_owned())
        );

        // Anything else changed beside it, or another block added, or
        // nothing added, is not that change.
        for changed in [
            after.replace("holds", "held"),
            format!("{after}\nfiat more {{\n    ```\n    more\n    ```\n}}\n"),
            after.replace("defeaters: raised\n", ""),
            text.to_owned(),
        ] {
            assert!(
                adds_one_defeater(file(), text, &changed, &no_values()).is_err(),
                "{changed}"
            );
        }
    }

    #[test]
    fn a_block_in_the_canonical_layout_gains_the_entry_and_the_new_block_follows_it() {
        let text = "bind checked {\n    ```\n    checked in CI\n    ```\n    test: \"t::y\"\n    until: M3\n}\n\n\
                    fiat leaf {\n    ```\n    given\n    ```\n    defeaters: doubt\n}\n";

        // A block with no `defeaters:` gets one before its deadline.
        assert_eq!(
            edited(text, "checked"),
            format!(
                "bind checked {{\n    ```\n    checked in CI\n    ```\n    test: \"t::y\"\n    defeaters: raised\n    until: M3\n}}\n\n\
                 {}\nfiat leaf {{\n    ```\n    given\n    ```\n    defeaters: doubt\n}}\n",
                new_block()
            )
        );
        // One that has it gets the entry last; the last block of a file is
        // followed by the new one.
        assert_eq!(
            edited(text, "leaf"),
            format!(
                "bind checked {{\n    ```\n    checked in CI\n    ```\n    test: \"t::y\"\n    until: M3\n}}\n\n\
                 fiat leaf {{\n    ```\n    given\n    ```\n    defeaters:\n        doubt,\n        raised\n}}\n\n{}",
                new_block()
            )
        );
        assert_eq!(formatted(&edited(text, "leaf")), edited(text, "leaf"));
        assert_eq!(formatted(&edited(text, "checked")), edited(text, "checked"));
    }

    #[test]
    fn a_block_that_follows_on_the_line_of_the_closing_brace_goes_on_a_line_of_its_own() {
        let text = "fiat leaf {\n```\ngiven\n```\n} // closes leaf\nfiat a {\n```\nx\n```\n} fiat b {\n```\ny\n```\n}";

        // The comment that trails the brace is the block's, and stays on
        // its line; the next block is as it was.
        let after_leaf = edited(text, "leaf");
        assert!(
            after_leaf.contains(&format!(
                "    defeaters: raised\n}} // closes leaf\n\n{}\nfiat a {{",
                new_block()
            )),
            "{after_leaf}"
        );
        // A block that starts on the line of the brace moves to its own.
        let after_a = edited(text, "a");
        assert!(
            after_a.contains(&format!(
                "    defeaters: raised\n}}\n\n{}\nfiat b {{",
                new_block()
            )),
            "{after_a}"
        );
        // The last block of a file that does not end its last line.
        let after_b = edited(text, "b");
        assert!(
            after_b.ends_with(&format!("    defeaters: raised\n}}\n\n{}", new_block())),
            "{after_b}"
        );
        for text in [after_leaf, after_a, after_b] {
            lex_and_parse(file(), &text).expect("the edit parses");
        }
    }

    #[test]
    fn a_file_with_lone_carriage_returns_keeps_its_line_endings() {
        let text =
            "fiat leaf {\r```\rgiven\r```\rdefeaters: doubt\r}\r\rfiat doubt {\r```\rx\r```\r}\r";

        let result = edited(text, "leaf");

        assert!(!result.contains('\n'), "{result:?}");
        assert!(
            result.starts_with(
                "fiat leaf {\r```\rgiven\r```\r    defeaters:\r        doubt,\r        raised\r}\r\rfiat raised {\r"
            ),
            "{result:?}"
        );
        assert!(
            result.ends_with("until: FM\r}\r\rfiat doubt {\r```\rx\r```\r}\r"),
            "{result:?}"
        );
        // And one with both.
        let crlf = text.replace('\r', "\r\n");
        let result = edited(&crlf, "doubt");
        assert!(
            !result.replace("\r\n", "").contains(['\r', '\n']),
            "{result:?}"
        );
    }

    #[test]
    fn the_comments_of_the_property_and_of_its_entries_are_kept_once_where_they_belong() {
        // A comment on the property, one above an entry, one that trails
        // an entry, and one that trails the comma after the last entry.
        let text = "fiat leaf {\n  ```\n  given\n  ```\n  // why it is doubted\n  defeaters: // still the property\n    // the first\n    doubt, other // trails other\n  until: M3 // why until\n}\n";

        let result = edited(text, "leaf");

        assert_eq!(
            result,
            format!(
                "fiat leaf {{\n  ```\n  given\n  ```\n    // why it is doubted\n    // still the property\n    defeaters:\n        // the first\n        doubt,\n        // trails other\n        other,\n        raised\n  until: M3 // why until\n}}\n\n{}",
                new_block()
            )
        );
        for comment in [
            "why it is doubted",
            "still the property",
            "the first",
            "trails other",
            "why until",
        ] {
            assert_eq!(result.matches(comment).count(), 1, "{comment}: {result}");
        }
        assert_eq!(
            formatted(&result),
            formatted(&edited(&formatted(text), "leaf"))
        );
    }

    #[test]
    fn a_new_property_goes_before_a_deadline_however_the_deadline_is_written() {
        // A deadline with a trailing comment, one split over two lines, one
        // with a comment between its name and its value, and one with a
        // comment above it.
        for deadline in [
            "  until: M3 // why until\n",
            "  until:\n    M3\n",
            "  until: // until when\n    M3\n",
            "  // above\n  until: M3\n  promote: bind // later\n",
        ] {
            let text = format!("fiat leaf {{\n  ```\n  given\n  ```\n{deadline}}}\n");

            let result = edited(&text, "leaf");

            assert_eq!(
                result,
                format!(
                    "fiat leaf {{\n  ```\n  given\n  ```\n    defeaters: raised\n{deadline}}}\n\n{}",
                    new_block()
                ),
                "{deadline:?}"
            );
        }
        // With no deadline, it goes last, above the comments that close
        // the block, which stay the block's.
        let text = "bind checked {\n  ```\n  x\n  ```\n  test: \"t::y\" // the test\n  // closing remark\n}\n";
        assert_eq!(
            edited(text, "checked"),
            format!(
                "bind checked {{\n  ```\n  x\n  ```\n  test: \"t::y\" // the test\n    defeaters: raised\n  // closing remark\n}}\n\n{}",
                new_block()
            )
        );
        assert_eq!(
            formatted(&edited(text, "checked")),
            formatted(&edited(&formatted(text), "checked"))
        );
    }

    /// An argument that exercises every anchor, in a layout that is not the
    /// canonical one: lists that start on the line of their name,
    /// the full deadline group, a block that closes
    /// on the line the next one opens on.
    const ARGUMENT: &str = "\
objective root #mission {
  ```
  the satellite survives
  ```
  supporters: branch,
    leaf
  defeaters: doubt,
    leaf
  until: M3
  promote: structure
}

structure branch {
  ```
  power holds // not a comment: this is description text
  ```
  supporters: leaf, checked
}

bind checked {
  ```
  checked in CI
  ```
  test: \"tests/x.rs::y\"
  defeaters: doubt
}
fiat doubt {
  ```
  the test does not cover eclipse
  ```
  defeaters:
    leaf
}

fiat leaf {
  ```
  taken as given
  ```
  until:
    FM
  promote: bind
}
";

    const BLOCKS: [&str; 5] = ["root", "branch", "checked", "doubt", "leaf"];

    /// Where a generated comment goes: before a line, or at the end of it.
    #[derive(Debug, Clone, Copy)]
    enum Placement {
        OwnLineBefore(usize),
        TrailingAfter(usize),
    }

    /// The lines of [`ARGUMENT`] outside every fence, where `//` starts a
    /// comment.
    fn lines_outside_fences() -> Vec<usize> {
        let mut inside = false;
        let mut outside = Vec::new();
        for (index, line) in ARGUMENT.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                inside = !inside;
            } else if !inside {
                outside.push(index);
            }
        }
        outside
    }

    fn placements() -> impl Strategy<Value = Vec<Placement>> {
        let placement = (prop::sample::select(lines_outside_fences()), any::<bool>()).prop_map(
            |(line, own_line)| {
                if own_line {
                    Placement::OwnLineBefore(line)
                } else {
                    Placement::TrailingAfter(line)
                }
            },
        );
        prop::collection::vec(placement, 0..10)
    }

    /// [`ARGUMENT`] with a numbered comment at each placement. A line takes
    /// at most one trailing comment.
    fn with_comments(placements: &[Placement]) -> String {
        let mut out = String::new();
        for (index, line) in ARGUMENT.lines().enumerate() {
            for (number, placement) in placements.iter().enumerate() {
                if matches!(placement, Placement::OwnLineBefore(at) if *at == index) {
                    writeln!(out, "// note {number}").expect("writing to a String");
                }
            }
            out.push_str(line);
            let trailing = placements.iter().position(
                |placement| matches!(placement, Placement::TrailingAfter(at) if *at == index),
            );
            if let Some(number) = trailing {
                write!(out, " // trailing {number}").expect("writing to a String");
            }
            out.push('\n');
        }
        out
    }

    proptest! {
        /// A defeater written on any block of an argument commented in any
        /// place the grammar allows: the result parses; the new block and
        /// the property are as the formatter prints them; every comment is
        /// there once, attached to what it was attached to; and nothing
        /// outside the two places has changed.
        #[test]
        fn a_defeater_is_written_without_losing_moving_or_doubling_a_comment(
            placements in placements(),
            on in prop::sample::select(BLOCKS.to_vec()),
        ) {
            let text = with_comments(&placements);

            let result = edited(&text, on);

            // It parses, and the new block is in it as the formatter
            // prints it.
            let parsed = lex_and_parse(file(), &result)
                .map_err(|errors| TestCaseError::fail(format!("{errors:?}\n{result}")))?;
            prop_assert!(result.contains(&new_block()), "{}", result);

            // The property of the block is in it as the formatter prints
            // it, with the new entry last.
            let block = parsed
                .blocks
                .iter()
                .find(|block| block.common().id.value == on)
                .expect("the block is still there");
            let defeaters = block.common().defeaters.as_ref().expect("it lists a defeater now");
            prop_assert_eq!(
                defeaters.entries.last().map(|entry| entry.id.value.as_str()),
                Some("raised")
            );
            let mut printer = Printer::default();
            printer.list(
                "defeaters",
                &List { entries: &defeaters.entries, comment: defeaters.comment.as_ref() },
            );
            prop_assert!(result.contains(printer.text.as_str()), "{}\n---\n{}", printer.text, result);

            // Every comment once, and attached to what it was attached to:
            // the formatter writes each comment above its anchor, so the
            // edit and the formatter can be applied in either order.
            prop_assert_eq!(formatted(&result), edited(&formatted(&text), on));
            for (number, _) in placements.iter().enumerate() {
                for kind in ["note", "trailing"] {
                    let comment = format!("// {kind} {number}\n");
                    prop_assert_eq!(
                        result.matches(&comment).count(),
                        text.matches(&comment).count(),
                        "{}", comment
                    );
                }
            }

            // Nothing outside the two places has changed: every line of
            // the text is still there, in its order, but those of the
            // property — its name, an entry of it, a comment the property
            // is printed with.
            let before = lex_and_parse(file(), &text).expect("the generated text parses");
            let span = before
                .blocks
                .iter()
                .find(|block| block.common().id.value == on)
                .expect("the block is in the text")
                .common()
                .span;
            let mut rest = result.as_str();
            let mut offset = 0;
            for line in text.lines() {
                let inside = span.start <= offset && offset < span.end;
                offset += line.len() + 1;
                let entry = line.trim().trim_end_matches(',');
                let of_the_property = inside
                    && (line.contains("defeaters")
                        || line.contains("//")
                        || defeaters.entries.iter().any(|listed| listed.id.value == entry));
                if of_the_property {
                    continue;
                }
                let wanted = format!("{line}\n");
                let found = rest
                    .match_indices(&wanted)
                    .map(|(at, _)| at)
                    .find(|&at| at == 0 || rest[..at].ends_with('\n'));
                prop_assert!(found.is_some(), "`{}` changed in\n{}", line, result);
                rest = &rest[found.unwrap_or_default() + wanted.len()..];
            }
        }
    }
}

#[test]
fn lays_out_a_term_a_figure_and_a_table_as_any_block() {
    let input = concat!(
        "term   rw  #aocs   {\n",
        "name: \"reaction wheel\" // The name a reader sees.\n",
        "      ```\n",
        "      A reaction wheel: see {@wheel_layout}.\n",
        "      ```\n",
        "}\n",
        "// The layout.\n",
        "figure wheel_layout {\n",
        "file: \"figures/wheel-layout.svg\" // Drawn by hand.\n",
        "name: \"Figure: wheel layout\"\n",
        "```md\n",
        "The pyramid layout of the four wheels.\n",
        "```\n",
        "}\n",
        "\n\n\n",
        "table budget {\n",
        "```\n",
        "| wheel | margin |\n",
        "```\n",
        "name: \"Momentum budget\" }\n",
    );
    let expected = concat!(
        "term rw #aocs {\n",
        "    ```\n",
        "    A reaction wheel: see {@wheel_layout}.\n",
        "    ```\n",
        "    // The name a reader sees.\n",
        "    name: \"reaction wheel\"\n",
        "}\n",
        "\n",
        "// The layout.\n",
        "figure wheel_layout {\n",
        "    ```md\n",
        "    The pyramid layout of the four wheels.\n",
        "    ```\n",
        "    name: \"Figure: wheel layout\"\n",
        "    // Drawn by hand.\n",
        "    file: \"figures/wheel-layout.svg\"\n",
        "}\n",
        "\n",
        "table budget {\n",
        "    ```\n",
        "    | wheel | margin |\n",
        "    ```\n",
        "    name: \"Momentum budget\"\n",
        "}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn keeps_items_and_blocks_in_the_order_they_are_written() {
    let input = concat!(
        "term first {\n```\na\n```\nname: \"A\"\n}\n",
        "fiat second {\n```\nUses {@first} and {@third}\n```\n}\n",
        "term third {\n```\nc\n```\nname: \"C\"\n}\n",
        "fiat fourth {\n```\nd\n```\n}\n",
    );
    let expected = concat!(
        "term first {\n    ```\n    a\n    ```\n    name: \"A\"\n}\n",
        "\n",
        "fiat second {\n    ```\n    Uses {@first} and {@third}\n    ```\n}\n",
        "\n",
        "term third {\n    ```\n    c\n    ```\n    name: \"C\"\n}\n",
        "\n",
        "fiat fourth {\n    ```\n    d\n    ```\n}\n",
    );

    assert_formats(input, expected);
}

#[test]
fn a_file_of_items_only_keeps_its_file_comment() {
    let input = "// The glossary.\n\nterm a {\n```\na\n```\nname: \"A\"\n}\n";
    let expected = "// The glossary.\n\nterm a {\n    ```\n    a\n    ```\n    name: \"A\"\n}\n";

    assert_formats(input, expected);
}

#[test]
fn an_item_that_does_not_parse_is_not_formatted() {
    let errors = try_format("term a {\n```\na\n```\n}\n").expect_err("the name is missing");

    assert_eq!(errors, ["error: a term requires `name:`"]);
}

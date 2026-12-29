//! The characters no surface draws as written, and what is drawn in their
//! place.
//!
//! A control character must not reach a terminal, where an escape sequence
//! could spoof the prompt a reviewer answers, and a bidirectional embedding,
//! override or isolate control must not reach any screen, where it would
//! show text in an order other than the one that was hashed. The hashes keep
//! these characters, so a surface that only dropped them would show two
//! texts alike that need different acceptances. Every surface therefore
//! draws each of them as a *stand-in*: its code point, as `<U+202E>`, styled
//! apart from the text around it.
//!
//! [`STOOD_IN`] is the one list of these characters. `inka review` splits a
//! text with [`runs`]; the Web UI splits it with the same list, generated
//! from this one into `web/src/generated/standIns.ts`; `inka check` warns of
//! each one it finds in an argument file, the policy or imported evidence
//! ([`warnings`], [`json_warnings`]).
//!
//! Tabs and line feeds are ordinary content and are not in the list, nor are
//! the other format characters, such as the joiners emoji are built from.

use std::fmt::Write as _;

use crate::source::{FileId, Span, Warning};

/// The characters drawn as a stand-in, as inclusive ranges in ascending
/// order: the control characters (the general category Cc) other than tab
/// and line feed, and the bidirectional embedding, override and isolate
/// controls.
pub const STOOD_IN: [(char, char); 5] = [
    // C0 controls before the tab.
    ('\u{0000}', '\u{0008}'),
    // C0 controls after the line feed.
    ('\u{000B}', '\u{001F}'),
    // Delete and the C1 controls.
    ('\u{007F}', '\u{009F}'),
    // LRE, RLE, PDF, LRO, RLO.
    ('\u{202A}', '\u{202E}'),
    // LRI, RLI, FSI, PDI.
    ('\u{2066}', '\u{2069}'),
];

/// Whether `character` is drawn as a stand-in instead of as written.
#[must_use]
pub const fn is_stood_in(character: char) -> bool {
    let mut index = 0;
    while index < STOOD_IN.len() {
        let (first, last) = STOOD_IN[index];
        if first <= character && character <= last {
            return true;
        }
        index += 1;
    }
    false
}

/// What is drawn in place of `character`: its code point in uppercase
/// hexadecimal, of four digits at least, as in `<U+202E>`.
#[must_use]
pub fn stand_in(character: char) -> String {
    format!("<{}>", code_point(character))
}

/// `character` as a code point is named: `U+202E`.
#[must_use]
pub fn code_point(character: char) -> String {
    format!("U+{:04X}", u32::from(character))
}

/// A piece of a text as a surface draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run<'a> {
    /// Text drawn as written.
    Text(&'a str),
    /// A character drawn as its stand-in.
    StandIn(char),
}

/// `text` as the pieces a surface draws, in order: no piece of text is
/// empty, and no character of the text is left out.
#[must_use]
pub fn runs(text: &str) -> Vec<Run<'_>> {
    let mut runs = Vec::new();
    let mut start = 0;
    for (offset, character) in text.char_indices() {
        if is_stood_in(character) {
            if start < offset {
                runs.push(Run::Text(&text[start..offset]));
            }
            runs.push(Run::StandIn(character));
            start = offset + character.len_utf8();
        }
    }
    if start < text.len() {
        runs.push(Run::Text(&text[start..]));
    }
    runs
}

/// A character a file carries that is drawn as a stand-in, with the byte
/// offset it is written at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    offset: usize,
    character: char,
}

/// How many characters of one line a warning names before it only counts
/// the rest, so the warning of a line with hundreds stays readable.
const NAMED_PER_LINE: usize = 8;

/// The warnings of an argument file or the policy: one for each line that
/// carries a character drawn as a stand-in, at the first of them, naming
/// each with its column. One warning for a line, not for a character, so
/// that a file with many — a pasted log with its colours — stays readable.
///
/// A carriage return is not warned of: the lexer reads every one as a line
/// break, and a description is normalized to line feeds before it is shown
/// or hashed, so none reaches a surface from these files.
#[must_use]
pub fn warnings(file_id: FileId, text: &str) -> Vec<Warning> {
    let found = text
        .char_indices()
        .filter(|&(_, character)| is_stood_in(character) && character != '\r')
        .map(|(offset, character)| Found { offset, character });
    by_line(text, found)
        .into_iter()
        .map(|line| {
            let first = line.found[0];
            Warning::new(
                Span {
                    file_id,
                    start: first.offset,
                    end: first.offset + first.character.len_utf8(),
                },
                line.said("of this line", "on this line"),
            )
        })
        .collect()
}

/// The warnings of an imported evidence file, `path` as the findings name
/// it: one for each line that carries a character drawn as a stand-in,
/// written as itself or as a `\u` escape, naming each with its column.
///
/// The file is JSON, so a control character is in it only as an escape; the
/// escapes are read here as the parser reads them. In a contract body — the
/// `body` of a test — a carriage return directly before a line feed is not
/// warned of: it is the line ending the body is normalized from before its
/// hash is taken. Anywhere else — a test id, a case id — it stays a
/// character of the text, and is warned of. The file has no place in the
/// source map — one line of it may hold every test — so the warning carries
/// its position in words, and the path with its own such characters as
/// their stand-ins: the name of a file is text of the project too.
#[must_use]
pub fn json_warnings(path: &str, text: &str) -> Vec<Warning> {
    let path: String = runs(path)
        .into_iter()
        .map(|run| match run {
            Run::Text(written) => written.to_owned(),
            Run::StandIn(character) => stand_in(character),
        })
        .collect();
    by_line(text, json_found(text).into_iter())
        .into_iter()
        .map(|line| {
            let number = line.number;
            Warning::unanchored(line.said(
                &format!("of line {number} of `{path}`"),
                &format!("on line {number} of `{path}`"),
            ))
        })
        .collect()
}

/// Where a JSON text is being read: inside an object, with the key whose
/// value is being read, or inside an array.
enum Within {
    Object { key: String, value: bool },
    Array,
}

/// Whether the string being read is the contract body of a test: the value
/// of `body` in an object of the array `tests` of the document.
fn is_contract_body(within: &[Within]) -> bool {
    matches!(
        within,
        [
            Within::Object { key: tests, value: true },
            Within::Array,
            Within::Object { key: body, value: true },
        ] if tests == "tests" && body == "body"
    )
}

/// The four hexadecimal digits of a `\u` escape, which `characters` is at,
/// as the unit of UTF-16 they write.
fn escaped_unit(characters: &mut std::str::CharIndices<'_>) -> Option<u32> {
    let digits: String = characters.take(4).map(|(_, digit)| digit).collect();
    u32::from_str_radix(&digits, 16).ok()
}

/// The character a `\u` escape writes, `characters` being at its digits. A
/// character outside the basic plane is written as two escapes, a surrogate
/// pair, and both are read. An escape that writes no character — digits
/// that are none, half a pair — is in no text the evidence parser accepts;
/// it is read as the replacement character, so the string goes on.
fn escaped_character(characters: &mut std::str::CharIndices<'_>) -> char {
    const REPLACEMENT: char = '\u{FFFD}';
    let Some(unit) = escaped_unit(characters) else {
        return REPLACEMENT;
    };
    if !(0xD800..0xDC00).contains(&unit) {
        return char::from_u32(unit).unwrap_or(REPLACEMENT);
    }
    // The second half follows at once, as an escape of its own; what
    // follows is taken only when it is one.
    let mut ahead = characters.clone();
    let low = match (ahead.next(), ahead.next()) {
        (Some((_, '\\')), Some((_, 'u'))) => escaped_unit(&mut ahead),
        _ => None,
    };
    match low {
        Some(low) if (0xDC00..0xE000).contains(&low) => {
            *characters = ahead;
            char::from_u32(0x1_0000 + ((unit - 0xD800) << 10) + (low - 0xDC00))
                .unwrap_or(REPLACEMENT)
        }
        _ => REPLACEMENT,
    }
}

/// The characters drawn as a stand-in that the strings of a JSON text hold.
///
/// The text is followed only as far as it takes to know which string is a
/// contract body; a text that is not JSON has been refused before.
fn json_found(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut within: Vec<Within> = Vec::new();
    // The string being read, if one is: whether it is a key, and whether
    // it is a contract body.
    let mut string: Option<(bool, bool)> = None;
    // A carriage return of a contract body, until what follows it is known:
    // before a line feed it is a line ending, however each is written.
    let mut pending_return: Option<Found> = None;
    let mut characters = text.char_indices();
    while let Some((offset, written)) = characters.next() {
        let Some((is_key, is_body)) = string else {
            match written {
                '{' => within.push(Within::Object {
                    key: String::new(),
                    value: false,
                }),
                '[' => within.push(Within::Array),
                '}' | ']' => {
                    within.pop();
                }
                ':' => {
                    if let Some(Within::Object { value, .. }) = within.last_mut() {
                        *value = true;
                    }
                }
                ',' => {
                    if let Some(Within::Object { value, .. }) = within.last_mut() {
                        *value = false;
                    }
                }
                '"' => {
                    let is_key = match within.last_mut() {
                        Some(Within::Object { key, value: false }) => {
                            key.clear();
                            true
                        }
                        _ => false,
                    };
                    string = Some((is_key, !is_key && is_contract_body(&within)));
                }
                // White space, and the literals and numbers, which hold
                // no such character.
                _ => {}
            }
            continue;
        };
        let character = match written {
            '"' => None,
            '\\' => match characters.next() {
                Some((_, 'u')) => Some(escaped_character(&mut characters)),
                Some((_, 'b')) => Some('\u{0008}'),
                Some((_, 'f')) => Some('\u{000C}'),
                Some((_, 'n')) => Some('\n'),
                Some((_, 'r')) => Some('\r'),
                Some((_, 't')) => Some('\t'),
                // A quote, a solidus, a backslash: itself.
                Some((_, escaped)) => Some(escaped),
                None => None,
            },
            written => Some(written),
        };
        if let Some(carriage_return) = pending_return.take()
            && character != Some('\n')
        {
            found.push(carriage_return);
        }
        let Some(character) = character else {
            string = None;
            continue;
        };
        if is_key && let Some(Within::Object { key, .. }) = within.last_mut() {
            key.push(character);
        }
        let here = Found { offset, character };
        if character == '\r' && is_body {
            pending_return = Some(here);
        } else if is_stood_in(character) {
            found.push(here);
        }
    }
    found.extend(pending_return);
    found
}

/// The characters found on one line of a file.
struct Line<'a> {
    /// The text of the file.
    text: &'a str,
    /// One-based.
    number: usize,
    /// The byte offset the line starts at.
    start: usize,
    found: Vec<Found>,
}

impl Line<'_> {
    /// What a warning says of the line: each character — up to
    /// [`NAMED_PER_LINE`] — with its one-based column, counted in
    /// characters as the header of a finding counts it, and how many there
    /// are when there are several. `of_the_line` and `here` name the line, after several and after one.
    fn said(&self, of_the_line: &str, here: &str) -> String {
        let column = |found: &Found| self.text[self.start..found.offset].chars().count() + 1;
        if let [found] = self.found.as_slice() {
            return format!(
                "{} at column {} {here} is not drawn as written: `inka review` and the Web \
                 UI show its code point instead",
                code_point(found.character),
                column(found)
            );
        }
        let mut said = format!(
            "{} characters {of_the_line} are not drawn as written: ",
            self.found.len()
        );
        for (index, found) in self.found.iter().take(NAMED_PER_LINE).enumerate() {
            if index > 0 {
                said.push_str(", ");
            }
            let _ = write!(
                said,
                "{} at column {}",
                code_point(found.character),
                column(found)
            );
        }
        if self.found.len() > NAMED_PER_LINE {
            let _ = write!(said, " and {} more", self.found.len() - NAMED_PER_LINE);
        }
        said.push_str("; `inka review` and the Web UI show the code point of each instead");
        said
    }
}

/// `found`, in the order of the file, gathered by the line each is on.
fn by_line(text: &str, found: impl Iterator<Item = Found>) -> Vec<Line<'_>> {
    let mut lines: Vec<Line<'_>> = Vec::new();
    let mut number = 1;
    let mut start = 0;
    // How far the text has been searched for line feeds: each byte once,
    // however many characters a line without one carries.
    let mut searched = 0;
    for found in found {
        // Lines end at a line feed here, as they do in the source map.
        while let Some(next) = text[searched..found.offset].find('\n') {
            searched += next + 1;
            start = searched;
            number += 1;
        }
        searched = found.offset;
        match lines.last_mut() {
            Some(line) if line.number == number => line.found.push(found),
            _ => lines.push(Line {
                text,
                number,
                start,
                found: vec![found],
            }),
        }
    }
    lines
}

/// The list as the Web UI reads it: the file
/// `web/src/generated/standIns.ts`, which the test of the generated files
/// keeps equal to this.
#[cfg(test)]
pub(crate) fn typescript() -> String {
    let mut text = String::from(concat!(
        "// This file was generated from `crate/inka-core/src/stand_in.rs`. ",
        "Do not edit this file manually.\n",
        "\n",
        "/**\n",
        " * The characters drawn as a stand-in instead of as written, as inclusive\n",
        " * ranges of code points in ascending order: the control characters other\n",
        " * than tab and line feed, and the bidirectional embedding, override and\n",
        " * isolate controls.\n",
        " */\n",
        "export const STOOD_IN: readonly (readonly [first: number, last: number])[] = [\n",
    ));
    for (first, last) in STOOD_IN {
        let _ = writeln!(
            text,
            "  [0x{:04x}, 0x{:04x}],",
            u32::from(first),
            u32::from(last)
        );
    }
    text.push_str("]\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceMap;

    #[test]
    fn the_list_is_the_controls_but_tab_and_line_feed_and_the_bidirectional_controls() {
        for character in '\u{0}'..=char::MAX {
            let control = character.is_control() && character != '\t' && character != '\n';
            let bidirectional =
                matches!(character, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
            assert_eq!(
                is_stood_in(character),
                control || bidirectional,
                "{}",
                code_point(character)
            );
        }
    }

    #[test]
    fn the_ranges_of_the_list_ascend_and_do_not_touch() {
        for pair in STOOD_IN.windows(2) {
            assert!(u32::from(pair[0].1) + 1 < u32::from(pair[1].0));
        }
        assert!(STOOD_IN.iter().all(|(first, last)| first <= last));
    }

    #[test]
    fn a_stand_in_is_the_code_point_in_uppercase_of_four_digits_at_least() {
        assert_eq!(stand_in('\u{1b}'), "<U+001B>");
        assert_eq!(stand_in('\u{202e}'), "<U+202E>");
        assert_eq!(stand_in('\u{9f}'), "<U+009F>");
    }

    #[test]
    fn a_text_splits_into_what_is_drawn_as_written_and_the_stand_ins() {
        assert_eq!(
            runs("a\u{1b}[31m\u{202e}\u{2066}b"),
            vec![
                Run::Text("a"),
                Run::StandIn('\u{1b}'),
                Run::Text("[31m"),
                Run::StandIn('\u{202e}'),
                Run::StandIn('\u{2066}'),
                Run::Text("b"),
            ]
        );
        assert_eq!(runs(""), vec![]);
        assert_eq!(runs("\u{7f}"), vec![Run::StandIn('\u{7f}')]);
    }

    #[test]
    fn tabs_line_feeds_and_the_joiners_emoji_are_built_from_are_text() {
        let text = "a\tb\nc \u{1F469}\u{200D}\u{1F4BB} \u{200E}";
        assert_eq!(runs(text), vec![Run::Text(text)]);
    }

    #[test]
    fn no_character_of_a_text_is_left_out_of_its_runs() {
        let text = "\u{0}one\r\ntwo\u{202a}\u{202c}three\u{85}";
        let again: String = runs(text)
            .into_iter()
            .map(|run| match run {
                Run::Text(text) => text.to_owned(),
                Run::StandIn(character) => character.to_string(),
            })
            .collect();
        assert_eq!(again, text);
    }

    fn file() -> FileId {
        SourceMap::new().add_file("a.inka".into(), String::new())
    }

    #[test]
    fn a_line_of_an_argument_file_is_warned_of_once_at_its_first_such_character() {
        // Arrange: on the second line, the override is the fifth character
        // and the escape the seventh.
        let text = "fiat x {\n  ab\u{202e}c\u{1b}\n}\n";

        // Act
        let warnings = warnings(file(), text);

        // Assert
        assert_eq!(warnings.len(), 1);
        let span = warnings[0].span.expect("the warning is anchored");
        assert_eq!(&text[span.start..span.end], "\u{202e}");
        assert_eq!(
            warnings[0].message,
            "2 characters of this line are not drawn as written: U+202E at column 5, U+001B at \
             column 7; `inka review` and the Web UI show the code point of each instead"
        );
    }

    #[test]
    fn each_line_that_carries_one_has_a_warning_of_its_own() {
        let warnings = warnings(file(), "a\u{7}\nb\nc\u{2066}\n");

        let messages: Vec<&str> = warnings
            .iter()
            .map(|warning| warning.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "U+0007 at column 2 on this line is not drawn as written: `inka review` and the \
                 Web UI show its code point instead",
                "U+2066 at column 2 on this line is not drawn as written: `inka review` and the \
                 Web UI show its code point instead",
            ]
        );
    }

    #[test]
    fn a_column_is_counted_in_characters() {
        let warnings = warnings(file(), "  // 日本語\u{202e}\n");

        assert!(
            warnings[0].message.starts_with("U+202E at column 9 on"),
            "{}",
            warnings[0].message
        );
    }

    #[test]
    fn a_line_with_many_names_the_first_eight_and_counts_the_rest() {
        let warnings = warnings(file(), &"\u{1b}".repeat(11));

        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0]
                .message
                .starts_with("11 characters of this line are not drawn as written: U+001B at")
        );
        assert!(
            warnings[0]
                .message
                .contains("U+001B at column 8 and 3 more;")
        );
    }

    #[test]
    fn the_line_endings_of_an_argument_file_are_not_warned_of() {
        assert_eq!(
            warnings(file(), "fiat x {\r\n}\r\n\tlone\rreturn\n"),
            vec![]
        );
    }

    #[test]
    fn an_evidence_file_is_warned_of_by_its_path_line_and_column() {
        // Arrange: on the second line, an override written as itself, the
        // tenth character, and an escape written `\u001b`, at the twelfth.
        let text = "{\n  \"id\": \"\u{202e}a\\u001bb\",\n  \"body\": \"c\\u202Ed\"\n}\n";

        // Act
        let warnings = json_warnings("evidence/tests.json", text);

        // Assert
        let messages: Vec<&str> = warnings
            .iter()
            .map(|warning| warning.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "2 characters of line 2 of `evidence/tests.json` are not drawn as written: \
                 U+202E at column 10, U+001B at column 12; `inka review` and the Web UI show the \
                 code point of each instead",
                "U+202E at column 13 on line 3 of `evidence/tests.json` is not drawn as written: \
                 `inka review` and the Web UI show its code point instead",
            ]
        );
        assert!(warnings.iter().all(|warning| warning.span.is_none()));
    }

    #[test]
    fn an_escaped_backslash_before_a_u_is_not_an_escape_of_a_character() {
        assert_eq!(json_warnings("e.json", r#"{"body": "\\u202e"}"#), vec![]);
    }

    /// An evidence file of one test, with `id`, `body` and `case` as JSON
    /// writes them.
    fn evidence(id: &str, body: &str, case: &str) -> String {
        format!(
            r#"{{"v": 1, "tests": [{{"id": "{id}", "body": "{body}", "executions": [{{"case": "{case}", "outcome": "pass"}}]}}]}}"#
        )
    }

    #[test]
    fn the_line_ending_of_a_contract_body_is_not_warned_of_and_a_lone_return_is() {
        assert_eq!(
            json_warnings("e.json", &evidence("t", r"a\r\nb\u000d\u000ac", "c")),
            vec![]
        );
        let lone = json_warnings("e.json", &evidence("t", r"a\rb", "c"));
        assert_eq!(lone.len(), 1);
        assert!(
            lone[0]
                .message
                .starts_with("U+000D at column 42 on line 1 of `e.json`"),
            "{}",
            lone[0].message
        );
        let last = json_warnings("e.json", &evidence("t", r"a\r", "c"));
        assert_eq!(last.len(), 1);
    }

    #[test]
    fn a_carriage_return_before_a_line_feed_is_warned_of_outside_a_contract_body() {
        // Arrange & Act: only a contract body is normalized; a case id and
        // a test id keep their carriage return.
        let case = json_warnings("e.json", &evidence("t", "b", r"a\r\nb"));
        let id = json_warnings("e.json", &evidence(r"t\r\n", "b", "c"));
        // A `body` that is not the body of a test is not one either.
        let elsewhere = json_warnings("e.json", r#"{"v": 1, "body": "a\r\nb", "tests": []}"#);
        let nested = json_warnings(
            "e.json",
            r#"{"v": 1, "tests": [{"id": "t", "meta": {"body": "a\r\nb"}}]}"#,
        );

        // Assert
        for warnings in [&case, &id, &elsewhere, &nested] {
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(
                warnings[0].message.starts_with("U+000D at column"),
                "{}",
                warnings[0].message
            );
        }
    }

    #[test]
    fn a_character_written_as_a_surrogate_pair_does_not_end_the_string_it_is_in() {
        // Arrange: a body with an emoji written as two escapes, then an
        // override written as itself and an escape written as one; and the
        // same body with the emoji written as itself.
        let escaped = evidence("t", "\\ud83d\\ude00a\u{202e}\\u001b", "c");
        let literal = evidence("t", "\u{1F600}a\u{202e}\\u001b", "c");
        // Both are evidence the parser takes, with the same body.
        let body = |text: &str| {
            inka_evidence::parse(text).expect("the evidence parses")[0]
                .body
                .clone()
        };
        assert_eq!(body(&escaped), body(&literal));
        assert_eq!(body(&escaped), "\u{1F600}a\u{202e}\u{1b}");

        // Act
        let (escaped, literal) = (
            json_warnings("e.json", &escaped),
            json_warnings("e.json", &literal),
        );

        // Assert: what follows the pair is warned of, as after the emoji.
        assert_eq!(
            escaped[0].message,
            "2 characters of line 1 of `e.json` are not drawn as written: U+202E at column 54, \
             U+001B at column 55; `inka review` and the Web UI show the code point of each instead"
        );
        assert_eq!(
            literal[0].message,
            "2 characters of line 1 of `e.json` are not drawn as written: U+202E at column 43, \
             U+001B at column 44; `inka review` and the Web UI show the code point of each instead"
        );
    }

    #[test]
    fn half_a_surrogate_pair_does_not_end_the_string_either() {
        // The evidence parser refuses such a text; the scan stays in the
        // string all the same, whatever follows the half.
        for half in [
            "\\ud83d",
            "\\ud83dx",
            "\\ud83d\\n",
            "\\ude00",
            "\\ud83d\\u0041",
        ] {
            let text = evidence("t", &format!("{half}\\u001b"), "c\u{202e}");
            assert!(inka_evidence::parse(&text).is_err(), "{half}");

            let warnings = json_warnings("e.json", &text);

            assert_eq!(warnings.len(), 1, "{half}");
            assert!(
                warnings[0].message.contains("U+001B at column")
                    && warnings[0].message.contains("U+202E at column"),
                "{half}: {}",
                warnings[0].message
            );
        }
    }

    #[test]
    fn white_space_outside_the_strings_of_an_evidence_file_is_not_warned_of() {
        // A file with CRLF line endings, and a lone carriage return between
        // a key and its value.
        let text = "{\r\n  \"v\": \r1,\r\n  \"tests\": []\r\n}\r\n";

        assert_eq!(json_warnings("e.json", text), vec![]);
    }

    #[test]
    fn a_key_written_with_escapes_is_the_key_it_spells() {
        let text = r#"{"v": 1, "tests": [{"body": "a\r\nb"}]}"#;

        assert_eq!(json_warnings("e.json", text), vec![]);
    }

    #[test]
    fn the_path_of_an_evidence_file_is_named_with_its_own_stand_ins() {
        let warnings = json_warnings("ev\u{1b}[2J\u{202e}.json", r#"{"id": "a\u0007"}"#);

        assert_eq!(
            warnings[0].message,
            "U+0007 at column 10 on line 1 of `ev<U+001B>[2J<U+202E>.json` is not drawn as \
             written: `inka review` and the Web UI show its code point instead"
        );
    }

    #[test]
    fn a_line_with_many_characters_is_searched_for_its_line_feeds_once() {
        // Arrange: two lines, the second without a line feed and with many.
        let text = format!("first\u{7}\n{}", "\u{1b}".repeat(5_000));

        // Act
        let lines = by_line(
            &text,
            text.char_indices()
                .filter(|&(_, character)| is_stood_in(character))
                .map(|(offset, character)| Found { offset, character }),
        );

        // Assert
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].number, lines[0].start), (1, 0));
        assert_eq!((lines[1].number, lines[1].start), (2, 7));
        assert_eq!(lines[1].found.len(), 5_000);
    }
}

//! The canonical normal form a contract is read and hashed in.
//!
//! Normalization sits between interpolation and everything downstream: a
//! description is rendered, normalized once here, and only then displayed or
//! hashed. Because both sides share this function, what a reviewer reads and
//! what their acceptance is bound to cannot drift apart.
//!
//! The steps are fixed by `spec.md` and, once golden vectors land, frozen:
//! NFC, CRLF/CR to LF, per-line trailing whitespace stripped, leading and
//! trailing blank lines dropped, the common space indent removed, joined with
//! `\n`. Every step is idempotent, so normalizing normalized text is a no-op.
//!
//! What is deliberately *not* normalized is as much of the contract as what
//! is. Internal newlines and internal spacing are content: a list that breaks
//! across lines says something a single run-on line does not, so the text is
//! kept near-verbatim and no markdown-AST normalization happens. Only the
//! artefacts of writing text inside an indented fence are removed.

use std::borrow::Cow;
use std::ops::Range;

use unicode_normalization::UnicodeNormalization;

/// Puts a delivered test-evidence contract body into its hashed form.
///
/// The test evidence contract fixes this as CRLF→LF *only*: a lone CR,
/// comments, Unicode normalization state, indentation and trailing
/// whitespace all remain content. This is deliberately weaker than
/// [`description`] — the body is foreign source code, and the reviewer
/// accepts it as delivered.
#[must_use]
pub fn evidence_body(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Puts a rendered description into its canonical form.
///
/// The input is post-interpolation text: hashing never sees a `{$var}`, and
/// neither does this.
#[must_use]
pub fn description(text: &str) -> String {
    // NFC first: composition can change byte lengths, and every later step
    // measures the text in bytes.
    let composed: String = text.nfc().collect();
    let unified = composed.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed: Vec<&str> = unified.lines().map(str::trim_end).collect();

    // Blank lines around the contract are fence padding, not content.
    let Some(first) = trimmed.iter().position(|line| !line.is_empty()) else {
        return String::new();
    };
    let last = trimmed
        .iter()
        .rposition(|line| !line.is_empty())
        .unwrap_or(first);
    let lines = &trimmed[first..=last];

    let indent = common_indent(lines);
    lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                line
            } else {
                &line[indent..]
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where the ranges `marks` of the bytes of `text` stand in
/// [`description`]`(text)`: one answer for each mark, in their order.
///
/// A mark is a run of the text someone has to find again once the text is
/// in its canonical form — the display name a reference expanded to. The
/// canonical form is the text with pieces taken away and characters
/// composed, so a mark is followed through both: what is taken away inside
/// it shortens it, and what is left of it is where it stands. `None` is the
/// answer for a mark nothing is left of, and for one that the composition
/// joined with the text beside it — a combining mark written right after
/// the run composes with its last character, and the run then ends inside
/// a character.
///
/// Every range answered lies on character boundaries of the canonical
/// form, and the ranges of marks given in order and apart are in order and
/// apart.
#[must_use]
pub(crate) fn places(text: &str, marks: &[Range<usize>]) -> Vec<Option<Range<usize>>> {
    let (composed, marks) = compose(text, marks);
    let kept = kept(&composed);
    // The canonical form is the kept pieces joined by `\n`: where each
    // starts in it follows from the lengths before it.
    let mut starts = Vec::with_capacity(kept.len());
    let mut length = 0;
    for (index, piece) in kept.iter().enumerate() {
        if index > 0 {
            length += 1;
        }
        starts.push(length);
        length += piece.len();
    }
    // The start of a mark moves forward over what is taken away, and its
    // end backward: what is left is between the two.
    let start_of = |offset: usize| {
        kept.iter()
            .zip(&starts)
            .find(|(piece, _)| offset < piece.end)
            .map_or(length, |(piece, start)| {
                start + offset.max(piece.start) - piece.start
            })
    };
    let end_of = |offset: usize| {
        kept.iter()
            .zip(&starts)
            .rev()
            .find(|(piece, _)| offset > piece.start)
            .map_or(0, |(piece, start)| {
                start + offset.min(piece.end) - piece.start
            })
    };
    marks
        .into_iter()
        .map(|mark| {
            let mark = mark?;
            let (start, end) = (start_of(mark.start), end_of(mark.end));
            (start < end).then_some(start..end)
        })
        .collect()
}

/// `text` composed (NFC), and where each of `marks` stands in it: `None`
/// for a mark an end of which is no boundary of the composed text.
fn compose<'a>(text: &'a str, marks: &[Range<usize>]) -> (Cow<'a, str>, Vec<Option<Range<usize>>>) {
    if unicode_normalization::is_nfc(text) {
        return (
            Cow::Borrowed(text),
            marks.iter().cloned().map(Some).collect(),
        );
    }
    let composed: String = text.nfc().collect();
    // An offset of the text is a boundary of the composed text when
    // composing what is before it and what is after it apart gives the
    // composed text: nothing was composed or reordered across it.
    let boundary = |offset: usize| {
        let before: String = text[..offset].nfc().collect();
        let stands = composed.starts_with(&before)
            && text[offset..].nfc().eq(composed[before.len()..].chars());
        stands.then_some(before.len())
    };
    let marks = marks
        .iter()
        .map(|mark| Some(boundary(mark.start)?..boundary(mark.end)?))
        .collect();
    (Cow::Owned(composed), marks)
}

/// The pieces of `composed`, a text already composed, that its canonical
/// form is made of: one for each line the form has, in order, an empty one
/// for a blank line. Joined by `\n` they are the canonical form — the steps
/// of [`description`] after the composition, told as what they keep.
fn kept(composed: &str) -> Vec<Range<usize>> {
    // The lines, as `str::lines` cuts the text once every line ending is
    // `\n`: a line ends at `\r\n`, `\r` or `\n`, and nothing follows the
    // last ending.
    let bytes = composed.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let ending = match bytes[at] {
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => 2,
            b'\r' | b'\n' => 1,
            _ => 0,
        };
        if ending == 0 {
            at += 1;
        } else {
            lines.push(start..at);
            at += ending;
            start = at;
        }
    }
    if start < bytes.len() {
        lines.push(start..bytes.len());
    }
    let trimmed: Vec<Range<usize>> = lines
        .into_iter()
        .map(|line| line.start..line.start + composed[line.clone()].trim_end().len())
        .collect();

    let Some(first) = trimmed.iter().position(|line| !line.is_empty()) else {
        return Vec::new();
    };
    let last = trimmed
        .iter()
        .rposition(|line| !line.is_empty())
        .unwrap_or(first);
    let lines = &trimmed[first..=last];
    let texts: Vec<&str> = lines.iter().map(|line| &composed[line.clone()]).collect();
    let indent = common_indent(&texts);
    lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                line.clone()
            } else {
                line.start + indent..line.end
            }
        })
        .collect()
}

/// Leading spaces every non-blank line shares.
///
/// Only spaces count, as `spec.md` says: a tab is content, not indentation,
/// so a tab-indented line contributes an indent of zero and pins the common
/// indent to zero for the whole description. Because the result never exceeds
/// any non-blank line's own run of leading spaces, slicing a line at it always
/// lands on a character boundary.
fn common_indent(lines: &[&str]) -> usize {
    lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_the_fence_indent_and_keeps_the_relative_one() {
        // Arrange: a description indented inside its block, with a nested list
        // whose relative indent is contract content.
        let raw = "\n  In safe mode the satellite holds:\n\n  - the sun angle within 30 deg\n    - measured from the array normal\n";

        // Act
        let normalized = description(raw);

        // Assert
        assert_eq!(
            normalized,
            "In safe mode the satellite holds:\n\n- the sun angle within 30 deg\n  - measured from the array normal"
        );
    }

    #[test]
    fn unifies_line_endings_and_strips_trailing_whitespace() {
        // Arrange: CRLF, a lone CR, trailing spaces, and blank padding lines.
        let raw = "\r\n  first line   \r\n\r\n    second line\r  \r\n";

        // Act
        let normalized = description(raw);

        // Assert
        assert_eq!(normalized, "first line\n\n  second line");
    }

    #[test]
    fn composes_decomposed_characters_to_nfc() {
        // Arrange: "é" written as `e` plus a combining acute accent.
        let raw = "the de\u{0301}bris limit";

        // Act
        let normalized = description(raw);

        // Assert
        assert_eq!(normalized, "the d\u{00e9}bris limit");
    }

    #[test]
    fn is_idempotent() {
        let raw = "\r\n  first line   \r\n\r\n    de\u{0301}bris\r\n  \r\n";

        let once = description(raw);
        let twice = description(&once);

        assert_eq!(twice, once);
    }

    #[test]
    fn keeps_internal_blank_lines_and_spacing_as_content() {
        // Arrange: paragraph breaks and a hanging indent are part of what was
        // accepted, so neither is collapsed.
        let raw = "first\n\n\nsecond\n    third";

        assert_eq!(description(raw), "first\n\n\nsecond\n    third");
    }

    #[test]
    fn a_description_of_only_blank_lines_normalizes_to_nothing() {
        assert_eq!(description("\n   \n\n"), "");
    }

    #[test]
    fn a_tab_indented_line_pins_the_common_indent_to_zero() {
        // Arrange: only spaces are fence indentation; a tab is content.
        let raw = "  spaced\n\ttabbed";

        assert_eq!(description(raw), "  spaced\n\ttabbed");
    }

    #[test]
    fn slices_a_multibyte_line_at_a_character_boundary() {
        // Arrange: the indent is measured in bytes, and the first non-space
        // byte of each line starts a character.
        let raw = "  日本語\n  ascii";

        assert_eq!(description(raw), "日本語\nascii");
    }

    /// `text` with a mark on each `[...]` of it, the brackets taken out.
    fn marked(written: &str) -> (String, Vec<Range<usize>>) {
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut open = 0;
        for character in written.chars() {
            match character {
                '[' => open = text.len(),
                ']' => marks.push(open..text.len()),
                other => text.push(other),
            }
        }
        (text, marks)
    }

    /// What the canonical form of `written` holds at each mark.
    fn at_the_marks(written: &str) -> Vec<Option<String>> {
        let (text, marks) = marked(written);
        let normalized = description(&text);
        places(&text, &marks)
            .into_iter()
            .map(|place| place.map(|place| normalized[place].to_owned()))
            .collect()
    }

    #[test]
    fn a_mark_is_followed_through_the_indent_the_line_endings_and_the_blank_lines() {
        // Arrange: a fence as it is written inside a block, with CRLF.
        let written = "\r\n    Each [reaction wheel]   \r\n\r\n      in [Figure 1].\r\n  \r\n";

        // Act
        let found = at_the_marks(written);

        // Assert
        assert_eq!(
            found,
            [
                Some("reaction wheel".to_owned()),
                Some("Figure 1".to_owned())
            ]
        );
    }

    #[test]
    fn a_mark_is_followed_through_a_composition_before_it() {
        // Arrange: the text before the mark gets shorter as it is composed.
        let found = at_the_marks("de\u{0301}bris near the [wheel] and the [de\u{0301}bris]");

        // Assert: the second mark holds the composed character.
        assert_eq!(
            found,
            [Some("wheel".to_owned()), Some("d\u{00e9}bris".to_owned())]
        );
    }

    #[test]
    fn a_mark_the_composition_joins_with_the_text_beside_it_stands_nowhere() {
        // Arrange: a combining accent right after the mark composes with its
        // last character.
        let found = at_the_marks("the [wheele]\u{0301} and the [wheel]");

        // Assert: the first has no place of its own; the second has.
        assert_eq!(found, [None, Some("wheel".to_owned())]);
    }

    #[test]
    fn white_space_a_mark_ends_a_line_with_is_not_in_it() {
        // Arrange: the end of a line is trimmed, inside a mark as outside.
        let found = at_the_marks("  see [wheel  ]\n[  and] on\n  [   ]\n  end");

        // Assert: the indent of two spaces is taken from the second mark,
        // and nothing is left of the third.
        assert_eq!(
            found,
            [Some("wheel".to_owned()), Some("and".to_owned()), None]
        );
    }

    #[test]
    fn a_text_of_blank_lines_holds_no_mark() {
        assert_eq!(at_the_marks("\n [  ] \n"), [None]);
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{description, kept, places};
        use unicode_normalization::UnicodeNormalization as _;

        /// Text of the characters the canonical form treats apart: spaces,
        /// tabs, each line ending, a character that composes and its parts,
        /// and one of several bytes.
        fn text() -> impl Strategy<Value = String> {
            proptest::collection::vec(
                prop_oneof![
                    Just(' '),
                    Just('\t'),
                    Just('\n'),
                    Just('\r'),
                    Just('e'),
                    Just('x'),
                    Just('\u{0301}'),
                    Just('\u{00e9}'),
                    Just('日'),
                ],
                0..12,
            )
            .prop_map(|characters| characters.into_iter().collect())
        }

        proptest! {
            #[test]
            fn the_kept_pieces_joined_are_the_canonical_form(text in text()) {
                let composed: String = text.nfc().collect();

                let joined = kept(&composed)
                    .into_iter()
                    .map(|piece| &composed[piece])
                    .collect::<Vec<_>>()
                    .join("\n");

                prop_assert_eq!(joined, description(&text));
            }

            #[test]
            fn a_marked_word_is_found_where_it_stands_in_the_canonical_form(
                parts in proptest::collection::vec((text(), "[a-z]{1,4}"), 0..5),
                last in text(),
            ) {
                // Arrange: texts with a marked word after each.
                let mut whole = String::new();
                let mut marks = Vec::new();
                for (before, word) in &parts {
                    whole.push_str(before);
                    marks.push(whole.len()..whole.len() + word.len());
                    whole.push_str(word);
                }
                whole.push_str(&last);
                let normalized = description(&whole);

                // Act
                let found = places(&whole, &marks);

                // Assert: each word is at its place, in order and apart;
                // one has none only when an accent after it composes with it.
                let mut end = 0;
                for (index, place) in found.iter().enumerate() {
                    let word = &parts[index].1;
                    let after = parts.get(index + 1).map_or(last.as_str(), |next| next.0.as_str());
                    if let Some(place) = place {
                        prop_assert!(place.start >= end);
                        prop_assert_eq!(&normalized[place.clone()], word.as_str());
                        end = place.end;
                    } else {
                        let accent_follows = after.starts_with('\u{0301}');
                        prop_assert!(accent_follows);
                    }
                }
            }
        }
    }
}

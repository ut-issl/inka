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
/// may join with the text beside it — a combining mark written right
/// after the run belongs with its last character, and the run then ends
/// inside a character.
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
    // end backward: what is left is between the two. The kept pieces are
    // in the order of the text, so the piece an offset falls to is found
    // by halving, not by reading the pieces from one end for each mark.
    let start_of = |offset: usize| {
        let index = kept.partition_point(|piece| piece.end <= offset);
        kept.get(index).map_or(length, |piece| {
            starts[index] + offset.max(piece.start) - piece.start
        })
    };
    let end_of = |offset: usize| {
        let after = kept.partition_point(|piece| piece.start < offset);
        after.checked_sub(1).map_or(0, |index| {
            let piece = &kept[index];
            starts[index] + offset.min(piece.end) - piece.start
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
///
/// The text is composed once, run by run. A run starts at a character
/// that nothing before it can change: a starter that never combines with
/// what precedes it ([`starts_a_run`]). Composing the runs apart and
/// joining them is composing the text, so where a run starts in the text
/// is where it starts in the composed text, and an end of a mark that is
/// the start of a run — or an end of the text — is found there. An end
/// anywhere else is inside a run: before a combining mark, or another
/// character that may join what is before it. Such a mark has no place,
/// whether or not the two do compose: the character after it belongs with
/// its last one.
fn compose<'a>(text: &'a str, marks: &[Range<usize>]) -> (Cow<'a, str>, Vec<Option<Range<usize>>>) {
    if unicode_normalization::is_nfc(text) {
        // Nothing is composed, and the rule is the same: an end stands
        // where a run starts. Whether a mark has a place must not turn on
        // whether some other part of the text happens to need composing.
        let stands = |offset: usize| {
            text[offset..]
                .chars()
                .next()
                .is_none_or(|character| offset == 0 || starts_a_run(character))
        };
        let marks = marks
            .iter()
            .map(|mark| (stands(mark.start) && stands(mark.end)).then(|| mark.clone()))
            .collect();
        return (Cow::Borrowed(text), marks);
    }
    // The ends of the marks, in the order of the text: each is met once
    // as the runs go by.
    let mut ends: Vec<usize> = marks
        .iter()
        .flat_map(|mark| [mark.start, mark.end])
        .collect();
    ends.sort_unstable();
    ends.dedup();
    let mut found: Vec<Option<usize>> = Vec::with_capacity(ends.len());

    let mut composed = String::with_capacity(text.len());
    let mut run = 0;
    let starts = text
        .char_indices()
        .filter(|&(offset, character)| offset > 0 && starts_a_run(character))
        .map(|(offset, _)| offset)
        .chain([text.len()]);
    // The start of the text is the start of a run.
    if ends.first() == Some(&0) {
        found.push(Some(0));
    }
    for start in starts {
        let piece = &text[run..start];
        if piece.is_ascii() {
            composed.push_str(piece);
        } else {
            composed.extend(piece.nfc());
        }
        run = start;
        // The ends passed over lie inside the run; the one here stands.
        while let Some(&end) = ends.get(found.len()) {
            match end.cmp(&start) {
                std::cmp::Ordering::Less => found.push(None),
                std::cmp::Ordering::Equal => found.push(Some(composed.len())),
                std::cmp::Ordering::Greater => break,
            }
        }
    }
    let place = |offset: usize| {
        let index = ends.binary_search(&offset).ok()?;
        found.get(index).copied().flatten()
    };
    let marks = marks
        .iter()
        .map(|mark| Some(place(mark.start)?..place(mark.end)?))
        .collect();
    (Cow::Owned(composed), marks)
}

/// Whether nothing before `character` can change it or be changed by it
/// when a text is composed: it is a starter, and it is not one of the
/// characters that combine with a character before them or are replaced
/// by others. Composing a text is then composing what is before the
/// character and what starts at it, apart.
fn starts_a_run(character: char) -> bool {
    use unicode_normalization::{IsNormalized, char::canonical_combining_class, is_nfc_quick};
    character.is_ascii()
        || (canonical_combining_class(character) == 0
            && is_nfc_quick(std::iter::once(character)) == IsNormalized::Yes)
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
    fn a_mark_a_combining_mark_follows_stands_nowhere_whether_or_not_the_two_compose() {
        // Arrange: `x` and an acute accent compose to no character, and the
        // accent still belongs with the `x`.
        let found = at_the_marks("the [wheex]\u{0301} and de\u{0301}bris by the [wheel]");

        // Assert
        assert_eq!(found, [None, Some("wheel".to_owned())]);
    }

    #[test]
    fn a_mark_a_combining_mark_follows_stands_nowhere_in_a_text_that_needs_no_composing() {
        // Arrange: the same mark, with nothing else in the text to compose:
        // the text is in its composed form as it is written.
        let written = "the [wheex]\u{0301} and the [wheel]";
        assert!(unicode_normalization::is_nfc(&marked(written).0));

        // Act
        let found = at_the_marks(written);

        // Assert: as beside text that is composed.
        assert_eq!(found, [None, Some("wheel".to_owned())]);
    }

    #[test]
    fn many_marks_in_a_text_that_is_composed_are_found_in_one_pass() {
        // Arrange: 20,000 lines, each a character to compose and a marked
        // word. Composing the text again for each end of a mark, or
        // reading the lines from one end for each, is some 10^10 steps and
        // takes minutes; one pass takes a moment.
        const COUNT: usize = 20_000;
        let line = "de\u{0301}bris ";
        let mut text = String::new();
        let mut marks = Vec::with_capacity(COUNT);
        for _ in 0..COUNT {
            text.push_str(line);
            marks.push(text.len()..text.len() + "wheel".len());
            text.push_str("wheel\n");
        }
        let started = std::time::Instant::now();

        // Act
        let found = places(&text, &marks);

        // Assert
        let normalized = description(&text);
        assert_eq!(found.len(), COUNT);
        assert!(found.iter().all(|place| {
            place
                .as_ref()
                .is_some_and(|place| &normalized[place.clone()] == "wheel")
        }));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn many_marks_in_a_text_already_composed_are_found_without_reading_every_line_for_each() {
        // Arrange: 200,000 lines of one marked word each: reading the
        // lines from one end for each mark is some 10^10 steps.
        const COUNT: usize = 200_000;
        let mut text = String::new();
        let mut marks = Vec::with_capacity(COUNT);
        for _ in 0..COUNT {
            marks.push(text.len()..text.len() + "wheel".len());
            text.push_str("wheel\n");
        }
        let started = std::time::Instant::now();

        // Act
        let found = places(&text, &marks);

        // Assert
        assert_eq!(found.len(), COUNT);
        assert_eq!(found[COUNT - 1], Some((COUNT - 1) * 6..(COUNT - 1) * 6 + 5));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            started.elapsed()
        );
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

        use super::super::{compose, description, kept, places, starts_a_run};
        use unicode_normalization::UnicodeNormalization as _;

        /// Text of the characters the canonical form treats apart: spaces,
        /// tabs, each line ending, a character that composes and its parts,
        /// one of several bytes, and characters that are reordered, composed
        /// or replaced when a text is composed.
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
                    // A mark below, which is put before the accent.
                    Just('\u{0323}'),
                    // Jamo that compose to a syllable, and a syllable.
                    Just('\u{1100}'),
                    Just('\u{1161}'),
                    Just('\u{11a8}'),
                    Just('\u{ac00}'),
                    // Starters that are replaced: by a letter, and by two
                    // marks that are no starters.
                    Just('\u{212b}'),
                    Just('\u{0f73}'),
                    Just('\u{0f71}'),
                ],
                0..12,
            )
            .prop_map(|characters| characters.into_iter().collect())
        }

        proptest! {
            #[test]
            fn composing_a_text_run_by_run_is_composing_it(
                text in text(),
                cuts in proptest::collection::vec(0usize..40, 0..4),
            ) {
                // Arrange: marks between characters of the text, in order.
                let mut offsets: Vec<usize> = cuts
                    .into_iter()
                    .map(|cut| {
                        let cut = cut.min(text.len());
                        (cut..=text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len())
                    })
                    .collect();
                offsets.sort_unstable();
                let marks: Vec<_> = offsets.as_chunks::<2>().0.iter().map(|pair| pair[0]..pair[1]).collect();

                // Act
                let (composed, found) = compose(&text, &marks);

                // Assert: the composed text, and each mark that has a place
                // holds what its text composes to by itself.
                let whole: String = text.nfc().collect();
                prop_assert_eq!(composed.as_ref(), whole.as_str());
                for (mark, place) in marks.iter().zip(found) {
                    if let Some(place) = place {
                        let alone: String = text[mark.clone()].nfc().collect();
                        prop_assert_eq!(&whole[place], alone.as_str());
                    }
                }
            }

            #[test]
            fn whether_a_mark_has_a_place_does_not_turn_on_text_elsewhere(
                text in text(),
                cuts in proptest::collection::vec(0usize..40, 0..4),
            ) {
                // Arrange: marks between characters of the text, and the
                // same text followed by a word that needs composing.
                let mut offsets: Vec<usize> = cuts
                    .into_iter()
                    .map(|cut| {
                        let cut = cut.min(text.len());
                        (cut..=text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len())
                    })
                    .collect();
                offsets.sort_unstable();
                let marks: Vec<_> = offsets.as_chunks::<2>().0.iter().map(|pair| pair[0]..pair[1]).collect();
                let longer = format!("{text} de\u{0301}bris");

                // Act
                let (alone, found) = compose(&text, &marks);
                let (beside, found_beside) = compose(&longer, &marks);

                // Assert: the same marks have a place, and hold the same.
                prop_assert_eq!(found.len(), found_beside.len());
                for (place, place_beside) in found.into_iter().zip(found_beside) {
                    prop_assert_eq!(
                        place.map(|place| alone[place].to_owned()),
                        place_beside.map(|place| beside[place].to_owned())
                    );
                }
            }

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
                // one has none only when what follows may join it.
                let mut end = 0;
                for (index, place) in found.iter().enumerate() {
                    let word = &parts[index].1;
                    let after = parts.get(index + 1).map_or(last.as_str(), |next| next.0.as_str());
                    if let Some(place) = place {
                        prop_assert!(place.start >= end);
                        prop_assert_eq!(&normalized[place.clone()], word.as_str());
                        end = place.end;
                    } else {
                        let joins = after.chars().next().is_some_and(|next| !starts_a_run(next));
                        prop_assert!(joins);
                    }
                }
            }
        }
    }
}

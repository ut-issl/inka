//! Semantic tokens: block ids colored as types, and the `CommonMark` inside
//! descriptions tokenized by a real parser.
//!
//! The `TextMate` grammar in `editors/vscode` deliberately keeps fence
//! contents flat — a line-regex grammar cannot parse `CommonMark` — so this
//! module supplies the markup structure: headings, emphasis, code, and links,
//! each as a `markup*` token type the extension maps onto the `TextMate`
//! scopes every theme already styles for Markdown. Ids are `type` tokens —
//! the one color for named nodes, definition and reference alike — with the
//! `declaration` modifier marking the definition.
//!
//! The items — terms, figures and tables — are tokenized whole, since only
//! the parser knows where one stands: the word that opens it is a `keyword`
//! (`term`, `figure` and `table` are identifiers anywhere else), `name` and
//! `file` are `property` tokens, its id is a `type` like that of a node, and
//! so is the id of every `{@id}` in a description or in a body. A reference
//! inside a piece of markup is cut out of it, so tokens still never overlap.
//!
//! Clients do not take multiline tokens, so every token is split per line
//! before the protocol's delta encoding.

use lsp_types::{
    SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokens, SemanticTokensLegend,
};
use pulldown_cmark::{Event, Options, Parser, Tag};

use inka_core::ast::ItemKind;
use inka_core::project::Project;
use inka_core::source::{FileId, SourceFile, Span};

use crate::{navigate, position};

/// Legend indices; [`legend`] lists the types in exactly this order.
const TYPE_TOKEN: u32 = 0;
const HEADING_TOKEN: u32 = 1;
const BOLD_TOKEN: u32 = 2;
const ITALIC_TOKEN: u32 = 3;
const CODE_TOKEN: u32 = 4;
const LINK_TOKEN: u32 = 5;
const KEYWORD_TOKEN: u32 = 6;
const PROPERTY_TOKEN: u32 = 7;

/// Bit of the `declaration` modifier, set on a definition's id.
const DECLARATION_BIT: u32 = 1;

/// The legend `initialize` announces; the indices the token stream carries
/// point into these lists.
pub fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: vec![
            SemanticTokenType::TYPE,
            SemanticTokenType::new("markupHeading"),
            SemanticTokenType::new("markupBold"),
            SemanticTokenType::new("markupItalic"),
            SemanticTokenType::new("markupCode"),
            SemanticTokenType::new("markupLink"),
            SemanticTokenType::KEYWORD,
            SemanticTokenType::PROPERTY,
        ],
        token_modifiers: vec![SemanticTokenModifier::DECLARATION],
    }
}

/// A token before delta encoding: absolute UTF-16 line/column coordinates.
#[derive(Clone, Copy)]
struct Absolute {
    line: u32,
    start: u32,
    length: u32,
    token_type: u32,
    modifiers: u32,
}

/// Every semantic token of one file, in the protocol's delta encoding.
pub fn full(project: &Project, file: FileId) -> Option<SemanticTokens> {
    let source = project.source_map.file(file)?;
    let mut found: Vec<Absolute> = Vec::new();
    for block in &project.blocks {
        let common = block.common();
        push(
            &mut found,
            source,
            file,
            common.id.span,
            TYPE_TOKEN,
            DECLARATION_BIT,
        );
        for child in block.references().map(|entry| &entry.id) {
            push(&mut found, source, file, child.span, TYPE_TOKEN, 0);
        }
        description_tokens(&mut found, source, file, common.description.span());
    }
    for item in &project.items {
        let keyword = item.kind.keyword();
        let opening = Span {
            end: item.span.start + keyword.len(),
            ..item.span
        };
        if source.text.get(opening.start..opening.end) == Some(keyword) {
            push(&mut found, source, file, opening, KEYWORD_TOKEN, 0);
        }
        push(
            &mut found,
            source,
            file,
            item.id.span,
            TYPE_TOKEN,
            DECLARATION_BIT,
        );
        let mut properties = vec![("name", item.name.span)];
        if let ItemKind::Figure(figure) = &item.kind {
            properties.push(("file", figure.path.span));
        }
        for (name, value) in properties {
            if let Some(span) = property_name(source, file, name, value) {
                push(&mut found, source, file, span, PROPERTY_TOKEN, 0);
            }
        }
        description_tokens(&mut found, source, file, item.body.span());
    }
    // The id of each `{@id}`, cut out of the markup it stands in.
    let mut references = Vec::new();
    for reference in navigate::item_references(project) {
        push(&mut references, source, file, reference.span, TYPE_TOKEN, 0);
    }
    let mut found = cut_out(found, &references);
    found.extend(references);
    found.sort_unstable_by_key(|token| (token.line, token.start));
    Some(SemanticTokens {
        result_id: None,
        data: encode(&found),
    })
}

/// The span of the property name `name` whose quoted value stands at
/// `value`: the word before the colon before the string. `None` when the
/// text between them is anything but spaces, as with a comment there.
fn property_name(source: &SourceFile, file: FileId, name: &str, value: Span) -> Option<Span> {
    if value.file_id != file {
        return None;
    }
    let before = source.text.get(..value.start)?.trim_end();
    let before = before.strip_suffix(':')?.trim_end();
    before.ends_with(name).then_some(Span {
        file_id: file,
        start: before.len() - name.len(),
        end: before.len(),
    })
}

/// `tokens` without the columns `holes` take: a token a hole lies in is
/// split around it, so that the hole's own token overlaps nothing.
///
/// The holes are sorted once and each token looks up its first one, so the
/// work grows with the tokens and the holes they hold, not with their
/// product: a description may carry thousands of references.
fn cut_out(tokens: Vec<Absolute>, holes: &[Absolute]) -> Vec<Absolute> {
    // The holes do not overlap one another, so in the order of their starts
    // their ends are in order too.
    let mut holes: Vec<(u32, u32, u32)> = holes
        .iter()
        .map(|hole| (hole.line, hole.start, hole.start + hole.length))
        .collect();
    holes.sort_unstable();
    let mut kept = Vec::with_capacity(tokens.len());
    for token in tokens {
        let mut start = token.start;
        let end = token.start + token.length;
        let first =
            holes.partition_point(|&(line, _, hole_end)| (line, hole_end) <= (token.line, start));
        for &(_, hole_start, hole_end) in holes[first..]
            .iter()
            .take_while(|&&(line, hole_start, _)| line == token.line && hole_start < end)
        {
            if hole_start > start {
                kept.push(Absolute {
                    start,
                    length: hole_start - start,
                    ..token
                });
            }
            start = start.max(hole_end);
        }
        if start < end {
            kept.push(Absolute {
                start,
                length: end - start,
                ..token
            });
        }
    }
    kept
}

/// Appends `span` as tokens of `token_type`, one per line it touches.
fn push(
    found: &mut Vec<Absolute>,
    source: &SourceFile,
    file: FileId,
    span: Span,
    token_type: u32,
    modifiers: u32,
) {
    if span.file_id != file {
        return;
    }
    for (start, end) in line_segments(source, span) {
        let from = position::position(source, start);
        let to = position::position(source, end);
        let length = to.character.saturating_sub(from.character);
        if length == 0 {
            continue;
        }
        found.push(Absolute {
            line: from.line,
            start: from.character,
            length,
            token_type,
            modifiers,
        });
    }
}

/// Splits a byte span at line breaks, dropping the breaks themselves and any
/// `\r` of a CRLF ending.
fn line_segments(source: &SourceFile, span: Span) -> Vec<(usize, usize)> {
    let text = &source.text;
    let mut segments = Vec::new();
    let mut start = span.start.min(text.len());
    let span_end = span.end.min(text.len());
    while start < span_end {
        let line_end = text[start..span_end]
            .find('\n')
            .map_or(span_end, |found| start + found);
        let mut end = line_end;
        if end > start && text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        if end > start {
            segments.push((start, end));
        }
        start = line_end + 1;
    }
    segments
}

/// Tokenizes the `CommonMark` of one description.
///
/// The parser sees the text the way `normalize::description` reads it —
/// trailing whitespace stripped and the common space indent removed, since
/// four leading spaces would turn prose into an indented code block — while
/// every emitted range is mapped back onto the raw fence bytes on screen.
/// Only the outermost construct of a nested piece of markup is emitted, so
/// tokens never overlap.
fn description_tokens(found: &mut Vec<Absolute>, source: &SourceFile, file: FileId, span: Span) {
    if span.file_id != file || span.end > source.text.len() || span.start > span.end {
        return;
    }
    let raw = &source.text[span.start..span.end];
    let (dedented, lines) = dedent(raw);
    let mut skip_until = 0;
    for (event, range) in Parser::new_ext(&dedented, Options::empty()).into_offset_iter() {
        if range.start < skip_until {
            continue;
        }
        let token_type = match event {
            Event::Start(Tag::Heading { .. }) => HEADING_TOKEN,
            Event::Start(Tag::Strong) => BOLD_TOKEN,
            Event::Start(Tag::Emphasis) => ITALIC_TOKEN,
            Event::Start(Tag::CodeBlock(_)) | Event::Code(_) => CODE_TOKEN,
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => LINK_TOKEN,
            _ => continue,
        };
        skip_until = range.end;
        for (start, end) in map_back(&lines, range.start, range.end) {
            push(
                found,
                source,
                file,
                Span {
                    file_id: file,
                    start: span.start + start,
                    end: span.start + end,
                },
                token_type,
                0,
            );
        }
    }
}

/// One dedented line's offsets: where it starts in the dedented text, and
/// where its kept content starts in the raw fence slice.
struct DedentedLine {
    dedented_start: usize,
    raw_start: usize,
    length: usize,
}

/// Rebuilds the fence content close to the way `normalize::description`
/// reads it — line endings unified, trailing whitespace stripped, the common
/// space indent removed — keeping per line the way back into the raw slice.
/// The indent rule mirrors `normalize::common_indent`: only spaces count,
/// measured over non-blank lines. NFC composition is deliberately skipped:
/// the mapping must stay byte-exact, and composition never changes markup
/// structure.
fn dedent(raw: &str) -> (String, Vec<DedentedLine>) {
    let raw_lines = split_lines(raw);
    let indent = raw_lines
        .iter()
        .filter(|(_, line)| !line.is_empty())
        .map(|(_, line)| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);

    let mut dedented = String::with_capacity(raw.len());
    let mut lines = Vec::with_capacity(raw_lines.len());
    for (index, (raw_offset, line)) in raw_lines.iter().enumerate() {
        let kept = if line.is_empty() {
            line
        } else {
            &line[indent..]
        };
        lines.push(DedentedLine {
            dedented_start: dedented.len(),
            raw_start: raw_offset + (line.len() - kept.len()),
            length: kept.len(),
        });
        dedented.push_str(kept);
        if index + 1 < raw_lines.len() {
            dedented.push('\n');
        }
    }
    (dedented, lines)
}

/// Lines of `raw` with their start offsets, split at `\n`, `\r\n`, and lone
/// `\r` — the same three endings `normalize::description` unifies — each
/// already trimmed of trailing whitespace.
fn split_lines(raw: &str) -> Vec<(usize, &str)> {
    let bytes = raw.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        let advance = match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => 2,
            b'\n' | b'\r' => 1,
            _ => {
                index += 1;
                continue;
            }
        };
        lines.push((start, raw[start..index].trim_end()));
        index += advance;
        start = index;
    }
    lines.push((start, raw[start..].trim_end()));
    lines
}

/// Maps a dedented byte range back to raw-slice ranges, one per line it
/// touches. Line breaks separate segments, so nothing here can span one.
/// `lines` is ordered by `dedented_start`, so the scan starts at the first
/// line reaching `start` and stops past `end`.
fn map_back(lines: &[DedentedLine], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut segments = Vec::new();
    let first = lines.partition_point(|line| line.dedented_start + line.length <= start);
    for line in &lines[first..] {
        if line.dedented_start >= end {
            break;
        }
        let line_end = line.dedented_start + line.length;
        let segment_start = start.max(line.dedented_start);
        let segment_end = end.min(line_end);
        if segment_start < segment_end {
            let raw = line.raw_start + (segment_start - line.dedented_start);
            segments.push((raw, raw + (segment_end - segment_start)));
        }
    }
    segments
}

/// The protocol's delta encoding over position-sorted tokens.
fn encode(found: &[Absolute]) -> Vec<SemanticToken> {
    let mut data = Vec::with_capacity(found.len());
    let (mut line, mut start) = (0, 0);
    for token in found {
        let delta_line = token.line - line;
        let delta_start = if delta_line == 0 {
            token.start - start
        } else {
            token.start
        };
        data.push(SemanticToken {
            delta_line,
            delta_start,
            length: token.length,
            token_type: token.token_type,
            token_modifiers_bitset: token.modifiers,
        });
        line = token.line;
        start = token.start;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedent_strips_the_common_indent_and_maps_offsets_back() {
        // Arrange: two content lines indented by two, one blank line between.
        let raw = "  # Goal\n\n  body\n";

        // Act
        let (dedented, lines) = dedent(raw);

        // Assert: the parser sees dedented text…
        assert_eq!(dedented, "# Goal\n\nbody\n");
        // …and the heading's range [0, 6) maps back behind the indent.
        assert_eq!(map_back(&lines, 0, 6), [(2, 8)]);
        // `body` sits at dedented [8, 12), raw [12, 16).
        assert_eq!(map_back(&lines, 8, 12), [(12, 16)]);
    }

    #[test]
    fn map_back_splits_a_range_spanning_lines_per_line() {
        // Arrange
        let (dedented, lines) = dedent("  one\n  two\n");
        assert_eq!(dedented, "one\ntwo\n");

        // Act: a range covering both words and the break between them.
        let segments = map_back(&lines, 0, 7);

        // Assert: two segments, neither containing the line break.
        assert_eq!(segments, [(2, 5), (8, 11)]);
    }

    #[test]
    fn lone_carriage_returns_split_lines_like_normalize() {
        // Arrange: old-Mac endings — no `\n` anywhere in the fence.
        let (dedented, lines) = dedent("  # Goal\r  body\r");

        // Assert: two lines, so the heading cannot swallow the body…
        assert_eq!(dedented, "# Goal\nbody\n");
        // …and both map back behind their own line's indent.
        assert_eq!(map_back(&lines, 0, 6), [(2, 8)]);
        assert_eq!(map_back(&lines, 7, 11), [(11, 15)]);
    }

    #[test]
    fn crlf_endings_neither_pad_lengths_nor_shift_the_mapping() {
        // Arrange
        let (dedented, lines) = dedent("  one\r\n  two\r\n");

        // Assert: `two` sits at dedented [4, 7) and raw [9, 12) — the `\r`
        // bytes are separators, never columns.
        assert_eq!(dedented, "one\ntwo\n");
        assert_eq!(map_back(&lines, 4, 7), [(9, 12)]);
    }

    #[test]
    fn a_tab_indented_line_pins_the_dedent_to_zero() {
        // Arrange: mirrors the normalize rule — a tab is content.
        let (dedented, lines) = dedent("  spaced\n\ttabbed");

        // Assert
        assert_eq!(dedented, "  spaced\n\ttabbed");
        assert_eq!(map_back(&lines, 0, 2), [(0, 2)]);
    }

    fn markup(line: u32, start: u32, length: u32) -> Absolute {
        Absolute {
            line,
            start,
            length,
            token_type: BOLD_TOKEN,
            modifiers: 0,
        }
    }

    fn columns(tokens: &[Absolute]) -> Vec<(u32, u32, u32)> {
        tokens
            .iter()
            .map(|token| (token.line, token.start, token.length))
            .collect()
    }

    #[test]
    fn a_hole_splits_the_token_it_lies_in_and_no_other() {
        // Arrange: a token with two holes, one with a hole at its end, one
        // on another line, and holes given out of order.
        let tokens = vec![markup(0, 0, 10), markup(0, 20, 5), markup(1, 2, 4)];
        let holes = [
            markup(0, 22, 3),
            markup(0, 6, 2),
            markup(0, 2, 2),
            markup(2, 2, 4),
        ];

        // Act
        let kept = cut_out(tokens, &holes);

        // Assert
        assert_eq!(
            columns(&kept),
            [(0, 0, 2), (0, 4, 2), (0, 8, 2), (0, 20, 2), (1, 2, 4)]
        );
    }

    #[test]
    fn cutting_many_references_out_of_many_spans_of_markup_takes_time_in_their_number() {
        // Arrange: 200,000 spans of markup on one line, each ten columns
        // with a hole of two in it. Looking at every hole for every token
        // is 4 × 10^10 steps, minutes of work; looking each one up is done
        // at once.
        let count: u32 = 200_000;
        let tokens: Vec<Absolute> = (0..count).map(|index| markup(0, index * 10, 8)).collect();
        let holes: Vec<Absolute> = (0..count)
            .map(|index| markup(0, index * 10 + 3, 2))
            .collect();

        // Act
        let started = std::time::Instant::now();
        let kept = cut_out(tokens, &holes);
        let taken = started.elapsed();

        // Assert: each span is cut in two, well inside a bound no machine
        // meets by the product.
        assert_eq!(kept.len(), 2 * count as usize);
        assert_eq!(columns(&kept[..2]), [(0, 0, 3), (0, 5, 3)]);
        assert!(taken < std::time::Duration::from_secs(10), "took {taken:?}");
    }

    #[test]
    fn encode_writes_the_protocol_deltas() {
        // Arrange: two tokens on one line, then one on a later line.
        let found = vec![
            Absolute {
                line: 0,
                start: 10,
                length: 4,
                token_type: TYPE_TOKEN,
                modifiers: DECLARATION_BIT,
            },
            Absolute {
                line: 0,
                start: 20,
                length: 2,
                token_type: CODE_TOKEN,
                modifiers: 0,
            },
            Absolute {
                line: 3,
                start: 5,
                length: 1,
                token_type: TYPE_TOKEN,
                modifiers: 0,
            },
        ];

        // Act
        let data = encode(&found);

        // Assert: same-line deltas are column-relative, a new line resets.
        assert_eq!(
            data,
            [
                SemanticToken {
                    delta_line: 0,
                    delta_start: 10,
                    length: 4,
                    token_type: TYPE_TOKEN,
                    token_modifiers_bitset: DECLARATION_BIT,
                },
                SemanticToken {
                    delta_line: 0,
                    delta_start: 10,
                    length: 2,
                    token_type: CODE_TOKEN,
                    token_modifiers_bitset: 0,
                },
                SemanticToken {
                    delta_line: 3,
                    delta_start: 5,
                    length: 1,
                    token_type: TYPE_TOKEN,
                    token_modifiers_bitset: 0,
                },
            ]
        );
    }

    /// Loads a one-file project around `argument` and hands back its tokens.
    fn tokens_of(argument: &str) -> SemanticTokens {
        let temp = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(temp.path().join("argument")).expect("argument dir");
        std::fs::write(
            temp.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n",
        )
        .expect("manifest");
        std::fs::write(temp.path().join("argument/a.inka"), argument).expect("argument");
        let project = inka_core::project::load_project(temp.path())
            .result
            .expect("the scenario loads");
        let (file, _) = project
            .source_map
            .files()
            .next()
            .expect("one file is loaded");
        full(&project, file).expect("the file is in the map")
    }

    #[test]
    fn a_defeaters_entry_is_a_type_reference_like_a_supporters_one() {
        // Arrange & Act: `doubt` is named on line 5.
        let tokens = tokens_of(concat!(
            "objective root {\n  ```\n  ok\n  ```\n  supporters: leaf\n  defeaters: doubt\n}\n",
            "fiat leaf {\n  ```\n  ok\n  ```\n}\n",
            "fiat doubt {\n  ```\n  no\n  ```\n}\n",
        ));

        // Assert: the token after the `leaf` reference is on the next line,
        // at the column of `doubt`, five columns long, a type, and no
        // declaration. Its own declaration, further down, has the modifier.
        let mut line = 0;
        let absolute: Vec<(u32, u32, u32, u32, u32)> = tokens
            .data
            .iter()
            .map(|token| {
                line += token.delta_line;
                (
                    line,
                    token.delta_start,
                    token.length,
                    token.token_type,
                    token.token_modifiers_bitset,
                )
            })
            .collect();
        assert!(
            absolute.contains(&(5, 13, 5, TYPE_TOKEN, 0)),
            "{absolute:?}"
        );
        assert!(
            absolute.contains(&(12, 5, 5, TYPE_TOKEN, DECLARATION_BIT)),
            "{absolute:?}"
        );
    }

    #[test]
    fn nested_markup_emits_only_the_outermost_construct() {
        // Arrange & Act: a bold span containing inline code, in one block.
        let tokens = tokens_of("fiat leaf {\n  ```\n  holds **`tight`**\n  ```\n}\n");

        // Assert: the id plus one bold token covering `**`tight`**` whole —
        // no separate code token inside it.
        let types: Vec<u32> = tokens.data.iter().map(|token| token.token_type).collect();
        assert_eq!(types, [TYPE_TOKEN, BOLD_TOKEN]);
        // The whole of ``**`tight`**``, delimiters included: 11 columns.
        assert_eq!(tokens.data[1].length, 11);
    }

    #[test]
    fn multibyte_text_maps_tokens_onto_utf16_columns() {
        // Arrange & Act: three CJK characters (3 bytes, 1 UTF-16 unit each)
        // sit before the bold span.
        let tokens = tokens_of("fiat leaf {\n  ```\n  日本語 **太字** です\n  ```\n}\n");

        // Assert: the bold token starts at UTF-16 column 6 (two spaces, three
        // CJK units, one space) and is 6 units long — byte offsets would put
        // it at column 12 with length 10.
        let bold = &tokens.data[1];
        assert_eq!(
            (
                bold.delta_line,
                bold.delta_start,
                bold.length,
                bold.token_type
            ),
            (2, 6, 6, BOLD_TOKEN)
        );
    }
}

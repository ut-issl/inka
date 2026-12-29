//! Rendering of core findings as annotated source snippets via ariadne.
//!
//! Errors and warnings are rendered interleaved in source order — the order
//! [`Diagnostics::in_source_order`] defines — so a reader walks the file top
//! to bottom regardless of which lane a finding sits in. Anchored findings
//! become labelled snippets pointing at the offending span; project-wide
//! judgements (a missing objective, for instance) carry no span and render as
//! a plain `severity: message` line. Byte offsets are selected so the output
//! matches the byte-offset spans the core produces.
//!
//! A snippet is text out of a source file, and a terminal must not get the
//! control characters and the bidirectional controls such a file may carry
//! (`inka_core::stand_in`): each is printed as its stand-in, as in
//! `<U+202E>`, and the span of a finding is moved to where its text then
//! is. `inka check` warns of every such character, so a snippet that names
//! one shows it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Write;

use ariadne::{Config, IndexType, Label, Report, ReportKind, sources};
use inka_core::source::{DiagnosticRef, Diagnostics, FileId, SourceMap};
use inka_core::stand_in::{self, Run};

/// The text of a source file as a snippet prints it, and where each byte of
/// the file is in it.
struct Printed<'a> {
    text: Cow<'a, str>,
    /// For each stand-in, the offset its character has in the file, and how
    /// many bytes longer the printed text is up to and including it.
    longer: Vec<(usize, usize)>,
}

impl<'a> Printed<'a> {
    /// A carriage return stays: the snippets end a line at one, and print
    /// none.
    fn of(text: &'a str) -> Self {
        let stood_in = |character: char| stand_in::is_stood_in(character) && character != '\r';
        if !text.contains(stood_in) {
            return Self {
                text: Cow::Borrowed(text),
                longer: Vec::new(),
            };
        }
        let mut printed = String::with_capacity(text.len());
        let mut longer = Vec::new();
        let mut offset = 0;
        for run in stand_in::runs(text) {
            match run {
                Run::Text(written) => {
                    printed.push_str(written);
                    offset += written.len();
                }
                Run::StandIn('\r') => {
                    printed.push('\r');
                    offset += 1;
                }
                Run::StandIn(character) => {
                    printed.push_str(&stand_in::stand_in(character));
                    longer.push((offset, printed.len() - offset - character.len_utf8()));
                    offset += character.len_utf8();
                }
            }
        }
        Self {
            text: Cow::Owned(printed),
            longer,
        }
    }

    /// Where the byte at `offset` of the file is in the printed text: the
    /// start of a stand-in for the start of its character, and its end for
    /// the end.
    fn at(&self, offset: usize) -> usize {
        let before = self.longer.partition_point(|&(start, _)| start < offset);
        offset + before.checked_sub(1).map_or(0, |last| self.longer[last].1)
    }
}

/// Writes every finding in `diagnostics` to `out` in source order, resolving
/// spans through `source_map`.
///
/// `color` enables ANSI colouring of the snippets; callers pass `false` when
/// `out` is not a terminal so piped output and snapshots stay plain.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out`.
pub fn render(
    source_map: &SourceMap,
    diagnostics: &Diagnostics,
    out: &mut impl Write,
    color: bool,
) -> std::io::Result<()> {
    let ordered = diagnostics.in_source_order();

    // Display name and borrowed text per referenced file, in one pass.
    // ariadne identifies a file by the value it also prints as the filename,
    // so the display path doubles as the cache key.
    let files: BTreeMap<FileId, (String, Printed<'_>)> = ordered
        .iter()
        .filter_map(|diagnostic| diagnostic.span().map(|span| span.file_id))
        .filter_map(|file_id| {
            source_map.file(file_id).map(|file| {
                (
                    file_id,
                    (file.path.display().to_string(), Printed::of(&file.text)),
                )
            })
        })
        .collect();
    let mut cache = sources(
        files
            .values()
            .map(|(name, printed)| (name.clone(), printed.text.as_ref())),
    );

    for diagnostic in ordered {
        match diagnostic.span().and_then(|span| {
            files
                .get(&span.file_id)
                .map(|(name, printed)| (name.clone(), printed.at(span.start)..printed.at(span.end)))
        }) {
            Some((name, range)) => {
                Report::build(kind(diagnostic), (name.clone(), range.clone()))
                    .with_config(
                        Config::default()
                            .with_color(color)
                            .with_index_type(IndexType::Byte),
                    )
                    .with_message(diagnostic.message())
                    .with_label(Label::new((name, range)).with_message(diagnostic.message()))
                    .finish()
                    .write(&mut cache, &mut *out)?;
            }
            // Unanchored, or a span whose file is absent from the map: fall
            // back to a bare line rather than dropping the finding.
            None => writeln!(out, "{diagnostic}")?,
        }
    }
    Ok(())
}

/// Maps a finding's lane onto the matching ariadne report kind — the one
/// point where the error/warning distinction becomes a display attribute.
fn kind(diagnostic: DiagnosticRef<'_>) -> ReportKind<'static> {
    match diagnostic {
        DiagnosticRef::Error(_) => ReportKind::Error,
        DiagnosticRef::Warning(_) => ReportKind::Warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_without_such_a_character_is_printed_as_it_is() {
        let printed = Printed::of("fiat x {\r\n\t日本語\n}\n");

        assert!(matches!(printed.text, Cow::Borrowed(_)));
        assert_eq!(printed.at(0), 0);
        assert_eq!(printed.at(14), 14);
    }

    #[test]
    fn a_span_is_moved_to_where_its_text_is_once_the_stand_ins_are_printed() {
        // Arrange: an escape of one byte, then an override of three.
        let text = "a\u{1b}b\u{202E}c";

        // Act
        let printed = Printed::of(text);

        // Assert: what is before a stand-in stays, the start of a character
        // is the start of its stand-in and its end the end, and what
        // follows is moved by what the stand-ins added.
        assert_eq!(printed.text, "a<U+001B>b<U+202E>c");
        let at = |offset: usize| &printed.text[printed.at(offset)..];
        assert_eq!(at(0), "a<U+001B>b<U+202E>c");
        assert_eq!(at(1), "<U+001B>b<U+202E>c");
        assert_eq!(at(2), "b<U+202E>c");
        assert_eq!(at(3), "<U+202E>c");
        assert_eq!(at(6), "c");
        assert_eq!(at(7), "");
    }

    #[test]
    fn a_carriage_return_is_left_to_end_its_line() {
        let printed = Printed::of("a\r\nb\u{7}\r\n");

        assert_eq!(printed.text, "a\r\nb<U+0007>\r\n");
        assert_eq!(&printed.text[printed.at(5)..], "\r\n");
    }
}

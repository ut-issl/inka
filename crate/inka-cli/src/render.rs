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
//! What is printed here comes from the project, and a terminal must not
//! get the control characters and the bidirectional controls a project may
//! carry (`inka_core::stand_in`): in the text of its files, in the name of a
//! file, and in a message that quotes either. This is the one place the
//! findings of every command reach the terminal, so each such character is
//! made its stand-in here, as in `<U+202E>`: in the message, in the name of
//! the file, and in the snippet, where the label of a finding is moved to
//! where its text then is. The header keeps the position the finding has in
//! the file as it is written. `inka check` warns of every such character, so
//! a snippet that names one shows it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::io::Write;

use ariadne::{Config, IndexType, Label, Report, ReportKind, sources};
use inka_core::source::{DiagnosticRef, Diagnostics, FileId, SourceMap};
use inka_core::stand_in::{self, Run};

/// The text of a source file as a snippet prints it, and where each byte of
/// the file is in it.
struct Printed<'a> {
    /// The text as the file has it.
    written: &'a str,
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
                written: text,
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
            written: text,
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

    /// The place in the printed text that has the line and the column the
    /// byte at `offset` has in the file as written: what the header of a
    /// finding names. A stand-in is longer than its character, so on a line
    /// that has one this is to the left of where the byte is printed.
    fn header(&self, offset: usize) -> usize {
        let line = self.written[..offset]
            .rfind(['\n', '\r'])
            .map_or(0, |end| end + 1);
        let column = self.written[line..offset].chars().count();
        let printed_line = self.at(line);
        let rest = &self.text[printed_line..];
        printed_line
            + rest
                .char_indices()
                .nth(column)
                .map_or(rest.len(), |(at, _)| at)
    }
}

/// A source file as the snippets know it: the file it is, by its id, and
/// the name it is printed under. Two files may be printed under one name —
/// one whose name carries an escape, and one whose name spells the stand-in
/// of that escape — and are still two files: a finding in one must not be
/// shown on the text of the other.
#[derive(Debug, Clone)]
struct Named {
    file_id: FileId,
    name: String,
}

impl PartialEq for Named {
    fn eq(&self, other: &Self) -> bool {
        self.file_id == other.file_id
    }
}

impl Eq for Named {}

impl std::hash::Hash for Named {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.file_id.hash(state);
    }
}

impl std::fmt::Display for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// `text` as a terminal may get it: each character that is not drawn as
/// written as its stand-in, bare. What a command writes to the terminal
/// outside a finding — an error it words itself, a report without styling —
/// goes through this, and a text that has been through it is unchanged by
/// it.
pub fn printed(text: &str) -> Cow<'_, str> {
    if !text.contains(stand_in::is_stood_in) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(
        stand_in::runs(text)
            .into_iter()
            .map(|run| match run {
                Run::Text(written) => Cow::Borrowed(written),
                Run::StandIn(character) => Cow::Owned(stand_in::stand_in(character)),
            })
            .collect(),
    )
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

    // Display name and printed text per referenced file, each file once
    // however many findings are in it. ariadne prints the value it
    // identifies a file by, so that value is the file's id, shown as its
    // name ([`Named`]).
    let mut files: BTreeMap<FileId, (Named, Printed<'_>)> = BTreeMap::new();
    for file_id in ordered
        .iter()
        .filter_map(|diagnostic| diagnostic.span().map(|span| span.file_id))
    {
        if let Entry::Vacant(vacant) = files.entry(file_id)
            && let Some(file) = source_map.file(file_id)
        {
            vacant.insert((
                Named {
                    file_id,
                    name: printed(&file.path.display().to_string()).into_owned(),
                },
                Printed::of(&file.text),
            ));
        }
    }
    let mut cache = sources(
        files
            .values()
            .map(|(name, printed)| (name.clone(), printed.text.as_ref())),
    );

    for diagnostic in ordered {
        let message = printed(diagnostic.message());
        match diagnostic.span().and_then(|span| {
            files.get(&span.file_id).map(|(name, printed)| {
                (
                    name.clone(),
                    printed.header(span.start),
                    printed.at(span.start)..printed.at(span.end),
                )
            })
        }) {
            Some((name, header, range)) => {
                // The header names where the finding is in the file as
                // written; the label is where its text is printed.
                Report::build(kind(diagnostic), (name.clone(), header..header))
                    .with_config(
                        Config::default()
                            .with_color(color)
                            .with_index_type(IndexType::Byte),
                    )
                    .with_message(&message)
                    .with_label(Label::new((name, range)).with_message(&message))
                    .finish()
                    .write(&mut cache, &mut *out)?;
            }
            // Unanchored, or a span whose file is absent from the map: fall
            // back to a bare line rather than dropping the finding.
            None => writeln!(out, "{}", printed(&diagnostic.to_string()))?,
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
    use inka_core::source::{Error, Span, Warning};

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

    /// What `render` prints, without colour, for `diagnostics` on one file.
    fn rendered(path: &str, text: &str, found: impl Fn(FileId) -> Diagnostics) -> String {
        let mut map = SourceMap::new();
        let file_id = map.add_file(path.into(), text.to_owned());
        let mut out = Vec::new();
        render(&map, &found(file_id), &mut out, false).expect("writing to a vec succeeds");
        String::from_utf8(out).expect("UTF-8")
    }

    #[test]
    fn the_header_names_the_column_of_the_file_as_written_and_the_label_is_under_the_text() {
        // Arrange: an error at the `@`, the twenty-first character, after
        // an override whose stand-in is seven characters longer.
        let text = "fiat x { test: \"a\u{202e}\" @ }\n";
        let at = text.find('@').expect("the text has one");

        // Act
        let out = rendered("a.inka", text, |file_id| Diagnostics {
            errors: vec![Error::new(
                Span {
                    file_id,
                    start: at,
                    end: at + 1,
                },
                "unexpected `@`",
            )],
            warnings: Vec::new(),
        });

        // Assert: the header counts as the file does, and the mark is under
        // the `@` of the printed line, seven columns further.
        assert!(out.contains("[ a.inka:1:21 ]"), "{out}");
        let lines: Vec<&str> = out.lines().collect();
        let snippet = lines
            .iter()
            .position(|line| line.contains("fiat x { test: \"a<U+202E>\" @ }"))
            .expect(&out);
        let column = |line: &str, mark: char| {
            line.chars()
                .position(|character| character == mark)
                .expect(&out)
        };
        assert_eq!(column(lines[snippet + 1], '┬'), column(lines[snippet], '@'));
    }

    #[test]
    fn a_finding_before_any_stand_in_of_its_line_has_the_same_header_as_ever() {
        let text = "one\ntwo \u{7}\u{1b} three\n";

        let out = rendered("a.inka", text, |file_id| Diagnostics {
            errors: Vec::new(),
            warnings: vec![Warning::new(
                Span {
                    file_id,
                    start: 8,
                    end: 9,
                },
                "here",
            )],
        });

        assert!(out.contains("[ a.inka:2:5 ]"), "{out}");
        assert!(out.contains("two <U+0007><U+001B> three"), "{out}");
    }

    #[test]
    fn a_message_and_the_name_of_a_file_reach_the_terminal_with_stand_ins() {
        // Arrange: an anchored finding in a file whose name carries an
        // escape, and an unanchored one that quotes an override.
        let out = rendered("a\u{1b}[2J.inka", "fiat x {}\n", |file_id| Diagnostics {
            errors: vec![Error::unanchored("cannot read `ev\u{202e}.json`")],
            warnings: vec![Warning::new(
                Span {
                    file_id,
                    start: 5,
                    end: 6,
                },
                "`x\u{1b}[31m` is odd",
            )],
        });

        // Assert
        assert!(out.contains("[ a<U+001B>[2J.inka:1:6 ]"), "{out:?}");
        assert!(out.contains("Warning: `x<U+001B>[31m` is odd"), "{out:?}");
        assert!(
            out.contains("error: cannot read `ev<U+202E>.json`\n"),
            "{out:?}"
        );
        assert!(
            !out.chars()
                .any(|character| character != '\n' && stand_in::is_stood_in(character)),
            "{out:?}"
        );
    }

    #[test]
    fn two_files_printed_under_one_name_each_show_their_own_text() {
        // Arrange: a file whose name carries an escape, and one whose name
        // spells the stand-in of that escape, with a finding in each.
        let mut map = SourceMap::new();
        let escape = map.add_file(
            "a\u{1b}.inka".into(),
            "fiat with_the_escape {}\n".to_owned(),
        );
        let spelled = map.add_file("a<U+001B>.inka".into(), "fiat spelled_out {}\n".to_owned());
        let at = |file_id, message: &str| {
            Warning::new(
                Span {
                    file_id,
                    start: 5,
                    end: 6,
                },
                message,
            )
        };
        let diagnostics = Diagnostics {
            errors: Vec::new(),
            warnings: vec![at(escape, "in the first"), at(spelled, "in the second")],
        };

        // Act
        let mut out = Vec::new();
        render(&map, &diagnostics, &mut out, false).expect("writing to a vec succeeds");
        let out = String::from_utf8(out).expect("UTF-8");

        // Assert: both are named alike, and each finding is on its own text.
        assert_eq!(out.matches("[ a<U+001B>.inka:1:6 ]").count(), 2, "{out}");
        let (first, second) = out.split_once("Warning: in the second").expect(&out);
        assert!(first.contains("fiat with_the_escape {}"), "{out}");
        assert!(!first.contains("spelled_out"), "{out}");
        assert!(second.contains("fiat spelled_out {}"), "{out}");
        assert!(!second.contains("with_the_escape"), "{out}");
    }

    #[test]
    fn a_text_that_has_been_printed_is_unchanged_by_printing_it_again() {
        let once = printed("a\u{1b}b\u{202e}\r\n").into_owned();

        assert_eq!(once, "a<U+001B>b<U+202E><U+000D>\n");
        assert_eq!(printed(&once), once);
        assert!(matches!(printed("as written\n\t"), Cow::Borrowed(_)));
    }
}

//! The canonical layout of a `.inka` file, as `formatting.md` defines it.
//!
//! Formatting is printing the syntax tree back out: the file is lexed and
//! parsed, and every element is written in a fixed place — comments directly
//! above their anchor, properties in a fixed order, one list entry per line.
//! Nothing is carried over from the source layout except what the tree holds,
//! so the output depends only on the tree, which makes formatting idempotent.
//!
//! Because comments are part of the tree and each one is written where the
//! attachment rules read it back from, reparsing the output yields the same
//! tree. Fence content is the one place the text itself changes; see
//! [`fence`] for how that is kept from changing a view hash.

mod fence;

use std::collections::HashMap;
use std::hash::BuildHasher;

use crate::ast::{
    Block, BlockCommon, Comment, Deadline, Description, FiatPromoteTarget, Item, ItemKind,
    ListEntry, ObjectivePromoteTarget, SourceRef,
};
use crate::lexer::{Lexer, Token, TokenKind};
use crate::parser::{Parse, parse};
use crate::source::{Error, FileId, Span, Spanned};

/// One level of indentation.
const INDENT: &str = "    ";

/// Formats one `.inka` source text into the canonical layout.
///
/// `values` are the project's values, which decide whether re-indenting a
/// fence would change its contract and so must be skipped.
///
/// # Errors
///
/// Returns the lexer or parser errors of a text that does not parse; such a
/// text is never formatted. As a last line of defence, the output is parsed
/// again too, and a text whose output would not parse is refused with an
/// error rather than handed back to be written over the original.
pub fn format_source<S: BuildHasher>(
    file_id: FileId,
    text: &str,
    values: &HashMap<String, String, S>,
) -> Result<String, Vec<Error>> {
    let parsed = lex_and_parse(file_id, text)?;
    let formatted = print(&parsed, values);
    if lex_and_parse(file_id, &formatted).is_err() {
        return Err(vec![Error::unanchored(
            "formatting this file would produce text that does not parse, so it is left \
             as written; this is a bug in the formatter",
        )]);
    }
    Ok(formatted)
}

fn lex_and_parse(file_id: FileId, text: &str) -> Result<Parse, Vec<Error>> {
    let tokens = Lexer::new(file_id, text)
        .lex()
        .map_err(|error| vec![error])?;
    let parsed = parse(file_id, &tokens);
    if parsed.errors.is_empty() {
        Ok(parsed)
    } else {
        Err(parsed.errors)
    }
}

/// Prints an error-free parse in the canonical layout.
fn print<S: BuildHasher>(parsed: &Parse, values: &HashMap<String, String, S>) -> String {
    let mut out = Printer::default();
    // The blocks and the items, in the order they are written.
    let mut entries: Vec<Entry<'_>> = parsed
        .blocks
        .iter()
        .map(Entry::Block)
        .chain(parsed.items.iter().map(Entry::Item))
        .collect();
    entries.sort_by_key(Entry::start);
    if let Some(comment) = &parsed.comment {
        out.comment(0, Some(comment));
        if !entries.is_empty() {
            out.blank_line();
        }
    }
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.blank_line();
        }
        match entry {
            Entry::Block(block) => out.block(&Body::of(block), values),
            Entry::Item(item) => out.item(item, values),
        }
    }
    out.text
}

/// One block of a file: a node of the argument, or an item.
enum Entry<'a> {
    Block(&'a Block),
    Item(&'a Item),
}

impl Entry<'_> {
    /// Where the entry begins in its file.
    fn start(&self) -> usize {
        match self {
            Self::Block(block) => block.common().span.start,
            Self::Item(item) => item.span.start,
        }
    }
}

/// A block's printable parts, whatever its mode.
struct Body<'a> {
    keyword: &'static str,
    common: &'a BlockCommon,
    supporters: Option<List<'a>>,
    defeaters: Option<List<'a>>,
    source: Option<(&'a SourceRef, Option<&'a Comment>)>,
    deadline: Option<&'a Deadline>,
    promote: Option<(&'static str, Option<&'a Comment>)>,
}

/// A `supporters:` or `defeaters:` property: its entries and its own comment.
struct List<'a> {
    entries: &'a [ListEntry],
    comment: Option<&'a Comment>,
}

impl<'a> Body<'a> {
    fn of(block: &'a Block) -> Self {
        let common = block.common();
        let deadline = block.deadline();
        let defeaters = common.defeaters.as_ref().map(|defeaters| List {
            entries: &defeaters.entries,
            comment: defeaters.comment.as_ref(),
        });
        match block {
            Block::Objective(b) => Self {
                keyword: "objective",
                common,
                supporters: Some(List {
                    entries: &b.supporters,
                    comment: b.supporters_comment.as_ref(),
                }),
                defeaters,
                source: None,
                deadline,
                promote: b
                    .deadline
                    .as_ref()
                    .and_then(|d| d.promote.as_ref())
                    .map(|p| {
                        let ObjectivePromoteTarget::Structure = p.target.value;
                        ("structure", p.comment.as_ref())
                    }),
            },
            Block::Structure(b) => Self {
                keyword: "structure",
                common,
                supporters: Some(List {
                    entries: &b.supporters,
                    comment: b.supporters_comment.as_ref(),
                }),
                defeaters,
                source: None,
                deadline,
                promote: None,
            },
            Block::Bind(b) => Self {
                keyword: "bind",
                common,
                supporters: None,
                defeaters,
                source: Some((&b.source.value, b.source_comment.as_ref())),
                deadline,
                promote: None,
            },
            Block::Fiat(b) => Self {
                keyword: "fiat",
                common,
                supporters: None,
                defeaters,
                source: None,
                deadline,
                promote: b
                    .deadline
                    .as_ref()
                    .and_then(|d| d.promote.as_ref())
                    .map(|p| {
                        let target = match p.target.value {
                            FiatPromoteTarget::Structure => "structure",
                            FiatPromoteTarget::Bind => "bind",
                        };
                        (target, p.comment.as_ref())
                    }),
            },
        }
    }
}

/// Accumulates the formatted text line by line.
#[derive(Default)]
struct Printer {
    text: String,
}

impl Printer {
    fn line(&mut self, level: usize, content: &str) {
        for _ in 0..level {
            self.text.push_str(INDENT);
        }
        self.text.push_str(content);
        self.text.push('\n');
    }

    fn blank_line(&mut self) {
        self.text.push('\n');
    }

    /// Writes a comment on its own lines at `level`, one `//` line per text
    /// line; nothing when there is no comment.
    fn comment(&mut self, level: usize, comment: Option<&Comment>) {
        for line in comment.iter().flat_map(|comment| comment.lines()) {
            if line.value.is_empty() {
                self.line(level, "//");
            } else {
                self.line(level, &format!("// {}", line.value));
            }
        }
    }

    fn block<S: BuildHasher>(&mut self, body: &Body<'_>, values: &HashMap<String, String, S>) {
        let common = body.common;
        self.comment(0, common.comment.as_ref());
        let mut header = format!("{} {}", body.keyword, common.id.value);
        for tag in &common.tags {
            header.push_str(" #");
            header.push_str(&tag.value);
        }
        header.push_str(" {");
        self.line(0, &header);

        self.description(&common.description, values);
        if let Some(supporters) = &body.supporters {
            self.list("supporters", supporters);
        }
        if let Some((source, comment)) = body.source {
            self.comment(1, comment);
            let (key, reference) = match source {
                SourceRef::Test(reference) => ("test", reference),
                SourceRef::Veriq(reference) => ("veriq", reference),
            };
            self.line(1, &format!("{key}: \"{reference}\""));
        }
        if let Some(defeaters) = &body.defeaters {
            self.list("defeaters", defeaters);
        }
        if let Some(deadline) = body.deadline {
            self.comment(1, deadline.comment.as_ref());
            self.line(1, &format!("until: {}", deadline.until.value));
        }
        if let Some((target, comment)) = body.promote {
            self.comment(1, comment);
            self.line(1, &format!("promote: {target}"));
        }
        self.line(0, "}");
    }

    /// Writes a term, a figure or a table: its body, then `name:`, then
    /// `file:`.
    fn item<S: BuildHasher>(&mut self, item: &Item, values: &HashMap<String, String, S>) {
        self.comment(0, item.comment.as_ref());
        let mut header = format!("{} {}", item.kind.keyword(), item.id.value);
        for tag in &item.tags {
            header.push_str(" #");
            header.push_str(&tag.value);
        }
        header.push_str(" {");
        self.line(0, &header);

        self.description(&item.body, values);
        self.comment(1, item.name_comment.as_ref());
        self.line(1, &format!("name: \"{}\"", item.name.value));
        if let ItemKind::Figure(file) = &item.kind {
            self.comment(1, file.comment.as_ref());
            self.line(1, &format!("file: \"{}\"", file.path.value));
        }
        self.line(0, "}");
    }

    fn description<S: BuildHasher>(
        &mut self,
        description: &Description,
        values: &HashMap<String, String, S>,
    ) {
        let fence = "`".repeat(description.fence_length);
        // The info string follows the fence directly, except that one which
        // itself starts with a backtick would otherwise read as part of a
        // longer fence.
        let info = match description.info.as_deref() {
            Some(info) if info.starts_with('`') => format!(" {info}"),
            Some(info) => info.to_owned(),
            None => String::new(),
        };
        self.line(1, &format!("{fence}{info}"));
        self.text
            .push_str(&fence::content(description, INDENT, values));
        self.line(1, &fence);
    }

    fn list(&mut self, name: &str, property: &List<'_>) {
        self.comment(1, property.comment);
        if let [only] = property.entries
            && only.comment.is_none()
        {
            self.line(1, &format!("{name}: {}", only.id.value));
            return;
        }
        self.line(1, &format!("{name}:"));
        let last = property.entries.len().saturating_sub(1);
        for (index, entry) in property.entries.iter().enumerate() {
            self.comment(2, entry.comment.as_ref());
            let separator = if index == last { "" } else { "," };
            self.line(2, &format!("{}{separator}", entry.id.value));
        }
    }
}

/// Whether an `until:` can be written with the phase name `phase`: whether
/// the grammar of an argument reads it back as that name. The manifest
/// takes names it does not, such as one with a space.
#[must_use]
pub fn names_a_deadline(phase: &str) -> bool {
    let file_id = crate::source::SourceMap::new().add_file("phase.inka".into(), String::new());
    let block = format!("fiat x {{\n```\nx\n```\nuntil: {phase}\n}}\n");
    lex_and_parse(file_id, &block).is_ok_and(|parsed| {
        matches!(
            parsed.blocks.as_slice(),
            [only] if only.deadline().is_some_and(|deadline| deadline.until.value == phase)
        )
    })
}

/// A defeater a review writes into the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewDefeater<'a> {
    /// The id of the new block.
    pub id: &'a str,
    /// Its description, as it is typed: the content of the fence.
    pub description: &'a str,
    /// The phase of its `until:`, when it has one.
    pub until: Option<&'a str>,
}

/// Whether `after` is `before` with one defeater written into it, exactly
/// as [`with_defeater`] writes one: a `fiat` block that `before` does not
/// have, added to the `defeaters:` of one block of it, and nothing else
/// changed. This is the change a page may write to an argument file; it is
/// told from the two texts alone, and nothing about the argument is
/// decided by it.
///
/// Returns the id of the defeater added, as it is written in the file.
///
/// # Errors
///
/// Returns why `after` is not such a change.
pub fn adds_one_defeater<S: BuildHasher>(
    file_id: FileId,
    before: &str,
    after: &str,
    values: &HashMap<String, String, S>,
) -> Result<String, String> {
    let not_one = || "the change is not one defeater added to one block".to_owned();
    let old = lex_and_parse(file_id, before).map_err(|_| "the file does not parse".to_owned())?;
    let new = lex_and_parse(file_id, after).map_err(|_| "the change does not parse".to_owned())?;
    let had: std::collections::HashSet<&str> = old
        .blocks
        .iter()
        .map(|block| block.common().id.value.as_str())
        .collect();
    let mut added = new
        .blocks
        .iter()
        .filter(|block| !had.contains(block.common().id.value.as_str()));
    let (Some(Block::Fiat(defeater)), None) = (added.next(), added.next()) else {
        return Err(not_one());
    };
    let id = defeater.common.id.value.as_str();
    let lists = |block: &Block| {
        block
            .common()
            .defeaters
            .as_ref()
            .is_some_and(|defeaters| defeaters.entries.iter().any(|entry| entry.id.value == id))
    };
    let mut on = new
        .blocks
        .iter()
        .filter(|block| had.contains(block.common().id.value.as_str()) && lists(block));
    let (Some(on), None) = (on.next(), on.next()) else {
        return Err(not_one());
    };
    let until = defeater
        .deadline
        .as_ref()
        .map(|deadline| deadline.deadline.until.value.as_str());
    // The description as it was typed: the content of the fence without its
    // indent, its bytes kept as they are; the content exactly as written,
    // for a fence the formatter kept as it was because re-indenting it would
    // change the contract (a value of several lines interpolated); and, for
    // a fence whose text the formatter laid out differently, the
    // description as the core reads it. The change is the one written only
    // if one of them writes it exactly.
    let raw = &defeater.common.description.raw;
    let candidates = [
        dedented(raw),
        verbatim(raw),
        crate::normalize::description(raw),
    ];
    let writes_it = |description: &String| {
        let written = NewDefeater {
            id,
            description,
            until,
        };
        matches!(
            with_defeater(file_id, before, &on.common().id.value, &written, values),
            Ok(Some(expected)) if expected == after
        )
    };
    if candidates.iter().any(writes_it) {
        Ok(id.to_owned())
    } else {
        Err(not_one())
    }
}

/// The content of a fence, `raw`, without the indent its lines share: the
/// line ending of the last line, and the indent of the closing fence, are
/// the fence's own; everything else is kept as it is — no composition of
/// Unicode, no blank line taken away.
fn dedented(raw: &str) -> String {
    // Every line break the lexer takes for one — LF, CRLF, a lone CR — is
    // one here too.
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    let body = match unified.strip_suffix('\n') {
        Some(body) => body,
        None => unified
            .rsplit_once('\n')
            .filter(|(_, last)| last.trim().is_empty())
            .map_or(unified.as_str(), |(body, _)| body),
    };
    let lines: Vec<&str> = body.split('\n').collect();
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches(' ').len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                ""
            } else {
                &line[indent..]
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The content of a fence, `raw`, exactly as written but for the line
/// ending of its last line, which is the fence's own.
fn verbatim(raw: &str) -> String {
    raw.strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .or_else(|| raw.strip_suffix('\r'))
        .unwrap_or(raw)
        .to_owned()
}

/// `text` with `new` written as a `fiat` block directly after the block
/// named `on`, and its id added to that block's `defeaters:`; `None` when
/// `text` has no block of that name.
///
/// The text changes in two places, found by the spans of the parser and the
/// tokens of the lexer, and nowhere else: the `defeaters:` property of the
/// block, which is replaced by what the formatter prints for it — every
/// comment attached to it or to an entry once, above what it is attached to
/// — and the end of the block, after which the new block is written as the
/// formatter prints it. A file that was in the canonical layout still is;
/// one that was not is left as it was everywhere else. The line endings
/// are those the text is written with.
///
/// # Errors
///
/// Returns the errors of a `text` that does not parse, of a new block that
/// does not — an id that is no identifier, say — and of a result that would
/// not, which is then not handed back.
pub fn with_defeater<S: BuildHasher>(
    file_id: FileId,
    text: &str,
    on: &str,
    new: &NewDefeater<'_>,
    values: &HashMap<String, String, S>,
) -> Result<Option<String>, Vec<Error>> {
    let parsed = lex_and_parse(file_id, text)?;
    let Some(block) = parsed
        .blocks
        .iter()
        .find(|block| block.common().id.value == on)
    else {
        return Ok(None);
    };
    // The new block, laid out by the formatter from the plainest spelling
    // of it. The fence is longer than any run of backticks in the text.
    let longest = new
        .description
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    let until = new
        .until
        .map_or_else(String::new, |phase| format!("until: {phase}\n"));
    let written = format_source(
        file_id,
        &format!(
            "fiat {} {{\n{fence}\n{}\n{fence}\n{until}}}\n",
            new.id, new.description
        ),
        values,
    )?;

    // The two places the text changes, by where the parser and the lexer
    // found things: the `defeaters:` property of the block, and the end of
    // the block, after which the new one is written.
    let tokens = Lexer::new(file_id, text)
        .lex()
        .map_err(|error| vec![error])?;
    let line = Lines { text };
    let ending = line.ending();
    let (from, to, property) = defeaters_with(&line, &tokens, block, new.id);
    let end = line.end_of_block(&tokens, block.common().span.end);

    let mut out = String::with_capacity(text.len() + written.len() + 32);
    out.push_str(&text[..from]);
    out.push_str(&property.replace('\n', ending));
    out.push_str(&text[to..end]);
    // The new block, a blank line after the block it argues against and a
    // blank line before what follows it.
    out.push_str(ending);
    out.push_str(ending);
    out.push_str(
        written
            .trim_end_matches('\n')
            .replace('\n', ending)
            .as_str(),
    );
    out.push_str(ending);
    let rest = &text[end..];
    match Lines::after_ending(rest) {
        // The block ended its line: what follows is as it was.
        Some(following) => {
            if !following.is_empty() && Lines::after_ending(following).is_none() {
                out.push_str(ending);
            }
            out.push_str(following);
        }
        // Something follows on the line of the closing brace: it goes on a
        // line of its own, after a blank one.
        None if rest.trim().is_empty() => {}
        None => {
            out.push_str(ending);
            out.push_str(rest.trim_start_matches([' ', '\t']));
        }
    }

    if lex_and_parse(file_id, &out).is_err() {
        return Err(vec![Error::unanchored(
            "writing the defeater would produce text that does not parse, so the file is left \
             as written; this is a bug in inka",
        )]);
    }
    Ok(Some(out))
}

/// A source text as lines, by the line endings the lexer reads: `\n`,
/// `\r\n` and a lone `\r`.
struct Lines<'t> {
    text: &'t str,
}

impl Lines<'_> {
    /// The line ending the text is written with: the first it has.
    fn ending(&self) -> &'static str {
        match self.text.find(['\r', '\n']) {
            Some(at) if self.text[at..].starts_with("\r\n") => "\r\n",
            Some(at) if self.text[at..].starts_with('\r') => "\r",
            _ => "\n",
        }
    }

    /// Where the line that holds the byte `at` starts.
    fn start(&self, at: usize) -> usize {
        self.text[..at].rfind(['\r', '\n']).map_or(0, |end| end + 1)
    }

    /// Where the line that holds the byte `at` ends, its ending excluded.
    fn end(&self, at: usize) -> usize {
        self.text[at..]
            .find(['\r', '\n'])
            .map_or(self.text.len(), |end| at + end)
    }

    /// Whether only blanks precede the byte `at` on its line.
    fn blank_before(&self, at: usize) -> bool {
        self.text[self.start(at)..at].trim().is_empty()
    }

    /// Whether only blanks follow the byte `at` on its line.
    fn blank_after(&self, at: usize) -> bool {
        self.text[at..self.end(at)].trim().is_empty()
    }

    /// `rest` without the blanks and the one line ending it starts with;
    /// `None` when something else comes before a line ending.
    fn after_ending(rest: &str) -> Option<&str> {
        let rest = rest.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            return Some(rest);
        }
        ["\r\n", "\n", "\r"]
            .into_iter()
            .find_map(|ending| rest.strip_prefix(ending))
    }

    /// Where a block whose closing brace ends at `brace` is over: after the
    /// brace, and after the comment that trails it on its line, which is the
    /// block's.
    fn end_of_block(&self, tokens: &[Token], brace: usize) -> usize {
        tokens
            .iter()
            .find(|token| {
                matches!(token.value, TokenKind::Comment { trailing: true, .. })
                    && token.span.start >= brace
                    && self.text[brace..token.span.start].trim().is_empty()
                    && !self.text[brace..token.span.start].contains(['\r', '\n'])
            })
            .map_or(brace, |comment| comment.span.end)
    }
}

/// The edit that adds `id` to the `defeaters:` of `block`: the bytes it
/// replaces, from and to, and what it puts there, in the printer's lines.
///
/// A property the block has is replaced whole — its name, its entries, and
/// every comment attached to it or to an entry, wherever in the text they
/// stand — by what the formatter prints for it with the id last: each
/// comment once, above what it is attached to. A property it has not is
/// written where the layout has it: before the deadline and its comments,
/// or last in the block, above the comments that close it.
fn defeaters_with(
    line: &Lines<'_>,
    tokens: &[Token],
    block: &Block,
    id: &str,
) -> (usize, usize, String) {
    let common = block.common();
    let within =
        |token: &&Token| token.span.start >= common.span.start && token.span.end <= common.span.end;
    // The whole of a comment a line of the tree was read from: the lexer's
    // token, from its `//`.
    let comment_at = |span: Span| {
        tokens
            .iter()
            .find(|token| {
                matches!(token.value, TokenKind::Comment { .. })
                    && token.span.start <= span.start
                    && span.start <= token.span.end
            })
            .map_or(span, |token| token.span)
    };
    let comments = |comment: Option<&Comment>| -> Vec<Span> {
        comment
            .into_iter()
            .flat_map(Comment::lines)
            .map(|text| comment_at(text.span))
            .collect()
    };

    if let Some(defeaters) = &common.defeaters {
        let mut parts = vec![defeaters.keyword];
        parts.extend(comments(defeaters.comment.as_ref()));
        for entry in &defeaters.entries {
            parts.push(entry.id.span);
            parts.extend(comments(entry.comment.as_ref()));
        }
        // The comma that closes the last entry, when it has one.
        let last = defeaters
            .entries
            .last()
            .map_or(defeaters.keyword.end, |entry| entry.id.span.end);
        let next = tokens
            .iter()
            .filter(within)
            .filter(|token| !matches!(token.value, TokenKind::Comment { .. }))
            .find(|token| token.span.start >= last);
        if let Some(comma) = next.filter(|token| token.value == TokenKind::Comma) {
            parts.push(comma.span);
        }
        let first = parts.iter().map(|part| part.start).min().unwrap_or(last);
        let to = parts.iter().map(|part| part.end).max().unwrap_or(last);

        let mut entries = defeaters.entries.clone();
        entries.push(ListEntry {
            id: Spanned {
                span: defeaters.keyword,
                value: id.to_owned(),
            },
            comment: None,
        });
        let mut printer = Printer::default();
        printer.list(
            "defeaters",
            &List {
                entries: &entries,
                comment: defeaters.comment.as_ref(),
            },
        );
        let mut lines = printer.text.trim_end_matches('\n').to_owned();
        // What shares the first or the last line of the property with it
        // keeps a line of its own.
        let from = if line.blank_before(first) {
            line.start(first)
        } else {
            lines.insert(0, '\n');
            first
        };
        if !line.blank_after(to) {
            lines.push('\n');
        }
        return (from, to, lines);
    }

    defeaters_added(line, tokens, block, id, &comments)
}

/// The edit that gives `block` a `defeaters:` it has not, with `id` as its
/// one entry: before the deadline and the comments attached to it, or last
/// in the block, above the own-line comments that close it.
fn defeaters_added(
    line: &Lines<'_>,
    tokens: &[Token],
    block: &Block,
    id: &str,
    comments: &dyn Fn(Option<&Comment>) -> Vec<Span>,
) -> (usize, usize, String) {
    let common = block.common();
    let within =
        |token: &&Token| token.span.start >= common.span.start && token.span.end <= common.span.end;
    let written = format!("{INDENT}defeaters: {id}\n");
    // Before the deadline: its name, or the first comment attached to it.
    let before_deadline = block.deadline().map(|deadline| {
        let name = tokens
            .iter()
            .filter(within)
            .filter(|token| token.span.start < deadline.until.span.start)
            .rfind(|token| token.value == TokenKind::Ident("until".to_owned()))
            .map_or(deadline.until.span.start, |token| token.span.start);
        comments(deadline.comment.as_ref())
            .into_iter()
            .map(|comment| comment.start)
            .chain([name])
            .min()
            .unwrap_or(name)
    });
    // Or last in the block: before the closing brace, and before the
    // own-line comments that stand directly above it, which are the
    // block's and stay where a comment of the block is read.
    let before = before_deadline.unwrap_or_else(|| {
        let inside: Vec<&Token> = tokens.iter().filter(within).collect();
        let mut at = common.span.end - 1;
        for token in inside.iter().rev().skip(1) {
            match token.value {
                TokenKind::Comment {
                    trailing: false, ..
                } => at = token.span.start,
                _ => break,
            }
        }
        at
    });
    if line.blank_before(before) {
        let at = line.start(before);
        (at, at, written)
    } else {
        (before, before, format!("\n{written}"))
    }
}

#[cfg(test)]
mod tests;

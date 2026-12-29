//! Completion: what may be typed at the cursor, from the text around it.
//!
//! Completion runs while the text is being written, which is exactly when it
//! does not parse — a `supporters:` list ending in a comma, a block without its
//! required properties yet. So unlike every other request this one never
//! loads the project. The context comes from lexing the text *before* the
//! cursor, which is well-formed far more often than the whole file; the
//! candidates come from reading each input on its own (manifest, values,
//! every argument file's tokens), so one broken file costs only its own
//! candidates.
//!
//! What is offered, by position:
//!
//! - between blocks: the mode keywords, and `term`, `figure` and `table`,
//!   which open an item there;
//! - where a property may start: the properties the block's mode allows and
//!   it does not have yet, and inside an item `name` and, for a figure,
//!   `file`;
//! - after `supporters:` or `defeaters:`, or a `,` in such a list: the ids of
//!   other blocks, minus the objective and the ones the block already lists;
//! - after `until:`: the phases of `phases.order`;
//! - after `promote:`: the modes the block may promote to;
//! - inside a description or the body of an item, after `{$`: the value
//!   keys; after `{@`: the items of the project, each as a reference from
//!   this file writes its id.
//!
//! Anything else — a new block id, a tag, a `test:` string, a comment, plain
//! description text — answers nothing, so the editor's own word suggestions
//! stay out of the way of free text only.
//!
//! In a policy file (`*.inkapolicy`) the slot is read by
//! `inka_core::policy::complete`: the roles the file declares inside `role(`
//! and after `accept policy role`, its phases in order inside `fresh(`, after
//! `when phase <op>` and after `current`, and after `#` the tags of the
//! argument and of the policy.

use std::path::Path;

use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, MarkupContent,
    MarkupKind, Range, TextEdit,
};

use inka_core::lexer::{Lexer, Token, TokenKind};
use inka_core::manifest::{Manifest, parse_manifest, require_running_version};
use inka_core::normalize;
use inka_core::policy::{self, complete as policy_complete, complete::Slot};
use inka_core::project::{argument_files, namespace_of};
use inka_core::source::{FileId, SourceFile, SourceMap};
use inka_core::storage::ReadText;
use inka_core::values::load_values;

use crate::position;

/// The characters that open a completion by themselves: the colon ending a
/// property name, the comma between list entries, the `$` of `{$` and the
/// `@` of `{@`; in a policy file also the `(` of `role(` and `fresh(`, and
/// the `#` of a tag.
pub const TRIGGER_CHARACTERS: [&str; 6] = [":", ",", "$", "@", "(", "#"];

/// The lexer's message for a fence the text has not closed — before the
/// cursor, the sign that the cursor sits inside a description.
const UNCLOSED_FENCE: &str = "unclosed fenced description";

/// The completions for `offset` in the document at `path`, whose current
/// text is `text`, in the project rooted at `root`. Each one replaces the
/// part of the word already typed before the cursor.
pub fn complete(
    root: &Path,
    path: &Path,
    text: &str,
    offset: usize,
    reader: &dyn ReadText,
) -> Vec<CompletionItem> {
    let Some(prefix) = text.get(..offset) else {
        return Vec::new();
    };
    if path.extension().is_some_and(|ext| ext == "inkapolicy") {
        return complete_policy(root, path, text, prefix, reader);
    }
    let Some((context, start)) = context(prefix) else {
        return Vec::new();
    };

    let mut map = SourceMap::new();
    let file_id = map.add_file(path.to_path_buf(), text.to_owned());
    let file = map.file(file_id).expect("the file was just added");
    // A reference that is being edited has the rest of its id, and its
    // brace, after the cursor: the completion takes the place of all of the
    // id and leaves the brace.
    let rest = match context {
        Context::Reference => rest_of_reference(&text[offset..]),
        _ => 0,
    };
    let range = Range::new(
        position::position(file, start),
        position::position(file, offset + rest),
    );

    let candidates = match context {
        Context::Keyword => keywords(),
        Context::Property { mode, present } => property_names(properties(mode), &present),
        Context::ItemProperty { word, present } => property_names(item_properties(word), &present),
        Context::Entry { own, listed } => entries(
            &inventory(root, path, file, offset, reader),
            own.as_deref(),
            &listed,
        ),
        Context::Phase => phases(root, reader),
        Context::Promote(mode) => promote_targets(mode)
            .iter()
            .map(|target| Candidate::new(target, CompletionItemKind::KEYWORD))
            .collect(),
        // Close the reference unless the editor already did (VS Code pairs
        // `{` with `}` as it is typed).
        Context::Value => value_keys(root, reader, !text[offset..].starts_with('}')),
        Context::Reference => references(
            root,
            path,
            &items(root, path, file, offset, reader),
            offset,
            &text[start..offset],
            !text[offset + rest..].starts_with('}'),
        ),
    };
    candidates
        .into_iter()
        .map(|candidate| candidate.into_item(range))
        .collect()
}

/// The completions in a policy file: the roles and phases it declares, and
/// the tags of the argument and of the policy, where a name of that kind is
/// written (`inka_core::policy::complete`).
fn complete_policy(
    root: &Path,
    path: &Path,
    text: &str,
    prefix: &str,
    reader: &dyn ReadText,
) -> Vec<CompletionItem> {
    let Some((slot, start)) = policy_complete::slot(prefix) else {
        return Vec::new();
    };
    let mut map = SourceMap::new();
    let file_id = map.add_file(path.to_path_buf(), text.to_owned());
    let file = map.file(file_id).expect("the file was just added");
    let range = Range::new(
        position::position(file, start),
        position::position(file, prefix.len()),
    );
    let names = policy_complete::names(&policy::parse(file_id, text).policy);
    let candidates: Vec<Candidate> = match slot {
        Slot::Role => names
            .roles
            .iter()
            .map(|role| Candidate {
                detail: Some("role".to_owned()),
                ..Candidate::new(role, CompletionItemKind::CLASS)
            })
            .collect(),
        Slot::Phase => names
            .phases
            .iter()
            .enumerate()
            .map(|(index, phase)| Candidate {
                detail: Some("phase".to_owned()),
                sort: Some(format!("{index:04}")),
                ..Candidate::new(phase, CompletionItemKind::ENUM_MEMBER)
            })
            .collect(),
        Slot::Tag => {
            let mut tags = argument_tags(root, reader);
            tags.extend(names.tags);
            tags.sort();
            tags.dedup();
            tags.iter()
                .map(|tag| Candidate {
                    detail: Some("tag".to_owned()),
                    ..Candidate::new(tag, CompletionItemKind::CONSTANT)
                })
                .collect()
        }
    };
    candidates
        .into_iter()
        .map(|candidate| candidate.into_item(range))
        .collect()
}

/// The tags written in the argument files of the project at `root`. A file
/// that cannot be read or lexed adds none.
fn argument_tags(root: &Path, reader: &dyn ReadText) -> Vec<String> {
    let Ok(paths) = argument_files(&root.join("argument"), reader) else {
        return Vec::new();
    };
    let mut tags = Vec::new();
    for path in paths {
        let Ok(text) = reader.read_text(&path) else {
            continue;
        };
        let Ok(tokens) = Lexer::new(scratch_file(), &text).lex() else {
            continue;
        };
        tags.extend(tokens.into_iter().filter_map(|token| match token.value {
            TokenKind::Tag(tag) => Some(tag),
            _ => None,
        }));
    }
    tags
}

/// With the cursor inside a `{@id}`, the length of what is left of the id
/// in `after`, the text from the cursor on: the id characters up to the `}`
/// that closes the reference. Zero when no brace follows them, since the
/// words after an unfinished `{@` are the text of the description, which a
/// completion leaves alone.
fn rest_of_reference(after: &str) -> usize {
    let rest = after
        .bytes()
        .take_while(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':'))
        .count();
    if after[rest..].starts_with('}') {
        rest
    } else {
        0
    }
}

/// One completion before it is placed in the text.
struct Candidate {
    label: String,
    kind: CompletionItemKind,
    detail: Option<String>,
    documentation: Option<String>,
    /// The order key, when the label's own order is not the one to show.
    sort: Option<String>,
    /// What is inserted, when it is not the label.
    insert: Option<String>,
    /// What the editor holds the typed text against, when it is not the
    /// label.
    filter: Option<String>,
}

impl Candidate {
    fn new(label: &str, kind: CompletionItemKind) -> Self {
        Self {
            label: label.to_owned(),
            kind,
            detail: None,
            documentation: None,
            sort: None,
            insert: None,
            filter: None,
        }
    }

    fn into_item(self, range: Range) -> CompletionItem {
        CompletionItem {
            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                range,
                new_text: self.insert.unwrap_or_else(|| self.label.clone()),
            })),
            label: self.label,
            kind: Some(self.kind),
            detail: self.detail,
            documentation: self.documentation.map(|value| {
                Documentation::MarkupContent(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value,
                })
            }),
            sort_text: self.sort,
            filter_text: self.filter,
            ..CompletionItem::default()
        }
    }
}

/// The words a block opens with: the four modes of a node, and after them
/// the three kinds of item.
fn keywords() -> Vec<Candidate> {
    let modes = ["objective", "structure", "bind", "fiat"]
        .into_iter()
        .map(|keyword| Candidate::new(keyword, CompletionItemKind::KEYWORD));
    let items = ["term", "figure", "table"]
        .into_iter()
        .map(|keyword| Candidate {
            // `~` sorts after every letter a mode starts with.
            sort: Some(format!("~{keyword}")),
            ..Candidate::new(keyword, CompletionItemKind::KEYWORD)
        });
    modes.chain(items).collect()
}

/// Those of `properties` that `present` does not rule out, each inserted
/// with its colon.
fn property_names(properties: &[Property], present: &[String]) -> Vec<Candidate> {
    properties
        .iter()
        .enumerate()
        .filter(|(_, property)| {
            !property
                .excluded_by
                .iter()
                .any(|excluded| present.iter().any(|name| name == excluded))
        })
        .map(|(index, property)| Candidate {
            detail: Some(property.detail.to_owned()),
            sort: Some(format!("{index:02}")),
            insert: Some(format!("{}: ", property.name)),
            ..Candidate::new(property.name, CompletionItemKind::PROPERTY)
        })
        .collect()
}

/// The declared blocks an entry of a list of `own` may still name: not the
/// objective (the root has no parent), not `own` itself, not one `listed`.
fn entries(declared: &[Declared], own: Option<&str>, listed: &[String]) -> Vec<Candidate> {
    declared
        .iter()
        .filter(|block| block.mode != Mode::Objective)
        .filter(|block| own != Some(block.id.as_str()))
        .filter(|block| !listed.contains(&block.id))
        .map(|block| Candidate {
            detail: Some(block.mode.keyword().to_owned()),
            documentation: block.description.clone(),
            ..Candidate::new(&block.id, CompletionItemKind::REFERENCE)
        })
        .collect()
}

/// The phases of the policy, in their order, the current one marked.
fn phases(root: &Path, reader: &dyn ReadText) -> Vec<Candidate> {
    let Some(manifest) = manifest(root, reader) else {
        return Vec::new();
    };
    // The phases are those of the policy, which the manifest does not
    // read: a project without a policy has none.
    let Some(section) = &manifest.policy else {
        return Vec::new();
    };
    let Ok(text) = reader.read_text(&root.join(&section.file)) else {
        return Vec::new();
    };
    let Ok(phases) = policy::phases(&policy::parse(scratch_file(), &text).policy) else {
        return Vec::new();
    };
    let current = &phases.current;
    phases
        .order
        .iter()
        .enumerate()
        .map(|(index, phase)| Candidate {
            detail: Some(if phase == current {
                "phase (current)".to_owned()
            } else {
                "phase".to_owned()
            }),
            sort: Some(format!("{index:04}")),
            ..Candidate::new(phase, CompletionItemKind::ENUM_MEMBER)
        })
        .collect()
}

/// The keys of the project's values, each showing its value; `close` adds
/// the `}` that ends the reference.
fn value_keys(root: &Path, reader: &dyn ReadText, close: bool) -> Vec<Candidate> {
    let Some(manifest) = manifest(root, reader) else {
        return Vec::new();
    };
    let Ok(values) = load_values(root, &manifest.values.files, reader) else {
        return Vec::new();
    };
    let mut values: Vec<(String, String)> = values.into_iter().collect();
    values.sort();
    values
        .into_iter()
        .map(|(key, value)| Candidate {
            detail: Some(value),
            insert: Some(if close {
                format!("{key}}}")
            } else {
                key.clone()
            }),
            ..Candidate::new(&key, CompletionItemKind::VARIABLE)
        })
        .collect()
}

/// The items a `{@` may be completed with, each as a reference from the
/// file at `path` writes its id: the last segment for an item of the same
/// namespace, `::id` for one at the root from inside a namespace, and the
/// full id otherwise. The item whose body holds the cursor is left out,
/// since a reference to itself is a cycle; `close` adds the `}` that ends
/// the reference.
///
/// `typed` is the id as far as it is written before the cursor, which the
/// completion replaces. The editor holds it against each candidate, so a
/// candidate is filtered by its id in the spelling being typed — from the
/// root after a leading `::`, the full id once a `::` is written, the
/// offered form otherwise — and `aocs::b` typed in `aocs` still finds
/// `budget`. What is inserted is the offered form either way.
fn references(
    root: &Path,
    path: &Path,
    declared: &[DeclaredItem],
    offset: usize,
    typed: &str,
    close: bool,
) -> Vec<Candidate> {
    let here = namespace_of(&root.join("argument"), path);
    declared
        .iter()
        .filter(|item| {
            !item
                .within
                .is_some_and(|(start, end)| start <= offset && offset <= end)
        })
        .map(|item| {
            let (namespace, last) = item.id.rsplit_once("::").unwrap_or(("", item.id.as_str()));
            let same = namespace == here;
            let written = if same {
                last.to_owned()
            } else if namespace.is_empty() {
                format!("::{}", item.id)
            } else {
                item.id.clone()
            };
            Candidate {
                detail: Some(match &item.name {
                    Some(name) => format!("{} \"{name}\"", item.word.keyword()),
                    None => item.word.keyword().to_owned(),
                }),
                documentation: item.body.clone(),
                // The items of the namespace the cursor is in come first.
                sort: Some(format!("{}{written}", u8::from(!same))),
                insert: Some(if close {
                    format!("{written}}}")
                } else {
                    written.clone()
                }),
                filter: if typed.starts_with("::") {
                    Some(format!("::{}", item.id))
                } else if typed.contains(':') {
                    Some(item.id.clone())
                } else {
                    None
                },
                ..Candidate::new(&written, CompletionItemKind::REFERENCE)
            }
        })
        .collect()
}

/// What the cursor position takes.
#[derive(Debug, PartialEq, Eq)]
enum Context {
    /// A word opening a new block: a mode keyword, or the kind of an item.
    Keyword,
    /// A property name in a block of `mode` that already has `present`.
    Property { mode: Mode, present: Vec<String> },
    /// A property name in an item opened by `word` that already has
    /// `present`.
    ItemProperty {
        word: ItemWord,
        present: Vec<String>,
    },
    /// An entry of a `supporters:` or `defeaters:` list of the block `own`
    /// (when its id was written), which already lists `listed` in either.
    Entry {
        own: Option<String>,
        listed: Vec<String>,
    },
    /// The phase after `until:`.
    Phase,
    /// The target after `promote:` in a block of the given mode.
    Promote(Mode),
    /// A value key after `{$` in a description or in the body of an item.
    Value,
    /// The id of an item after `{@` in a description or in the body of an
    /// item.
    Reference,
}

/// The word an item opens with. It is an identifier to the lexer, and opens
/// an item only where a block begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemWord {
    Term,
    Figure,
    Table,
}

impl ItemWord {
    fn of(kind: &TokenKind) -> Option<Self> {
        let TokenKind::Ident(name) = kind else {
            return None;
        };
        match name.as_str() {
            "term" => Some(Self::Term),
            "figure" => Some(Self::Figure),
            "table" => Some(Self::Table),
            _ => None,
        }
    }

    fn keyword(self) -> &'static str {
        match self {
            Self::Term => "term",
            Self::Figure => "figure",
            Self::Table => "table",
        }
    }
}

/// What a block's opening word makes of it: a node in one of the four
/// modes, or an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    Node(Mode),
    Item(ItemWord),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Objective,
    Structure,
    Bind,
    Fiat,
}

impl Mode {
    fn of(kind: &TokenKind) -> Option<Self> {
        match kind {
            TokenKind::Objective => Some(Self::Objective),
            TokenKind::Structure => Some(Self::Structure),
            TokenKind::Bind => Some(Self::Bind),
            TokenKind::Fiat => Some(Self::Fiat),
            _ => None,
        }
    }

    fn keyword(self) -> &'static str {
        match self {
            Self::Objective => "objective",
            Self::Structure => "structure",
            Self::Bind => "bind",
            Self::Fiat => "fiat",
        }
    }
}

/// One property a mode allows, and the present properties that rule it out:
/// itself, and for `test:`/`veriq:` the other one too (a bind takes exactly
/// one).
struct Property {
    name: &'static str,
    detail: &'static str,
    excluded_by: &'static [&'static str],
}

const SUPPORTERS: Property = Property {
    name: "supporters",
    detail: "the nodes this one is discharged by",
    excluded_by: &["supporters"],
};
const DEFEATERS: Property = Property {
    name: "defeaters",
    detail: "the nodes that argue against this one",
    excluded_by: &["defeaters"],
};
const UNTIL: Property = Property {
    name: "until",
    detail: "the phase this node expires at",
    excluded_by: &["until"],
};
const PROMOTE: Property = Property {
    name: "promote",
    detail: "the mode this node is to become at its deadline (with until:)",
    excluded_by: &["promote"],
};
const TEST: Property = Property {
    name: "test",
    detail: "the test this bind is discharged by",
    excluded_by: &["test", "veriq"],
};
const VERIQ: Property = Property {
    name: "veriq",
    detail: "the veriq verification this bind is discharged by",
    excluded_by: &["test", "veriq"],
};

const NAME: Property = Property {
    name: "name",
    detail: "the display name a {@id} expands to",
    excluded_by: &["name"],
};
const FILE: Property = Property {
    name: "file",
    detail: "the image file of this figure, from the project root",
    excluded_by: &["file"],
};

/// The properties of an item, in the order they are offered, which is the
/// order the formatter writes them in: `name` on all three kinds, `file` on
/// a figure alone.
fn item_properties(word: ItemWord) -> &'static [Property] {
    match word {
        ItemWord::Figure => &[NAME, FILE],
        ItemWord::Term | ItemWord::Table => &[NAME],
    }
}

/// The properties of a mode, in the order they are offered, which is the
/// order the formatter writes them in. `DEFEATERS` is on every mode.
fn properties(mode: Mode) -> &'static [Property] {
    match mode {
        Mode::Objective => &[SUPPORTERS, DEFEATERS, UNTIL, PROMOTE],
        Mode::Structure => &[SUPPORTERS, DEFEATERS, UNTIL],
        Mode::Bind => &[TEST, VERIQ, DEFEATERS, UNTIL],
        Mode::Fiat => &[DEFEATERS, UNTIL, PROMOTE],
    }
}

/// The modes `promote:` may name in a block of `mode`.
fn promote_targets(mode: Mode) -> &'static [&'static str] {
    match mode {
        Mode::Objective => &["structure"],
        Mode::Fiat => &["structure", "bind"],
        Mode::Structure | Mode::Bind => &[],
    }
}

/// The context of the end of `prefix` (the text before the cursor), and the
/// offset where the word being typed starts — what a completion replaces.
fn context(prefix: &str) -> Option<(Context, usize)> {
    let start = prefix.len()
        - prefix
            .bytes()
            .rev()
            .take_while(|&byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            .count();

    let tokens = match Lexer::new(scratch_file(), prefix).lex() {
        Ok(tokens) => tokens,
        Err(error) if error.message == UNCLOSED_FENCE => {
            return value_reference(prefix)
                .map(|start| (Context::Value, start))
                .or_else(|| item_reference(prefix).map(|start| (Context::Reference, start)));
        }
        Err(_) => return None,
    };

    let mut tokens = tokens.as_slice();
    if let [rest @ .., last] = tokens
        && last.span.end == prefix.len()
    {
        let word = last.span.start == start
            && (matches!(last.value, TokenKind::Ident(_)) || Mode::of(&last.value).is_some());
        // A description's token runs through the newline after its closing
        // fence, so a cursor at the start of the next line touches it.
        let opens = matches!(
            last.value,
            TokenKind::Colon
                | TokenKind::Comma
                | TokenKind::LeftBrace
                | TokenKind::FenceBlock { .. }
        );
        if word {
            tokens = rest;
        } else if !opens {
            // The cursor touches a token that takes no completion: a tag, a
            // string, a comment, a brace, `::`.
            return None;
        }
    }
    walk(tokens).map(|context| (context, start))
}

/// After `{$` and an unfinished value path on the cursor's line, the offset
/// where the path starts.
///
/// The whole dotted path is the word being typed, so `{$instrument.d`
/// replaces from `instrument` and filters against keys like
/// `instrument.diameter_cm`.
fn value_reference(prefix: &str) -> Option<usize> {
    let line = &prefix[prefix.rfind('\n').map_or(0, |newline| newline + 1)..];
    let at = line.rfind("{$")?;
    let path = &line[at + 2..];
    let valid = path.split('.').enumerate().all(|(index, segment)| {
        segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && match segment.bytes().next() {
                Some(first) => first.is_ascii_alphabetic() || first == b'_',
                // Only the segment being typed may still be empty.
                None => index == path.split('.').count() - 1,
            }
    });
    valid.then_some(prefix.len() - path.len())
}

/// After `{@` and an unfinished id on the cursor's line, the offset where
/// the id starts.
///
/// The whole id is the word being typed, namespaces and all, so `{@aocs::r`
/// replaces from `aocs` and filters against ids like `aocs::rw`. A `:` still
/// waiting for its second one is part of it.
fn item_reference(prefix: &str) -> Option<usize> {
    let line = &prefix[prefix.rfind('\n').map_or(0, |newline| newline + 1)..];
    let at = line.rfind("{@")?;
    let written = &line[at + 2..];
    let id = match written.strip_suffix("::") {
        Some(_) => written,
        None => written.strip_suffix(':').unwrap_or(written),
    };
    let count = id.split("::").count();
    let valid = id.split("::").enumerate().all(|(index, segment)| {
        segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && match segment.bytes().next() {
                Some(first) => first.is_ascii_alphabetic() || first == b'_',
                // A leading `::` names the root, and only the segment being
                // typed may still be empty beside it.
                None => index == 0 || index == count - 1,
            }
    });
    valid.then_some(prefix.len() - written.len())
}

/// Where the token stream leaves the cursor.
fn walk(tokens: &[Token]) -> Option<Context> {
    /// Where the walk is.
    enum State {
        /// Between blocks; `clean` is false after a token no block starts
        /// with.
        Between { clean: bool },
        /// Between blocks, after `term`, `figure` or `table`: the header of
        /// an item once an id follows.
        Word(ItemWord),
        /// In a block header, after the opening word (and the id, if any).
        Header { head: Head, id: Option<String> },
        /// Inside a block's braces.
        Body(Body),
    }

    /// What a token between blocks opens.
    fn between(kind: &TokenKind) -> State {
        match (Mode::of(kind), ItemWord::of(kind)) {
            (Some(mode), _) => State::Header {
                head: Head::Node(mode),
                id: None,
            },
            (None, Some(word)) => State::Word(word),
            (None, None) => State::Between {
                clean: matches!(kind, TokenKind::RightBrace),
            },
        }
    }

    let mut state = State::Between { clean: true };
    for token in tokens {
        let kind = &token.value;
        if matches!(kind, TokenKind::Comment { .. }) {
            continue;
        }
        state = match state {
            State::Between { .. } => between(kind),
            State::Word(word) => match kind {
                TokenKind::Ident(name) => State::Header {
                    head: Head::Item(word),
                    id: Some(name.clone()),
                },
                _ => between(kind),
            },
            State::Header { head, id } => match kind {
                TokenKind::LeftBrace => State::Body(Body::new(head, id)),
                TokenKind::Ident(name) if id.is_none() => State::Header {
                    head,
                    id: Some(name.clone()),
                },
                _ => State::Header { head, id },
            },
            State::Body(_) if matches!(kind, TokenKind::RightBrace) => {
                State::Between { clean: true }
            }
            State::Body(mut body) => {
                body.step(kind);
                State::Body(body)
            }
        };
    }

    match state {
        State::Between { clean: true } => Some(Context::Keyword),
        State::Between { clean: false } | State::Word(_) | State::Header { .. } => None,
        State::Body(body) => body.context(),
    }
}

/// The walk inside the braces of one block or item.
struct Body {
    head: Head,
    id: Option<String>,
    /// The properties written so far.
    present: Vec<String>,
    /// The entries written so far, under `supporters:` and `defeaters:`
    /// alike: a block names another in one of its lists at most.
    listed: Vec<String>,
    /// The property whose value is being read.
    property: Option<String>,
    last: Last,
}

/// The last token seen inside a block, in the terms that decide what may
/// follow it.
#[derive(Clone, PartialEq, Eq)]
enum Last {
    /// `{`, a description, or a finished property value: a property may
    /// start.
    Boundary,
    /// An identifier where a property name goes.
    Name(String),
    /// The colon after a property name.
    Colon(String),
    /// A comma in a `supporters:` or `defeaters:` list.
    Comma,
    /// A value of the current property.
    Value,
    /// Something this walk does not follow.
    Other,
}

impl Body {
    fn new(head: Head, id: Option<String>) -> Self {
        Self {
            head,
            id,
            present: Vec::new(),
            listed: Vec::new(),
            property: None,
            last: Last::Boundary,
        }
    }

    /// Whether the property being read is a list of block ids. An item has
    /// none.
    fn in_list(&self) -> bool {
        matches!(self.head, Head::Node(_)) && self.property.as_deref().is_some_and(is_list)
    }

    /// Takes one token other than the closing brace.
    fn step(&mut self, kind: &TokenKind) {
        let after_colon = matches!(self.last, Last::Colon(_));
        self.last = match kind {
            TokenKind::FenceBlock { .. } => {
                self.property = None;
                Last::Boundary
            }
            TokenKind::Ident(name) => match self.last {
                Last::Colon(_) | Last::Comma => {
                    if self.in_list() {
                        self.listed.push(name.clone());
                    }
                    Last::Value
                }
                Last::Boundary | Last::Value => Last::Name(name.clone()),
                _ => Last::Other,
            },
            TokenKind::Colon => match std::mem::replace(&mut self.last, Last::Other) {
                Last::Name(name) => {
                    self.present.push(name.clone());
                    self.property = Some(name.clone());
                    Last::Colon(name)
                }
                _ => Last::Other,
            },
            TokenKind::Comma if self.last == Last::Value && self.in_list() => Last::Comma,
            // `promote:` takes a mode, which lexes as its keyword.
            TokenKind::StringLiteral(_) if after_colon => Last::Value,
            _ if after_colon && Mode::of(kind).is_some() => Last::Value,
            _ => Last::Other,
        };
    }

    fn context(self) -> Option<Context> {
        let mode = match self.head {
            Head::Node(mode) => mode,
            // An item takes its two properties, and each takes a string.
            Head::Item(word) => {
                return matches!(self.last, Last::Boundary | Last::Value).then_some(
                    Context::ItemProperty {
                        word,
                        present: self.present,
                    },
                );
            }
        };
        match self.last {
            // A finished list entry may be followed by a property
            // just as well as by the comma the user has not typed.
            Last::Boundary | Last::Value => Some(Context::Property {
                mode,
                present: self.present,
            }),
            Last::Comma => Some(Context::Entry {
                own: self.id,
                listed: self.listed,
            }),
            Last::Colon(property) => match property.as_str() {
                name if is_list(name) => Some(Context::Entry {
                    own: self.id,
                    listed: self.listed,
                }),
                "until" => Some(Context::Phase),
                "promote" => Some(Context::Promote(mode)),
                _ => None,
            },
            Last::Name(_) | Last::Other => None,
        }
    }
}

/// Whether a property takes a list of block ids: `supporters:`, under either
/// of its names, and `defeaters:`.
fn is_list(property: &str) -> bool {
    matches!(property, "supporters" | "defeaters")
}

/// A block an argument file declares, as far as its tokens tell.
struct Declared {
    mode: Mode,
    id: String,
    /// The block's description, normalized, when it has one.
    description: Option<String>,
}

/// Every block declared under `argument/`. Read from tokens, not parsed: a
/// block still missing a required property is a perfectly good entry to
/// offer. The open document is `file` (its current text); when the whole of
/// it does not lex, the part before the cursor still does more often than
/// not.
fn inventory(
    root: &Path,
    path: &Path,
    file: &SourceFile,
    offset: usize,
    reader: &dyn ReadText,
) -> Vec<Declared> {
    let Ok(entries) = std::fs::read_dir(root.join("argument")) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|candidate| candidate.extension().is_some_and(|ext| ext == "inka"))
        .collect();
    if !paths.iter().any(|candidate| candidate == path) {
        paths.push(path.to_path_buf());
    }
    paths.sort();

    let mut declared = Vec::new();
    for candidate in paths {
        let tokens = if candidate == path {
            Lexer::new(scratch_file(), &file.text)
                .lex()
                .or_else(|_| Lexer::new(scratch_file(), &file.text[..offset]).lex())
        } else {
            match reader.read_text(&candidate) {
                Ok(text) => Lexer::new(scratch_file(), &text).lex(),
                Err(_) => continue,
            }
        };
        if let Ok(tokens) = tokens {
            declarations(&tokens, &mut declared);
        }
    }
    declared
}

/// The blocks a token stream declares: a mode keyword between blocks and the
/// identifier after it, with the first description inside its braces.
fn declarations(tokens: &[Token], into: &mut Vec<Declared>) {
    let mut depth = 0usize;
    let mut pending: Option<Mode> = None;
    // The block whose braces the walk is in, when its header named an id.
    let mut current: Option<usize> = None;
    for token in tokens {
        match &token.value {
            TokenKind::LeftBrace => depth += 1,
            TokenKind::RightBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    current = None;
                }
            }
            TokenKind::Ident(id) if depth == 0 => {
                if let Some(mode) = pending.take() {
                    current = Some(into.len());
                    into.push(Declared {
                        mode,
                        id: id.clone(),
                        description: None,
                    });
                }
                continue;
            }
            TokenKind::FenceBlock { raw, .. } if depth == 1 => {
                if let Some(block) = current.and_then(|index| into.get_mut(index))
                    && block.description.is_none()
                {
                    block.description = Some(normalize::description(raw));
                }
            }
            kind if depth == 0 => {
                pending = Mode::of(kind);
                continue;
            }
            _ => {}
        }
        pending = None;
    }
}

/// An item an argument file declares, as far as its tokens tell.
struct DeclaredItem {
    word: ItemWord,
    /// The full id: the id as written, in the namespace of its file.
    id: String,
    /// The display name, when the item has its `name:` already.
    name: Option<String>,
    /// The item's body, normalized, when it has one.
    body: Option<String>,
    /// In the open document, the bytes the item takes, from its opening
    /// word through its closing brace, or to the end of the text while it
    /// has none.
    within: Option<(usize, usize)>,
}

/// Every item declared under `argument/`, in its subdirectories too, which
/// are namespaces. Read from tokens, not parsed, as the blocks are
/// ([`inventory`]): an item still missing its `name:` is a perfectly good
/// one to refer to. A project of another version offers none.
fn items(
    root: &Path,
    path: &Path,
    file: &SourceFile,
    offset: usize,
    reader: &dyn ReadText,
) -> Vec<DeclaredItem> {
    if manifest(root, reader).is_none() {
        return Vec::new();
    }
    let argument_dir = root.join("argument");
    let mut paths = argument_files(&argument_dir, reader).unwrap_or_default();
    if !paths.iter().any(|candidate| candidate == path) {
        paths.push(path.to_path_buf());
        paths.sort();
    }

    let mut declared = Vec::new();
    for candidate in paths {
        let namespace = namespace_of(&argument_dir, &candidate);
        let from = declared.len();
        if candidate == path {
            // The cursor is in a fence. While that fence is not closed,
            // neither the whole text lexes nor the part before the cursor,
            // and what stands before the fence still does.
            let Some(tokens) = Lexer::new(scratch_file(), &file.text)
                .lex()
                .ok()
                .or_else(|| lex_before_open_fence(&file.text[..offset]))
            else {
                continue;
            };
            item_declarations(&tokens, &mut declared);
        } else {
            let Ok(text) = reader.read_text(&candidate) else {
                continue;
            };
            let Ok(tokens) = Lexer::new(scratch_file(), &text).lex() else {
                continue;
            };
            item_declarations(&tokens, &mut declared);
            for item in &mut declared[from..] {
                item.within = None;
            }
        }
        if !namespace.is_empty() {
            for item in &mut declared[from..] {
                item.id = format!("{namespace}::{}", item.id);
            }
        }
    }
    declared
}

/// The tokens of `text`, or, when it ends inside a fence that is not
/// closed, the tokens of what stands before that fence.
fn lex_before_open_fence(text: &str) -> Option<Vec<Token>> {
    match Lexer::new(scratch_file(), text).lex() {
        Ok(tokens) => Some(tokens),
        Err(error) if error.message == UNCLOSED_FENCE => {
            Lexer::new(scratch_file(), text.get(..error.span?.start)?)
                .lex()
                .ok()
        }
        Err(_) => None,
    }
}

/// The items a token stream declares: `term`, `figure` or `table` between
/// blocks and the identifier after it, with the first fence inside its
/// braces and the string of its `name:`.
fn item_declarations(tokens: &[Token], into: &mut Vec<DeclaredItem>) {
    let tokens: Vec<&Token> = tokens
        .iter()
        .filter(|token| !matches!(token.value, TokenKind::Comment { .. }))
        .collect();
    let mut depth = 0usize;
    // The item whose braces the walk is in.
    let mut current: Option<usize> = None;
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        let next = tokens.get(index + 1).map(|token| &token.value);
        match &token.value {
            TokenKind::LeftBrace => depth += 1,
            TokenKind::RightBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(item) = current.take().and_then(|index| into.get_mut(index))
                {
                    item.within = item.within.map(|(start, _)| (start, token.span.end));
                }
            }
            kind @ TokenKind::Ident(_) if depth == 0 => {
                if let (Some(word), Some(TokenKind::Ident(id))) = (ItemWord::of(kind), next) {
                    current = Some(into.len());
                    into.push(DeclaredItem {
                        word,
                        id: id.clone(),
                        name: None,
                        body: None,
                        within: Some((token.span.start, usize::MAX)),
                    });
                    index += 1;
                }
            }
            TokenKind::FenceBlock { raw, .. } if depth == 1 => {
                if let Some(item) = current.and_then(|index| into.get_mut(index))
                    && item.body.is_none()
                {
                    item.body = Some(normalize::description(raw));
                }
            }
            TokenKind::Ident(property) if depth == 1 && property == "name" => {
                if let (Some(TokenKind::Colon), Some(TokenKind::StringLiteral(name))) =
                    (next, tokens.get(index + 2).map(|token| &token.value))
                    && let Some(item) = current.and_then(|index| into.get_mut(index))
                    && item.name.is_none()
                {
                    item.name = Some(name.clone());
                }
            }
            _ => {}
        }
        index += 1;
    }
}

/// A file id for lexing text that no source map holds: tokens only carry it
/// along, and nothing here resolves it.
fn scratch_file() -> FileId {
    SourceMap::new().add_file(std::path::PathBuf::new(), String::new())
}

/// The project's manifest, when it reads and parses and this inka is the
/// version it names. A project of another version offers nothing that is read
/// from its files: this inka computes nothing for it.
fn manifest(root: &Path, reader: &dyn ReadText) -> Option<Manifest> {
    let text = reader.read_text(&root.join("inka.toml")).ok()?;
    require_running_version(&text).ok()?;
    parse_manifest(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(prefix: &str) -> Option<Context> {
        context(prefix).map(|(context, _)| context)
    }

    #[allow(clippy::unnecessary_wraps)] // compared against `at_end`
    fn property(mode: Mode, present: &[&str]) -> Option<Context> {
        Some(Context::Property {
            mode,
            present: present.iter().map(|name| (*name).to_owned()).collect(),
        })
    }

    #[allow(clippy::unnecessary_wraps)] // compared against `at_end`
    fn child(own: &str, listed: &[&str]) -> Option<Context> {
        Some(Context::Entry {
            own: Some(own.to_owned()),
            listed: listed.iter().map(|name| (*name).to_owned()).collect(),
        })
    }

    const HEAD: &str = "structure s {\n    ```\n    text\n    ```\n";

    #[test]
    fn an_empty_file_and_the_gap_after_a_block_take_a_keyword() {
        assert_eq!(at_end(""), Some(Context::Keyword));
        assert_eq!(
            at_end("fiat f {\n  ```\n  t\n  ```\n}\n\n"),
            Some(Context::Keyword)
        );
        assert_eq!(at_end("// note\nstru"), Some(Context::Keyword));
    }

    #[test]
    fn a_header_takes_nothing() {
        assert_eq!(at_end("fiat "), None);
        assert_eq!(at_end("fiat new_id"), None);
        assert_eq!(at_end("fiat f #ta"), None);
    }

    #[test]
    fn after_the_description_a_property_starts() {
        assert_eq!(
            at_end(&format!("{HEAD}    ")),
            property(Mode::Structure, &[])
        );
        assert_eq!(at_end(HEAD), property(Mode::Structure, &[]));
        assert_eq!(at_end("fiat f {"), property(Mode::Fiat, &[]));
        assert_eq!(
            at_end(&format!("{HEAD}    chi")),
            property(Mode::Structure, &[])
        );
    }

    #[test]
    fn present_properties_are_reported() {
        let text = format!("{HEAD}    until: P0\n    ");
        assert_eq!(at_end(&text), property(Mode::Structure, &["until"]));
    }

    #[test]
    fn supporters_take_ids_after_the_colon_and_each_comma() {
        assert_eq!(at_end(&format!("{HEAD}    supporters:")), child("s", &[]));
        assert_eq!(
            at_end(&format!("{HEAD}    supporters: le")),
            child("s", &[])
        );
        assert_eq!(
            at_end(&format!(
                "{HEAD}    supporters:\n        a,\n        b,\n        "
            )),
            child("s", &["a", "b"])
        );
    }

    #[test]
    fn a_property_inka_does_not_know_is_no_list_and_does_not_stand_for_supporters() {
        // No block ids after the name, nor after an entry of it.
        for after in ["members:", "members: a,"] {
            let found = at_end(&format!("{HEAD}    {after}"));
            assert!(
                !matches!(found, Some(Context::Entry { .. })),
                "{after}: {found:?}"
            );
        }

        // On the next line, `supporters` is still offered: the unknown name
        // does not rule it out.
        let Some(Context::Property { mode, present }) =
            at_end(&format!("{HEAD}    members: a\n    "))
        else {
            panic!("a property is expected on the next line");
        };
        let offered: Vec<String> = property_names(properties(mode), &present)
            .into_iter()
            .map(|candidate| candidate.label)
            .collect();
        assert!(offered.contains(&"supporters".to_owned()), "{offered:?}");
    }

    #[test]
    fn a_child_without_a_comma_may_be_followed_by_a_property() {
        let text = format!("{HEAD}    supporters: a\n    ");
        assert_eq!(at_end(&text), property(Mode::Structure, &["supporters"]));
    }

    #[test]
    fn until_takes_phases_and_promote_takes_modes() {
        let fiat = "fiat f {\n  ```\n  t\n  ```\n  until: P0\n  promote: ";
        assert_eq!(at_end(fiat), Some(Context::Promote(Mode::Fiat)));
        assert_eq!(
            at_end("fiat f {\n  ```\n  t\n  ```\n  until: "),
            Some(Context::Phase)
        );
        assert_eq!(
            at_end("fiat f {\n  ```\n  t\n  ```\n  promote: bi"),
            Some(Context::Promote(Mode::Fiat))
        );
    }

    #[test]
    fn after_a_promote_target_a_property_starts() {
        let fiat = "fiat f {\n  ```\n  t\n  ```\n  promote: bind\n  ";
        assert_eq!(at_end(fiat), property(Mode::Fiat, &["promote"]));
    }

    #[test]
    fn strings_comments_and_tags_take_nothing() {
        assert_eq!(at_end("bind b {\n  ```\n  t\n  ```\n  test: \"x"), None);
        assert_eq!(at_end("bind b {\n  ```\n  t\n  ```\n  test: "), None);
        assert_eq!(at_end(&format!("{HEAD}    // chi")), None);
    }

    #[test]
    fn a_description_takes_only_value_keys() {
        assert_eq!(at_end("fiat f {\n  ```\n  plain wor"), None);
        let (context, start) = context("fiat f {\n  ```\n  mass {$ma").expect("a context");
        assert_eq!(context, Context::Value);
        assert_eq!(start, "fiat f {\n  ```\n  mass {$".len());
        assert_eq!(at_end("fiat f {\n  ```\n  {$"), Some(Context::Value));
        assert_eq!(at_end("fiat f {\n  ```\n  {$a b"), None);
    }

    #[test]
    fn a_dotted_value_path_is_one_word() {
        let (context, start) = context("fiat f {\n  ```\n  d {$instrument.di").expect("a context");
        assert_eq!(context, Context::Value);
        assert_eq!(start, "fiat f {\n  ```\n  d {$".len());
        assert_eq!(
            at_end("fiat f {\n  ```\n  {$instrument."),
            Some(Context::Value)
        );
        assert_eq!(at_end("fiat f {\n  ```\n  {$.a"), None);
        assert_eq!(at_end("fiat f {\n  ```\n  {$a..b"), None);
        assert_eq!(at_end("fiat f {\n  ```\n  {$a.1"), None);
    }

    #[allow(clippy::unnecessary_wraps)] // compared against `at_end`
    fn item_property(word: ItemWord, present: &[&str]) -> Option<Context> {
        Some(Context::ItemProperty {
            word,
            present: present.iter().map(|name| (*name).to_owned()).collect(),
        })
    }

    #[test]
    fn a_word_of_the_items_is_a_keyword_between_blocks_and_its_header_takes_nothing() {
        assert_eq!(at_end("ter"), Some(Context::Keyword));
        assert_eq!(at_end("term"), Some(Context::Keyword));
        assert_eq!(at_end("term "), None);
        assert_eq!(at_end("term rw"), None);
        assert_eq!(at_end("figure f #ta"), None);
    }

    #[test]
    fn an_item_takes_its_own_properties_where_one_may_start() {
        assert_eq!(at_end("term rw {"), item_property(ItemWord::Term, &[]));
        // A tag is a token of its own and needs no space before it.
        assert_eq!(
            at_end("term bus#power#critical {"),
            item_property(ItemWord::Term, &[])
        );
        assert_eq!(
            at_end("table t #budget {\n  ```\n  x\n  ```\n  na"),
            item_property(ItemWord::Table, &[])
        );
        assert_eq!(
            at_end("figure f {\n  ```\n  x\n  ```\n  name: \"F\"\n  "),
            item_property(ItemWord::Figure, &["name"])
        );
    }

    #[test]
    fn the_properties_of_an_item_take_strings_and_no_list_of_blocks() {
        let head = "term rw {\n  ```\n  x\n  ```\n";
        assert_eq!(at_end(&format!("{head}  name: ")), None);
        assert_eq!(at_end(&format!("{head}  name: \"reaction {{@")), None);
        // A property of a node is no list here, and names no phase.
        assert_eq!(at_end(&format!("{head}  supporters: ")), None);
        assert_eq!(at_end(&format!("{head}  supporters: a, ")), None);
        assert_eq!(at_end(&format!("{head}  until: ")), None);
    }

    #[test]
    fn a_block_named_by_a_word_of_the_items_is_a_node() {
        assert_eq!(at_end("fiat table {"), property(Mode::Fiat, &[]));
        assert_eq!(
            at_end(&format!("{HEAD}    supporters: term, ")),
            child("s", &["term"])
        );
        // After a word that opened no item, a mode keyword opens a node.
        assert_eq!(at_end("term fiat f {"), property(Mode::Fiat, &[]));
    }

    #[test]
    fn a_description_and_the_body_of_an_item_take_items_after_the_at_sign() {
        let (context, start) = context("fiat f {\n  ```\n  each {@r").expect("a context");
        assert_eq!(context, Context::Reference);
        assert_eq!(start, "fiat f {\n  ```\n  each {@".len());
        assert_eq!(at_end("term t {\n  ```\n  {@"), Some(Context::Reference));
        assert_eq!(at_end("fiat f {\n  ```\n  {@a b"), None);
        assert_eq!(at_end("fiat f {\n  ```\n  {@1"), None);
        assert_eq!(at_end("fiat f {\n  ```\n  {@a} b"), None);
        // Each marker is read where it stands: the last one on the line.
        assert_eq!(at_end("fiat f {\n  ```\n  {@a {$b"), Some(Context::Value));
        assert_eq!(
            at_end("fiat f {\n  ```\n  {$a {@b"),
            Some(Context::Reference)
        );
        // Outside a fence nothing is a reference.
        assert_eq!(at_end("// see {@r"), None);
        assert_eq!(at_end("fiat f {\n  // {@"), None);
    }

    #[test]
    fn the_rest_of_a_reference_is_its_id_up_to_the_brace_that_closes_it() {
        assert_eq!(rest_of_reference("w} sits"), 1);
        assert_eq!(rest_of_reference("::rw}"), 4);
        assert_eq!(rest_of_reference("} sits"), 0);
        // No brace: the words after the cursor are text of the description.
        assert_eq!(rest_of_reference("and so on"), 0);
        assert_eq!(rest_of_reference("w sits}"), 0);
        assert_eq!(rest_of_reference(""), 0);
    }

    #[test]
    fn the_tokens_before_a_fence_that_is_not_closed_are_still_read() {
        let before = "term rw {\n  ```\n  A wheel\n  ```\n  name: \"RW\"\n}\n\n";
        let text = format!("{before}fiat f {{\n  ```\n  See {{@");
        let tokens = lex_before_open_fence(&text).expect("what precedes the fence lexes");
        let mut declared = Vec::new();

        item_declarations(&tokens, &mut declared);

        assert_eq!(declared.len(), 1);
        assert_eq!(declared[0].id, "rw");
        assert_eq!(declared[0].within, Some((0, before.trim_end().len())));
        // Another error is no fence to step back from.
        assert!(lex_before_open_fence("term rw {\n  name: \"R").is_none());
    }

    #[test]
    fn a_qualified_id_is_one_word() {
        let prefix = "fiat f {\n  ```\n  d {@";
        for written in ["aocs::r", "aocs::", "aocs:", "::r", "::", "a::b::c"] {
            let (context, start) = context(&format!("{prefix}{written}")).expect("a context");
            assert_eq!(context, Context::Reference, "{written}");
            assert_eq!(start, prefix.len(), "{written}");
        }
        for written in ["a::::b", "a:::", "::::", "a::1", ":a"] {
            assert_eq!(at_end(&format!("{prefix}{written}")), None, "{written}");
        }
    }

    #[test]
    fn the_items_come_from_tokens_even_when_one_is_incomplete() {
        let text = concat!(
            "// a note\n",
            "term rw #hw {\n  ```\n  A wheel\n  ```\n  name: \"reaction wheel\"\n}\n\n",
            "fiat table {\n  ```\n  a node\n  ```\n}\n\n",
            "figure half {\n  ```\n  Half written\n  ```\n",
        );
        let tokens = Lexer::new(scratch_file(), text).lex().expect("lexes");
        let mut declared = Vec::new();

        item_declarations(&tokens, &mut declared);

        let found: Vec<_> = declared
            .iter()
            .map(|item| {
                (
                    item.word,
                    item.id.as_str(),
                    item.name.as_deref(),
                    item.body.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (
                    ItemWord::Term,
                    "rw",
                    Some("reaction wheel"),
                    Some("A wheel")
                ),
                (ItemWord::Figure, "half", None, Some("Half written")),
            ]
        );
        // The term ends at its brace; the figure, not closed yet, runs on.
        let term = text.find("term").expect("the term");
        let closed = text.find("}\n\nfiat").expect("its brace") + 1;
        assert_eq!(declared[0].within, Some((term, closed)));
        assert_eq!(
            declared[1].within,
            Some((text.find("figure").expect("the figure"), usize::MAX))
        );
    }

    #[test]
    fn declarations_come_from_tokens_even_when_a_block_is_incomplete() {
        let text = "structure half {\n  ```\n  Half written\n  ```\n}\n\nfiat f {\n  ```\n  t\n  ```\n  promote: structure\n  until: P0\n}\n";
        let tokens = Lexer::new(scratch_file(), text).lex().expect("lexes");
        let mut declared = Vec::new();

        declarations(&tokens, &mut declared);

        let found: Vec<(Mode, &str, Option<&str>)> = declared
            .iter()
            .map(|block| (block.mode, block.id.as_str(), block.description.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (Mode::Structure, "half", Some("Half written")),
                (Mode::Fiat, "f", Some("t")),
            ]
        );
    }
}

//! What a policy file expects at the cursor, for completion in an editor.
//!
//! Completion runs while the text is being typed, when the file often does not
//! parse. So the slot is read from the tokens *before* the cursor, and the names
//! that fill it from whatever declarations the parser could read.
//!
//! Three slots are named (`docs/en/design/policy-language.md`):
//!
//! - a role: inside `role(` of a requirement, and after `accept policy role`;
//! - a phase: inside `fresh(` of a filter, after `when phase <op>`, and after
//!   the word `current` that starts a declaration;
//! - a tag: right after `#`, wherever a tag is written.
//!
//! A new name — of a role, a phase in `phases`, a rule — and everything inside
//! a comment or a string is free text, and no slot is named there.

use super::ast::{DeclarationKind, Part, Policy, Target};
use super::lexer::{TokenKind, lex};
use crate::source::{FileId, SourceMap};

/// A kind of name the cursor stands where one is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Role,
    Phase,
    /// A tag, written after `#`; the names are offered without it.
    Tag,
}

/// The slot at the end of `prefix`, the text of a policy file before the
/// cursor, and the byte offset where the part of the name typed so far starts:
/// a completion replaces the text from there to the cursor.
#[must_use]
pub fn slot(prefix: &str) -> Option<(Slot, usize)> {
    let start = prefix.trim_end_matches(is_name_char).len();
    let before = &prefix[..start];
    if in_comment_or_string(before) {
        return None;
    }
    if before.ends_with('#') {
        return Some((Slot::Tag, start));
    }
    // The file id is only carried by the tokens; nothing here resolves it.
    let (tokens, _) = lex(scratch_file(), before);
    let words: Vec<&TokenKind> = tokens
        .iter()
        .map(|token| &token.value)
        .filter(|kind| !matches!(kind, TokenKind::Comment { .. }))
        .collect();
    let word = |kind: &TokenKind, expected: &str| matches!(kind, TokenKind::Ident(text) if text == expected);
    let found = match words.as_slice() {
        [.., name, TokenKind::LeftParen] if word(name, "role") => Slot::Role,
        [.., accept, policy, role]
            if word(accept, "accept") && word(policy, "policy") && word(role, "role") =>
        {
            Slot::Role
        }
        [.., name, TokenKind::LeftParen] if word(name, "fresh") => Slot::Phase,
        [.., when, phase, compare]
            if word(when, "when") && word(phase, "phase") && is_compare(compare) =>
        {
            Slot::Phase
        }
        // `current` starts a declaration only where one may start; elsewhere
        // it is a node id (`accept current`) or the part of `accept policy
        // current`, and no phase follows it.
        [earlier @ .., current] if word(current, "current") && at_declaration_start(earlier) => {
            Slot::Phase
        }
        _ => return None,
    };
    Some((found, start))
}

/// Whether a declaration may start after `tokens`, the tokens of a policy
/// file without its comments: at the start of the file, after the `}` that
/// ends a declaration, or after a whole `current <phase>`. A `}` inside a rule
/// closes nothing but the rule, since a rule holds no braces of its own.
fn at_declaration_start(tokens: &[&TokenKind]) -> bool {
    match tokens {
        [] | [.., TokenKind::RightBrace] => true,
        [earlier @ .., current, TokenKind::Ident(_)] => {
            matches!(current, TokenKind::Ident(word) if word == "current")
                && at_declaration_start(earlier)
        }
        _ => false,
    }
}

/// The names a policy declares or uses, each once, in the order they first
/// appear: the roles it declares, the phases of its `phases`, and the tags it
/// names anywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub roles: Vec<String>,
    pub phases: Vec<String>,
    pub tags: Vec<String>,
}

/// The names of `policy`, as [`Names`] describes them.
#[must_use]
pub fn names(policy: &Policy) -> Names {
    let mut names = Names::default();
    for declaration in &policy.declarations {
        match &declaration.kind {
            DeclarationKind::Role(role) => {
                add(&mut names.roles, &role.name.value);
                for tag in &role.tags {
                    add(&mut names.tags, &tag.value);
                }
            }
            DeclarationKind::Phases(phases) => {
                for phase in &phases.phases {
                    add(&mut names.phases, &phase.value);
                }
            }
            DeclarationKind::Current(_) => {}
            DeclarationKind::Rule(rule) => {
                match &rule.target.value {
                    Target::Nodes(selector) => {
                        for tag in &selector.tags {
                            add(&mut names.tags, &tag.value);
                        }
                    }
                    Target::Policy(Some(Part::Rule { tags, .. })) => {
                        for tag in tags {
                            add(&mut names.tags, tag);
                        }
                    }
                    Target::Policy(_) => {}
                }
                for tag in &rule.held {
                    add(&mut names.tags, &tag.value);
                }
            }
        }
    }
    names
}

/// A file id for text that no source map is asked about.
fn scratch_file() -> FileId {
    SourceMap::new().add_file(std::path::PathBuf::new(), String::new())
}

fn add(into: &mut Vec<String>, name: &str) {
    if !into.iter().any(|known| known == name) {
        into.push(name.to_owned());
    }
}

/// A character of an identifier or a tag name, the part of a name a
/// completion replaces.
fn is_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

fn is_compare(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Less
            | TokenKind::LessEqual
            | TokenKind::EqualEqual
            | TokenKind::GreaterEqual
            | TokenKind::Greater
    )
}

/// Whether the end of `text` lies inside a `//` comment or a string: a
/// string is one line, so only the last line is read.
fn in_comment_or_string(text: &str) -> bool {
    let line = text.rsplit('\n').next().unwrap_or(text);
    let mut in_string = false;
    let mut previous_slash = false;
    for character in line.chars() {
        if in_string {
            in_string = character != '"';
            continue;
        }
        match character {
            '"' => in_string = true,
            '/' if previous_slash => return true,
            _ => {}
        }
        previous_slash = character == '/';
    }
    in_string
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot_of(prefix: &str) -> Option<Slot> {
        slot(prefix).map(|(slot, _)| slot)
    }

    #[test]
    fn a_role_is_expected_inside_role_and_after_accept_policy_role() {
        assert_eq!(slot_of("accept * {\n    require: role("), Some(Slot::Role));
        assert_eq!(
            slot_of("accept * {\n    require: role(ch"),
            Some(Slot::Role)
        );
        assert_eq!(slot_of("accept policy role "), Some(Slot::Role));
    }

    #[test]
    fn a_phase_is_expected_in_fresh_after_when_phase_and_after_current() {
        assert_eq!(slot_of("accept * {\n    only: fresh("), Some(Slot::Phase));
        assert_eq!(slot_of("hold * when phase >= de"), Some(Slot::Phase));
        assert_eq!(slot_of("current "), Some(Slot::Phase));
        assert_eq!(slot_of("phases { a, b }\ncurrent a"), Some(Slot::Phase));
        // `current` as a part of the policy is followed by its body.
        assert_eq!(slot_of("accept policy current "), None);
        // A node may be named `current`, in a selector or after `except`.
        assert_eq!(slot_of("phases { design, test }\naccept current "), None);
        assert_eq!(slot_of("accept * except current "), None);
        assert_eq!(slot_of("current a\ncurrent "), Some(Slot::Phase));
    }

    #[test]
    fn a_tag_is_expected_after_a_hash_and_offered_from_after_it() {
        let prefix = "accept fiat * #saf";
        assert_eq!(slot(prefix), Some((Slot::Tag, prefix.len() - 3)));
        assert_eq!(slot_of("role chief for #"), Some(Slot::Tag));
    }

    #[test]
    fn a_new_name_a_comment_and_a_string_expect_nothing() {
        assert_eq!(slot_of("role "), None);
        assert_eq!(slot_of("phases { "), None);
        assert_eq!(slot_of("// role("), None);
        assert_eq!(slot_of("role chief { \"role("), None);
        assert_eq!(slot_of("accept * {\n    require: any(1) // #"), None);
    }

    #[test]
    fn the_names_of_a_policy_are_read_once_each_in_order() {
        let text = "role chief for #safety { alice }\nrole lead { bob }\nphases { design, test }\n\
                    accept * #power #safety held #late { require: role(chief) }\n\
                    accept policy rule * #review #safety { require: any(1) }\n";
        let parse = super::super::parse(scratch_file(), text);
        assert_eq!(
            names(&parse.policy),
            Names {
                roles: vec!["chief".to_owned(), "lead".to_owned()],
                phases: vec!["design".to_owned(), "test".to_owned()],
                tags: vec![
                    "safety".to_owned(),
                    "power".to_owned(),
                    "late".to_owned(),
                    "review".to_owned(),
                ],
            }
        );
    }
}

//! The canonical form of a policy, its parts, and their hashes
//! (`docs/en/design/policy-language.md` → Canonical form, Hashes).
//!
//! Two files that differ only in layout, and in the order of lists whose order
//! carries no meaning, have the same canonical form; a change of meaning or of
//! a comment changes it. The canonical form keeps comments: a policy is
//! approved, so its comments are contract content. The comment at the top of
//! the file is the one thing left out.
//!
//! A *part* is one declaration, or the *list*: the headings of all
//! declarations, without their bodies. Each part is hashed over its own
//! canonical text, so editing the body of a declaration changes the hash of
//! that declaration only, while adding, removing or renaming a declaration
//! changes the hash of the list. A *version* is the whole canonical form.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use super::ast::{
    Atom, Declaration, DeclarationKind, Entry, Expr, Filter, Part, Policy, Role, Rule, Target,
};
use super::print;
use crate::hash::ViewHash;

/// The domain tag of the hash of a part.
const PART_DOMAIN: &str = "inka:policy-part:v1";
/// The domain tag of the hash of a version.
const VERSION_DOMAIN: &str = "inka:policy:v1";

/// The canonical form of a policy, with the hash of each part and of the
/// whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canonical {
    /// The canonical text of the whole policy.
    pub text: String,
    /// The hash of the version: of `text`.
    pub version: ViewHash,
    /// Every declaration and then the list, in canonical order.
    pub parts: Vec<CanonicalPart>,
}

/// One part of a policy in canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalPart {
    /// The name a record on the part gives it: `role:<name>`, `phases`,
    /// `current`, `list`, or `rule:<heading>`.
    pub name: String,
    /// The canonical text of the part.
    pub text: String,
    pub hash: ViewHash,
}

/// Computes the canonical form of a parsed policy and its hashes.
#[must_use]
pub fn canonical(policy: &Policy) -> Canonical {
    let sorted = sort(policy);
    let text = print::policy(&sorted, false);
    let mut parts: Vec<CanonicalPart> = sorted
        .declarations
        .iter()
        .map(|declaration| {
            let text = print::declaration(declaration);
            CanonicalPart {
                name: part_name(declaration),
                hash: digest(PART_DOMAIN, &text),
                text,
            }
        })
        .collect();
    let list: String = sorted
        .declarations
        .iter()
        .map(|declaration| print::heading(declaration) + "\n")
        .collect();
    parts.push(CanonicalPart {
        name: "list".to_owned(),
        hash: digest(PART_DOMAIN, &list),
        text: list,
    });
    Canonical {
        version: digest(VERSION_DOMAIN, &text),
        text,
        parts,
    }
}

/// The hash of the version whose canonical text is `text`: what a stored
/// version is named by, recomputed from the file.
#[must_use]
pub fn version_hash(text: &str) -> ViewHash {
    digest(VERSION_DOMAIN, text)
}

/// The name of the part a declaration is.
#[must_use]
pub fn part_name(declaration: &Declaration) -> String {
    match &declaration.kind {
        DeclarationKind::Role(role) => format!("role:{}", role.name.value),
        DeclarationKind::Phases(_) => "phases".to_owned(),
        DeclarationKind::Current(_) => "current".to_owned(),
        DeclarationKind::Rule(_) => format!("rule:{}", print::heading(declaration)),
    }
}

/// The heading of a declaration in canonical form: the heading by which a
/// rule is told apart, with its lists sorted, so that two rules whose
/// headings differ only in the order of their tags have the same one
/// (`policy-language.md` → Rules, Heading).
#[must_use]
pub fn heading(declaration: &Declaration) -> String {
    let mut declaration = declaration.clone();
    match &mut declaration.kind {
        DeclarationKind::Role(role) => sort_role(role),
        DeclarationKind::Rule(rule) => sort_rule(rule),
        DeclarationKind::Phases(_) | DeclarationKind::Current(_) => {}
    }
    print::heading(&declaration)
}

/// `sha256:` over the domain tag and the text, each as a field of
/// `u64-LE(length) ‖ bytes`.
fn digest(domain: &str, text: &str) -> ViewHash {
    let mut hasher = Sha256::new();
    for field in [domain.as_bytes(), text.as_bytes()] {
        let length = u64::try_from(field.len()).expect("a policy fits in u64");
        hasher.update(length.to_le_bytes());
        hasher.update(field);
    }
    let mut text = String::from("sha256:");
    for byte in hasher.finalize() {
        write!(text, "{byte:02x}").expect("writing to a String does not fail");
    }
    text.parse().expect("a SHA-256 digest is a valid hash")
}

/// `policy` as its canonical form prints it: the declarations in the order
/// of [`Canonical::parts`], which are those and then the list.
#[must_use]
pub(crate) fn sorted(policy: &Policy) -> Policy {
    sort(policy)
}

/// The tree the canonical form prints: declarations in canonical order, every
/// list whose order carries no meaning sorted, defaults written out, and
/// expressions flattened and sorted.
fn sort(policy: &Policy) -> Policy {
    let mut declarations: Vec<Declaration> = policy
        .declarations
        .iter()
        .cloned()
        .map(|mut declaration| {
            match &mut declaration.kind {
                DeclarationKind::Role(role) => sort_role(role),
                DeclarationKind::Rule(rule) => sort_rule(rule),
                DeclarationKind::Phases(_) | DeclarationKind::Current(_) => {}
            }
            declaration
        })
        .collect();
    declarations.sort_by_cached_key(|declaration| {
        let rank = match &declaration.kind {
            DeclarationKind::Role(_) => 0,
            DeclarationKind::Phases(_) => 1,
            DeclarationKind::Current(_) => 2,
            DeclarationKind::Rule(_) => 3,
        };
        let key = match &declaration.kind {
            DeclarationKind::Role(role) => role.name.value.clone(),
            // A rule is ordered by its text without its own comment, so that
            // a comment never moves a rule.
            DeclarationKind::Rule(_) => print::declaration(&Declaration {
                comment: None,
                ..declaration.clone()
            }),
            DeclarationKind::Phases(_) | DeclarationKind::Current(_) => String::new(),
        };
        // Two declarations with the same key are told apart by their whole
        // text, comment included, so that swapping them changes nothing.
        (rank, key, print::declaration(declaration))
    });
    Policy {
        comment: None,
        declarations,
    }
}

fn sort_role(role: &mut Role) {
    role.tags.sort_by(|a, b| a.value.cmp(&b.value));
    sort_entries(&mut role.members, print::member);
}

fn sort_rule(rule: &mut Rule) {
    match &mut rule.target.value {
        Target::Nodes(selector) => {
            selector.tags.sort_by(|a, b| a.value.cmp(&b.value));
            sort_entries(&mut selector.except, print::pattern);
        }
        Target::Policy(Some(Part::Rule { tags, .. })) => tags.sort(),
        Target::Policy(_) => {}
    }
    rule.held.sort_by(|a, b| a.value.cmp(&b.value));
    if let Some(require) = &mut rule.require {
        require.value = canonical_expr(&require.value);
    }
    if let Some(only) = &mut rule.only {
        for entry in &mut only.value {
            if let Filter::Frontend(names) = &mut entry.value {
                names.sort();
            }
        }
        sort_entries(&mut only.value, print::filter);
    }
}

/// Sorts entries by their text, and entries of the same text by their
/// comments, so that swapping two of them changes nothing.
fn sort_entries<T>(entries: &mut [Entry<T>], text: impl Fn(&T) -> String) {
    entries.sort_by_cached_key(|entry| (text(&entry.value), entry.comment.clone()));
}

/// Writes out `role(r)` as `role(r, 1)`, flattens `and` inside `and` and `or`
/// inside `or`, and sorts the operands of each by their canonical text.
fn canonical_expr(expr: &Expr) -> Expr {
    match expr {
        Expr::Atom(atom) => {
            let mut atom = atom.clone();
            if let Atom::Role { count, .. } = &mut atom.value
                && count.is_none()
            {
                *count = Some(1);
            }
            Expr::Atom(atom)
        }
        Expr::And(operands) => combine(operands, true),
        Expr::Or(operands) => combine(operands, false),
    }
}

fn combine(operands: &[Expr], and: bool) -> Expr {
    let mut flat = Vec::new();
    for operand in operands {
        match canonical_expr(operand) {
            Expr::And(inner) if and => flat.extend(inner),
            Expr::Or(inner) if !and => flat.extend(inner),
            other => flat.push(other),
        }
    }
    flat.sort_by_cached_key(print::expr);
    if and { Expr::And(flat) } else { Expr::Or(flat) }
}

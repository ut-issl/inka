//! The policy language: who must agree to what, written as a file of its own
//! (`docs/en/design/policy-language.md`).
//!
//! A project of format 3 names a `.inkapolicy` file in `inka.toml`. This
//! module reads such a file into a syntax tree, prints it back, computes its
//! canonical form and hashes, gives the loader the phases it declares,
//! tells the counting what its rules ask of the acceptances of a node,
//! decides whether the version in the file is formal, says what a rule
//! changes between two versions, and gives the review of its parts.

pub mod accounts;
pub mod ast;
pub mod canonical;
pub mod check;
pub mod complete;
pub(crate) mod count;
pub mod effect;
pub mod formal;
mod lexer;
mod parser;
pub mod print;
pub mod review;
pub mod select;

pub use parser::{Parse, parse};

use std::collections::HashSet;

use crate::manifest::PhasesSection;
use crate::source::{Error, FileId, Span};

use ast::{DeclarationKind, Policy};

/// Lays out the text of a policy file as `inka fmt` does: the layout of
/// [`print`], with the comment at the top of the file, and nothing else
/// changed (`docs/en/design/policy-language.md` → Formatting).
///
/// # Errors
///
/// Returns the syntax errors of a file that does not parse; such a file is
/// left as it is.
pub fn format(file_id: FileId, text: &str) -> Result<String, Vec<Error>> {
    let parse = parse(file_id, text);
    if parse.errors.is_empty() {
        Ok(print::policy(&parse.policy, true))
    } else {
        Err(parse.errors)
    }
}

/// The phases `policy` declares, with `phases` and `current`, as the project
/// takes them; none when it declares neither (`policy-language.md` →
/// `phases` and `current`).
///
/// # Errors
///
/// Returns an error, at its place, for each `phases` or `current` declared
/// a second time, a phase listed twice, a `current` that names no phase of
/// `phases`, and `phases` without `current` or the reverse.
pub fn phases(policy: &Policy) -> Result<PhasesSection, Vec<Error>> {
    let mut errors = Vec::new();
    let mut order: Option<(Span, Vec<String>)> = None;
    let mut current: Option<(Span, String)> = None;
    for declaration in &policy.declarations {
        match &declaration.kind {
            DeclarationKind::Phases(phases) => {
                if order.is_some() {
                    errors.push(Error::new(
                        declaration.span,
                        "`phases` is declared more than once",
                    ));
                    continue;
                }
                let mut seen = HashSet::new();
                for phase in &phases.phases {
                    if !seen.insert(phase.value.as_str()) {
                        errors.push(Error::new(
                            phase.span,
                            format!("`phases` lists `{}` more than once", phase.value),
                        ));
                    }
                }
                let names = phases
                    .phases
                    .iter()
                    .map(|phase| phase.value.clone())
                    .collect();
                order = Some((declaration.span, names));
            }
            DeclarationKind::Current(declared) => {
                if current.is_some() {
                    errors.push(Error::new(
                        declaration.span,
                        "`current` is declared more than once",
                    ));
                    continue;
                }
                current = Some((declared.phase.span, declared.phase.value.clone()));
            }
            DeclarationKind::Role(_) | DeclarationKind::Rule(_) => {}
        }
    }
    let phases = match (order, current) {
        (None, None) => PhasesSection::default(),
        (Some((span, _)), None) => {
            errors.push(Error::new(span, "`phases` is declared without `current`"));
            PhasesSection::default()
        }
        (None, Some((span, _))) => {
            errors.push(Error::new(span, "`current` is declared without `phases`"));
            PhasesSection::default()
        }
        (Some((_, order)), Some((span, current))) => {
            if !order.contains(&current) {
                errors.push(Error::new(
                    span,
                    format!("`current {current}` names no phase of `phases`"),
                ));
            }
            PhasesSection { order, current }
        }
    };
    if errors.is_empty() {
        Ok(phases)
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests;

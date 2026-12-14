//! The policy language: who must agree to what, written as a file of its own
//! (`docs/en/design/policy-language.md`).
//!
//! A project of format 3 names a `.inkapolicy` file in `inka.toml`. This
//! module reads such a file into a syntax tree, prints it back, and computes
//! its canonical form and hashes; nothing reads the file from a project yet.

pub mod ast;
pub mod canonical;
pub mod complete;
mod lexer;
mod parser;
pub mod print;

pub use parser::{Parse, parse};

use crate::source::{Error, FileId};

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

#[cfg(test)]
mod tests;

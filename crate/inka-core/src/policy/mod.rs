//! The policy language: who must agree to what, written as a file of its own
//! (`docs/en/design/policy-language.md`).
//!
//! A project of format 3 names a `.inkapolicy` file in `inka.toml`. This
//! module reads such a file into a syntax tree; nothing reads the file from a
//! project yet.

pub mod ast;
mod lexer;
mod parser;

pub use parser::{Parse, parse};

#[cfg(test)]
mod tests;

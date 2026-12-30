//! Core library for inka: structured argumentation with accountable acceptances.
pub mod argument;
pub mod ast;
mod attach;
pub mod clean;
pub mod counting;
pub mod deadline;
pub mod defeater_notes;
pub mod eval;
pub mod evidence;
pub mod files;
pub mod format;
#[cfg(feature = "golden")]
pub mod golden;
pub mod graph;
pub mod hash;
pub mod history;
pub mod identity;
pub mod interpolate;
pub mod items;
pub mod judge;
pub mod lexer;
pub mod lines;
pub mod local;
pub mod manifest;
pub mod normalize;
pub mod parser;
pub mod policy;
pub mod project;
pub mod public_log;
pub mod queue;
pub mod record;
pub mod recording;
pub mod records;
pub mod review;
pub mod shell;
pub mod sign_again;
pub mod signed;
pub mod source;
pub mod stand_in;
pub mod storage;
pub mod tags;
pub mod values;
pub mod view;
pub mod wire;

/// Returns the version of the inka core library.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_package_version() {
        // Arrange & Act
        let actual = version();

        // Assert
        assert_eq!(actual, env!("CARGO_PKG_VERSION"));
    }
}

//! `inka eval --signed-by <fingerprint>`: list the records one key signed,
//! and evaluate nothing.
//!
//! What people read when a key is stopped (`docs/en/design/cli.md`, Records
//! signed by a key): each record with its timestamp, label and target, the
//! commit that first added its line, and where it stands. The listing is the
//! core's ([`inka_core::signed`]); this module prints it.

use std::io::{self, Write};
use std::path::Path;

use inka_core::identity::Issuers;
use inka_core::signed::{Commit, Signed, signed_by};
use inka_core::source::{Diagnostics, SourceMap, Warning};
use inka_core::storage::DiskText;
use serde::Serialize;

use crate::check::Outcome;
use crate::eval::fail;
use crate::load::load_project_view;
use crate::render::render;

/// Lists the records of the project at `project_dir` signed by the key
/// whose fingerprint is `key_id`, on `out`; why the commits are not known,
/// when they are not, on `err`.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`.
pub fn run(
    project_dir: &Path,
    key_id: &str,
    json: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    // The project loads as it does for an evaluation, which refuses one
    // this inka must not read.
    let Some(argument) = load_project_view(project_dir, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let format = argument.view.format;
    let listed = match signed_by(project_dir, format, &DiskText, Issuers::shipped(), key_id) {
        Ok(listed) => listed,
        Err(error) => return fail(&error.to_string(), err, color),
    };
    if let Some(reason) = listed.unread {
        let diagnostics = Diagnostics {
            errors: Vec::new(),
            warnings: vec![Warning::unanchored(format!(
                "the commits that added the records were not read from the history: {reason}"
            ))],
        };
        render(&SourceMap::new(), &diagnostics, err, color)?;
    }
    let rows: Vec<Row<'_>> = listed
        .records
        .iter()
        .map(|signed| Row::of(project_dir, signed))
        .collect();
    if json {
        write_json(&rows, out)?;
    } else {
        write_human(key_id, &rows, out)?;
    }
    Ok(Outcome::Ok)
}

/// One record as it is listed.
#[derive(Debug, Serialize)]
struct Row<'s> {
    timestamp: String,
    label: &'static str,
    target: String,
    /// The short id of the commit that added the line; `null` when there is
    /// none to name.
    commit: Option<&'s str>,
    /// Whether the line is committed: `committed`, `not committed`, or
    /// `unknown` when the history cannot be read.
    commit_status: &'static str,
    /// The file, from the project directory.
    file: String,
    /// The line in the file, from 1.
    line: usize,
}

impl<'s> Row<'s> {
    fn of(project_dir: &Path, signed: &'s Signed) -> Self {
        let (commit, commit_status) = match &signed.commit {
            Commit::Added(commit) => (Some(commit.as_str()), "committed"),
            Commit::NotCommitted => (None, "not committed"),
            Commit::Unknown => (None, "unknown"),
        };
        Self {
            timestamp: signed.record.timestamp().to_string(),
            label: signed.record.label().name(),
            target: signed.record.target(),
            commit,
            commit_status,
            file: signed
                .path
                .strip_prefix(project_dir)
                .unwrap_or(&signed.path)
                .display()
                .to_string(),
            line: signed.line,
        }
    }

    /// The commit as the human list says it.
    fn commit_shown(&self) -> &str {
        self.commit.unwrap_or(self.commit_status)
    }
}

/// A heading that counts the records, and one line for each, its columns
/// lined up: the timestamp, the label, the target, the commit, and the file
/// and the line.
fn write_human(key_id: &str, rows: &[Row<'_>], out: &mut impl Write) -> io::Result<()> {
    let noun = if rows.len() == 1 { "record" } else { "records" };
    writeln!(out, "{} {noun} signed by {key_id}", rows.len())?;
    let width = |column: fn(&Row<'_>) -> usize| rows.iter().map(column).max().unwrap_or(0);
    let label = width(|row| row.label.len());
    let target = width(|row| row.target.chars().count());
    let commit = width(|row| row.commit_shown().len());
    for row in rows {
        writeln!(
            out,
            "  {}  {:label$}  {:target$}  {:commit$}  {}:{}",
            row.timestamp,
            row.label,
            row.target,
            row.commit_shown(),
            row.file,
            row.line
        )?;
    }
    Ok(())
}

/// The records as a JSON array, one object for each, in the same order.
fn write_json(rows: &[Row<'_>], out: &mut impl Write) -> io::Result<()> {
    let mut json = serde_json::to_string_pretty(rows).map_err(io::Error::other)?;
    json.push('\n');
    out.write_all(json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        label: &'static str,
        target: &str,
        commit: Option<&'static str>,
        status: &'static str,
    ) -> Row<'static> {
        Row {
            timestamp: "2026-12-07T08:30:00Z".to_owned(),
            label,
            target: target.to_owned(),
            commit,
            commit_status: status,
            file: "records/iwata.jsonl".to_owned(),
            line: 4,
        }
    }

    #[test]
    fn the_human_list_is_a_heading_and_one_line_per_record_in_columns() {
        // Arrange
        let rows = [
            row(
                "accept",
                "fiat:drag_model_valid",
                Some("1a2b3c4"),
                "committed",
            ),
            row("hold", "bind:margin_ok", None, "not committed"),
        ];
        let mut out = Vec::new();

        // Act
        write_human("SHA256:abc", &rows, &mut out).expect("writing to a vec succeeds");

        // Assert
        assert_eq!(
            String::from_utf8(out).expect("UTF-8"),
            "2 records signed by SHA256:abc\n\
             \x20 2026-12-07T08:30:00Z  accept  fiat:drag_model_valid  1a2b3c4        records/iwata.jsonl:4\n\
             \x20 2026-12-07T08:30:00Z  hold    bind:margin_ok         not committed  records/iwata.jsonl:4\n"
        );
    }

    #[test]
    fn one_record_is_counted_in_the_singular_and_none_in_the_plural() {
        let mut one = Vec::new();
        write_human(
            "SHA256:abc",
            &[row("accept", "fiat:a", None, "unknown")],
            &mut one,
        )
        .expect("writing to a vec succeeds");
        assert!(one.starts_with(b"1 record signed by SHA256:abc\n"));
        assert!(
            String::from_utf8(one)
                .expect("UTF-8")
                .contains("  unknown  ")
        );

        let mut none = Vec::new();
        write_human("SHA256:abc", &[], &mut none).expect("writing to a vec succeeds");
        assert_eq!(none, b"0 records signed by SHA256:abc\n");
    }

    #[test]
    fn the_json_list_is_an_array_of_objects() {
        // Arrange
        let rows = [
            row("accept", "fiat:a", Some("1a2b3c4"), "committed"),
            row("hold", "fiat:b", None, "not committed"),
        ];
        let mut out = Vec::new();

        // Act
        write_json(&rows, &mut out).expect("writing to a vec succeeds");

        // Assert
        let json: serde_json::Value = serde_json::from_slice(&out).expect("valid JSON");
        assert_eq!(
            json,
            serde_json::json!([
                {
                    "timestamp": "2026-12-07T08:30:00Z",
                    "label": "accept",
                    "target": "fiat:a",
                    "commit": "1a2b3c4",
                    "commit_status": "committed",
                    "file": "records/iwata.jsonl",
                    "line": 4
                },
                {
                    "timestamp": "2026-12-07T08:30:00Z",
                    "label": "hold",
                    "target": "fiat:b",
                    "commit": null,
                    "commit_status": "not committed",
                    "file": "records/iwata.jsonl",
                    "line": 4
                }
            ])
        );
    }
}

//! The `inka eval` command: evaluate the argument as a whole and report
//! whether it is currently valid.
//!
//! The command is deliberately thin. All judgement lives in the core's
//! evaluation pass; this module loads the inputs — project, records — hands
//! them over, and formats the verdict. The human output is a one-line summary
//! (`established 12/15`) followed by the blame list; `--json` emits the same
//! evaluation machine-readably. An argument that is not fully established
//! maps to a failed outcome, so the command can sit in CI as it is.

use std::io::{self, Write};
use std::path::Path;

use inka_core::eval::{Blame, Evaluation, HoldStanding, NodeStatus, evaluate_records};
use inka_core::records;
use inka_core::source::{Diagnostics, Error, SourceMap, Warning};
use serde::Serialize;

use crate::check::Outcome;
use inka_core::argument::Argument;

use crate::load::load_project_view;
use crate::render::render;

/// Runs `inka eval` against `project_dir`, writing the verdict to `out` and
/// any findings to `err`.
///
/// Nothing is written to `out` unless the argument loaded and evaluated: a
/// partial verdict would read as a smaller argument's clean one.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`.
pub fn run(
    project_dir: &Path,
    json: bool,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let Some(Argument {
        manifest,
        evidence,
        view,
        ..
    }) = load_project_view(project_dir, err, color)?
    else {
        return Ok(Outcome::Failed);
    };
    let format = view.format;
    let records = match records::load(&records::store_dir(project_dir, format), format) {
        Ok(records) => records,
        Err(error) => return fail(&error.to_string(), err, color),
    };
    let warnings: Vec<Warning> = records::leftover_approvals(project_dir, format)
        .into_iter()
        .collect();
    if !warnings.is_empty() {
        let diagnostics = Diagnostics {
            errors: Vec::new(),
            warnings,
        };
        render(&SourceMap::new(), &diagnostics, err, color)?;
    }
    let evaluation = match evaluate_records(&view, &manifest.phases, &records, &evidence) {
        Ok(evaluation) => evaluation,
        Err(error) => return fail(&error.to_string(), err, color),
    };

    if json {
        write_json(&evaluation, out)?;
    } else {
        write_human(&evaluation, out)?;
    }
    Ok(if evaluation.is_clean() {
        Outcome::Ok
    } else {
        Outcome::Failed
    })
}

/// Reports one unanchored error through the shared rendering path.
fn fail(message: &str, err: &mut impl Write, color: bool) -> io::Result<Outcome> {
    let diagnostics = Diagnostics {
        errors: vec![Error::unanchored(message.to_owned())],
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Outcome::Failed)
}

/// The summary line and, when anything failed, the blame list — one line per
/// reason, spelled `<kind>:<id>: <reason>`.
fn write_human(evaluation: &Evaluation, out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "established {}/{}",
        evaluation.established_count(),
        evaluation.total()
    )?;
    if !evaluation.blame.is_empty() {
        writeln!(out, "blame:")?;
        for blame in &evaluation.blame {
            for reason in &blame.reasons {
                writeln!(out, "  {}:{}: {reason}", blame.mode.name(), blame.node)?;
            }
        }
    }
    write_holds(&evaluation.holds, out)
}

/// The holds that have not been released, which only a project of format 2
/// has: each with where it is in force, and the ones that fail the overall
/// result apart, since no node's blame names those.
fn write_holds(holds: &[HoldStanding], out: &mut impl Write) -> io::Result<()> {
    if holds.is_empty() {
        return Ok(());
    }
    writeln!(out, "holds:")?;
    for hold in holds {
        let place = if hold.in_force_on.is_empty() {
            "in force on no node".to_owned()
        } else {
            format!("in force on {}", hold.in_force_on.join(", "))
        };
        writeln!(
            out,
            "  {} by {} on {}: {} ({place})",
            hold.id, hold.approver, hold.target, hold.comment
        )?;
    }
    let failing: Vec<&HoldStanding> = holds.iter().filter(|hold| hold.fails).collect();
    if failing.is_empty() {
        return Ok(());
    }
    writeln!(out, "holds that fail the overall result:")?;
    for hold in failing {
        let why = why_a_hold_fails(&hold.lost_at);
        writeln!(out, "  {} on {}: {why}", hold.id, hold.target)?;
    }
    Ok(())
}

/// Why a hold that fails the overall result does, `lost_at` being where its
/// climb was lost: the words `inka eval` and `inka review` both give.
pub(crate) fn why_a_hold_fails(lost_at: &[String]) -> String {
    if lost_at.is_empty() {
        "no node is left for it to be in force on".to_owned()
    } else {
        // Not "nothing is recorded above": a node on a cycle of the recorded
        // edges is such a place too, with something recorded above it.
        format!(
            "what listed its node is gone, and the climb from it is lost at {}",
            lost_at.join(", ")
        )
    }
}

/// The machine-readable evaluation: the counts plus the core's own
/// serialization of every verdict and blame entry.
#[derive(Debug, Serialize)]
struct JsonReport<'e> {
    established: usize,
    total: usize,
    nodes: &'e [NodeStatus],
    blame: &'e [Blame],
    /// Left out when there is none, as for every project of format 1.
    #[serde(skip_serializing_if = "<[HoldStanding]>::is_empty")]
    holds: &'e [HoldStanding],
}

fn write_json(evaluation: &Evaluation, out: &mut impl Write) -> io::Result<()> {
    let report = JsonReport {
        established: evaluation.established_count(),
        total: evaluation.total(),
        nodes: &evaluation.nodes,
        blame: &evaluation.blame,
        holds: &evaluation.holds,
    };
    let mut json = serde_json::to_string_pretty(&report).map_err(io::Error::other)?;
    json.push('\n');
    out.write_all(json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    use inka_core::eval::BlameReason;
    use inka_core::view::Mode;

    fn evaluation() -> Evaluation {
        Evaluation {
            nodes: vec![
                NodeStatus {
                    id: "leaf".to_owned(),
                    mode: Mode::Fiat,
                    established: true,
                },
                NodeStatus {
                    id: "root".to_owned(),
                    mode: Mode::Objective,
                    established: false,
                },
            ],
            blame: vec![Blame {
                node: "root".to_owned(),
                mode: Mode::Objective,
                reasons: vec![BlameReason::MissingApproval],
            }],
            holds: Vec::new(),
        }
    }

    #[test]
    fn the_human_report_is_a_summary_and_one_line_per_reason() {
        // Arrange
        let mut out = Vec::new();

        // Act
        write_human(&evaluation(), &mut out).expect("writing to a vec succeeds");

        // Assert
        let text = String::from_utf8(out).expect("the report is UTF-8");
        assert_eq!(
            text,
            "established 1/2\nblame:\n  objective:root: no approval covers the current content\n"
        );
    }

    #[test]
    fn a_clean_evaluation_prints_the_summary_alone() {
        // Arrange
        let clean = Evaluation {
            nodes: vec![NodeStatus {
                id: "leaf".to_owned(),
                mode: Mode::Fiat,
                established: true,
            }],
            blame: Vec::new(),
            holds: Vec::new(),
        };
        let mut out = Vec::new();

        // Act
        write_human(&clean, &mut out).expect("writing to a vec succeeds");

        // Assert
        assert_eq!(out, b"established 1/1\n");
    }

    #[test]
    fn the_json_report_carries_counts_verdicts_and_blame() {
        // Arrange
        let mut out = Vec::new();

        // Act
        write_json(&evaluation(), &mut out).expect("writing to a vec succeeds");

        // Assert
        let json: serde_json::Value =
            serde_json::from_slice(&out).expect("the report is valid JSON");
        assert_eq!(json["established"], 1);
        assert_eq!(json["total"], 2);
        assert_eq!(json["nodes"][1]["id"], "root");
        assert_eq!(json["nodes"][1]["established"], false);
        assert_eq!(json["blame"][0]["node"], "root");
        assert_eq!(json["blame"][0]["reasons"][0]["cause"], "missing_approval");
    }
}

//! The `inka eval` command: evaluate the argument as a whole and report
//! whether it is currently valid.
//!
//! The command is deliberately thin. All judgement lives in the core's
//! evaluation pass; this module loads the inputs — project, records — hands
//! them over, and formats the verdict. The human output is a one-line summary
//! (`established 12/15`) followed by the blame list; `--json` emits the same
//! evaluation machine-readably. An argument that is not fully established
//! maps to a failed outcome, so the command can sit in CI as it is.
//!
//! `--tag` narrows what is listed — the nodes that carry every tag given,
//! and the holds recorded on nodes that carried them — and nothing else: the
//! count and the outcome are those of the whole argument, and the report
//! says so while a filter is active.
//!
//! The holds in force are what an author of the argument answers, a person
//! or a program: `--json` gives each with where it is in force, who placed
//! it, why, and the local view as it was when the hold was placed
//! (`docs/en/design/cli.md`, Holds in force for a program).

use std::io::{self, Write};
use std::path::Path;

use std::collections::{BTreeSet, HashSet};

use inka_core::eval::{Blame, Evaluation, HoldStanding, LeftOutRecord, NodeStatus, evaluate};
use inka_core::hash::StoredView;
use inka_core::history;
use inka_core::identity::Issuers;
use inka_core::manifest::Format;
use inka_core::policy::formal::{NotFormal, PartHold};
use inka_core::records;
use inka_core::shell;
use inka_core::source::{Diagnostics, Error, SourceMap, Warning};
use inka_core::storage::{DiskText, Storage, WorkingTree};
use inka_core::view::ArgumentView;
use serde::Serialize;

use crate::check::Outcome;
use inka_core::argument::Argument;

use crate::load::load_project_view;
use crate::online;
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
    shape: &Shape<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let Shape {
        json,
        tags,
        since,
        verbose,
        online,
    } = *shape;
    let Some(Argument {
        manifest,
        evidence,
        view,
        policy,
        ..
    }) = load_project_view(project_dir, err, color)?
    else {
        return Ok(Outcome::Failed);
    };
    let format = view.format;
    // Before the records are read: a line that was rewritten is reported as
    // the line the history has, not as whatever is wrong with the new one.
    let range = match over_the_range(project_dir, since, err, color)? {
        Ok(range) => range,
        Err(outcome) => return Ok(outcome),
    };
    let history = match against_the_history(project_dir, format, err, color)? {
        Ok(history) => history,
        Err(outcome) => return Ok(outcome),
    };
    // The records are read through one working tree, which keeps what it
    // read first: what is checked online and what is evaluated are then one
    // reading of the store, or the evaluation stops.
    let tree = WorkingTree::new(project_dir);
    // After the history: what is checked online is what the record store
    // holds that it did not hold at the commit `since` was resolved to for
    // the range, once the range is known to be whole.
    let checked_online = match (online, since, &range) {
        (true, Some(since), Some(range)) => {
            let at = online::At {
                named: since,
                commit: &range.since_commit,
            };
            if let Err(outcome) = online::check(project_dir, format, &tree, at, err, color)? {
                return Ok(outcome);
            }
            true
        }
        _ => false,
    };
    let records = match records::load_with(
        &records::store_dir(project_dir, format),
        format,
        &tree,
        inka_core::identity::Issuers::shipped(),
    ) {
        Ok(records) => records,
        Err(error) => return fail(&error.to_string(), err, color),
    };
    if checked_online && let Some(path) = tree.state().changed() {
        let file = path.strip_prefix(project_dir).unwrap_or(path).display();
        return fail(
            &format!(
                "{file} changed while the records were checked online: what would be evaluated \
                 is not what was checked; run the check again"
            ),
            err,
            color,
        );
    }
    let evaluation = match evaluate(
        &view,
        &manifest.phases,
        policy.as_ref(),
        &records,
        &evidence,
    ) {
        Ok(evaluation) => evaluation,
        Err(error) => return fail(&error.to_string(), err, color),
    };

    // What is listed, which a filter narrows; the verdict is not narrowed.
    let store = records::store_dir(project_dir, format);
    let shown = Shown::of(&evaluation, &view, tags, |hold| {
        records::load_view(&store, hold.view_hash).ok().flatten()
    });
    if json {
        write_json(&evaluation, &shown, (history, range), out)?;
    } else {
        write_human(&evaluation, &shown, verbose, out)?;
    }
    Ok(if evaluation.is_clean() {
        Outcome::Ok
    } else {
        Outcome::Failed
    })
}

/// What `inka eval` was asked for besides the project.
#[derive(Debug, Clone, Copy)]
pub struct Shape<'a> {
    /// The report as JSON instead of the human summary.
    pub json: bool,
    /// The tags that narrow what is listed.
    pub tags: &'a [String],
    /// The commit after which every commit up to HEAD is checked against
    /// its parents first: `--since`.
    pub since: Option<&'a str>,
    /// Each record the filters of the policy leave out, listed with the
    /// reason, instead of only how many: `--verbose`. `--json` gives them
    /// all either way.
    pub verbose: bool,
    /// Whether the signed records added since `since` are checked online
    /// too: `--online`.
    pub online: bool,
}

/// The range of commits `--since` had checked, as `--json` says it: the
/// short ids of the commit it starts after and of the one it ends with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct HistoryRange {
    since: String,
    head: String,
    /// The commits of the range that change the records, which `--online`
    /// takes the added records from; not said.
    #[serde(skip)]
    commits: BTreeSet<String>,
    /// The full id of the commit the range starts after, as it was resolved
    /// for the range: what `--online` compares the record store with; not
    /// said.
    #[serde(skip)]
    since_commit: String,
}

/// Checks the records of every commit after `since` up to HEAD against its
/// parents (`inka_core::history::check_since`), when `since` is given.
///
/// Everything a commit of the range removed is an error on `err`, and so is
/// a range that cannot be read: the evaluation stops, and the outcome to return is the
/// `Err`.
fn over_the_range(
    project_dir: &Path,
    since: Option<&str>,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Result<Option<HistoryRange>, Outcome>> {
    let Some(since) = since else {
        return Ok(Ok(None));
    };
    let errors: Vec<String> =
        match history::check_since(project_dir, &DiskText, Issuers::shipped(), since) {
            Ok(checked) if checked.removed.is_empty() => {
                return Ok(Ok(Some(HistoryRange {
                    since: checked.since,
                    head: checked.head,
                    commits: checked.commits,
                    since_commit: checked.since_commit,
                })));
            }
            Ok(checked) => checked.removed.iter().map(ToString::to_string).collect(),
            Err(reason) => vec![format!(
                "the records cannot be checked since `{since}`: {reason}"
            )],
        };
    let diagnostics = Diagnostics {
        errors: errors.into_iter().map(Error::unanchored).collect(),
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Err(Outcome::Failed))
}

/// Whether the records were checked against the history, as `--json` says
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
enum HistoryCheck {
    /// What the parent commits of `HEAD` hold is in `HEAD`, and what `HEAD`
    /// holds is in the working tree.
    #[serde(rename = "made")]
    Made,
    /// The history could not be read.
    #[serde(rename = "not made")]
    NotMade,
}

/// What is said once after the errors, when every one of them is a file the
/// working tree has with CRLF line endings: what is wrong, the `inka fmt`
/// of the project at `project_dir`, which gives the files their LF line
/// endings back, and the lines that keep git from converting them again:
/// with the one for the stored versions of the policy when `with_versions`,
/// one of the files being one.
///
/// `inka fmt` gives the stored versions LF line endings in a project of
/// format 3 alone. When one of the files is a stored version and the
/// working tree is of another format (`versions_left`), as one that went
/// back to format 2 from a `HEAD` of format 3, the help says that
/// `inka fmt` leaves those files as they are, and what brings them back.
///
/// It names no command that stages, commits, deletes or checks out. Which of
/// those is safe depends on how git is set up and on what in `records/` is
/// not committed, and a wrong one stores CRLF lines in a commit or loses a
/// record. `inka fmt` runs git only to read `HEAD`, stages and commits
/// nothing, and rewrites the files in place, those git does not track or
/// ignores among them.
fn line_endings_help(project_dir: &Path, with_versions: bool, versions_left: bool) -> String {
    let (count, versions) = if with_versions {
        ("three", "      records/policies/** -text\n")
    } else {
        ("two", "")
    };
    let left = if versions_left {
        VERSIONS_LEFT_BY_FMT
    } else {
        ""
    };
    format!(
        "\
help: nothing is missing from these files. They have CRLF line endings in the working tree where HEAD has LF, which git's line-ending conversion writes.
  {} to give the record files LF line endings again, in place. Do not stage or commit a record before that, and do not delete `records/`.
{left}  So that git does not convert them again, add these {count} lines to `.gitattributes` in the project directory:
      records/*.jsonl -text
      records/views/** -text
{versions}",
        fmt_command(project_dir)
    )
}

/// What the help for line endings says of the stored versions of the
/// policy in a working tree that is not of format 3: `inka fmt` does not
/// touch them there.
const VERSIONS_LEFT_BY_FMT: &str = "  \
`inka fmt` gives the stored versions of the policy under `records/policies/` LF line endings only in a project of format 3. HEAD is of format 3 and this working tree is not, so `inka fmt` leaves those files as they are: put the manifest back as HEAD has it and run `inka fmt` then, or give those files LF line endings by another means.
";

/// The sentence that names the `inka fmt` of the project at `project_dir`,
/// up to what it does.
///
/// The path is given as it was, one word to the shell, and after `--` when
/// it starts with `-`, so that it is not taken for an option. A path that is
/// not UTF-8 cannot be printed as it is, and a command with another path in
/// it would format another project: the command is then the one to run in
/// the project directory.
fn fmt_command(project_dir: &Path) -> String {
    match project_dir.to_str() {
        Some(text) => {
            let options_end = if text.starts_with('-') { "-- " } else { "" };
            format!(
                "Run `inka fmt {options_end}{}`",
                shell::word(text, cfg!(windows))
            )
        }
        None => "In the project directory, run `inka fmt .`".to_owned(),
    }
}

/// What is said instead when something else is reported too: a line that
/// is missing, a view that is changed. Nothing is to be staged before that
/// is put back, or the loss would be committed.
const LINE_ENDINGS_AND_MORE_HELP: &str = "\
help: some of these files have CRLF line endings in the working tree where HEAD has LF, which git's line-ending conversion writes, and something else is reported as well.
  Put back what is missing or changed first. Do not stage or commit a record until `inka eval` reports line endings alone.
";

/// Whether the help for line endings gives the attribute line of the stored
/// versions of the policy: in a project of `format` 3, which stores them,
/// and whenever one of them is among `missing` — a working tree that went
/// back to format 2 is still held to those a parent of format 3 has.
fn names_versions(project_dir: &Path, format: Format, missing: &[history::Missing]) -> bool {
    let versions = records::store_dir(project_dir, Format::V3).join(records::POLICIES_DIR);
    matches!(format, Format::V3)
        || missing
            .iter()
            .any(|missing| missing.path.starts_with(&versions))
}

/// Whether `inka fmt` leaves a file the help for line endings is given for
/// as it is: a stored version of the policy among `missing` that has CRLF
/// line endings, in a working tree whose `format` is not 3. `inka fmt`
/// reads the stored versions in format 3 alone, and what a project of
/// format 2 has under that directory is not its records.
fn fmt_leaves_versions(project_dir: &Path, format: Format, missing: &[history::Missing]) -> bool {
    let versions = records::store_dir(project_dir, Format::V3).join(records::POLICIES_DIR);
    !matches!(format, Format::V3)
        && missing.iter().any(|missing| {
            missing.what == history::What::LineEndings && missing.path.starts_with(&versions)
        })
}

/// Checks the records of the project against the history
/// (`inka_core::history`).
///
/// Everything a commit holds that is missing after it is an error on `err`,
/// and the evaluation stops: the outcome to return is the `Err`. A history
/// that cannot be read is one warning, and the evaluation goes on; so is
/// what HEAD or a parent of it holds and the check of the versions of the
/// policy cannot read — a manifest, the policy file it names, the stored
/// versions, the record lines — so that the versions were not
/// checked, and so is a reading of the history for the manifests, or for
/// the policy files they name, that fails: the record lines and the stored
/// views are read apart, and what is missing of them is an error all the
/// same.
fn against_the_history(
    project_dir: &Path,
    format: Format,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Result<Option<HistoryCheck>, Outcome>> {
    let mut diagnostics = Diagnostics {
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    let mut help = None;
    let check = match history::check(project_dir, &DiskText, Issuers::shipped()) {
        Ok(found) => {
            // What was not checked is said, and the evaluation goes on, as
            // when the history cannot be read: nothing is known to be
            // missing.
            let (not_checked, missing): (Vec<_>, Vec<_>) = found
                .into_iter()
                .partition(|found| found.what.is_not_checked());
            diagnostics.warnings = not_checked
                .iter()
                .map(|found| Warning::unanchored(found.to_string()))
                .collect();
            let of_line_endings =
                |missing: &history::Missing| missing.what == history::What::LineEndings;
            if missing.iter().any(of_line_endings) {
                help = Some(if missing.iter().all(of_line_endings) {
                    line_endings_help(
                        project_dir,
                        names_versions(project_dir, format, &missing),
                        fmt_leaves_versions(project_dir, format, &missing),
                    )
                } else {
                    LINE_ENDINGS_AND_MORE_HELP.to_owned()
                });
            }
            diagnostics.errors = missing
                .iter()
                .map(|missing| Error::unanchored(missing.to_string()))
                .collect();
            HistoryCheck::Made
        }
        Err(reason) => {
            diagnostics.warnings.push(Warning::unanchored(format!(
                "the records were not checked against the history: {reason}"
            )));
            HistoryCheck::NotMade
        }
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    if let Some(help) = help {
        err.write_all(help.as_bytes())?;
    }
    Ok(if diagnostics.errors.is_empty() {
        Ok(Some(check))
    } else {
        Err(Outcome::Failed)
    })
}

/// Reports one unanchored error through the shared rendering path.
pub(crate) fn fail(message: &str, err: &mut impl Write, color: bool) -> io::Result<Outcome> {
    let diagnostics = Diagnostics {
        errors: vec![Error::unanchored(message.to_owned())],
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Outcome::Failed)
}

/// A tag as it is compared: without the `#` it is written with in the
/// source, which may be typed or left out.
pub(crate) fn tag_named(given: &str) -> &str {
    given.strip_prefix('#').unwrap_or(given)
}

/// Whether `carried` has every tag of `tags`: several tags narrow together.
pub(crate) fn carries(carried: &[String], tags: &[String]) -> bool {
    tags.iter()
        .all(|tag| carried.iter().any(|carried| carried == tag_named(tag)))
}

/// The sentence a report says while a filter is active: what it shows, and
/// that `whole` is not narrowed by it.
pub(crate) fn filter_line(tags: &[String], shown: &str, whole: &str) -> String {
    let named: Vec<String> = tags
        .iter()
        .map(|tag| format!("#{}", tag_named(tag)))
        .collect();
    format!(
        "showing only what carries {}: {shown}; {whole} of the whole argument",
        named.join(" ")
    )
}

/// One hold in force, as the report lists it.
#[derive(Debug, Serialize)]
struct ShownHold<'e> {
    #[serde(flatten)]
    hold: &'e HoldStanding,
    /// Whether the node it was placed on is gone from the argument: a hold
    /// without a target.
    without_target: bool,
    /// The local view as it was when the hold was placed: the view stored
    /// beside the record. `null` when that view is not in the store.
    text: Option<StoredView>,
}

/// What a report lists of an evaluation: all of it, or, under a filter, the
/// nodes that carry every tag and the holds recorded on nodes that did.
struct Shown<'e> {
    tags: &'e [String],
    nodes: Vec<&'e NodeStatus>,
    blame: Vec<&'e Blame>,
    holds: Vec<ShownHold<'e>>,
    /// The records the filters of the policy leave out on the nodes listed,
    /// or of the holds listed.
    left_out: Vec<&'e LeftOutRecord>,
}

impl<'e> Shown<'e> {
    fn of(
        evaluation: &'e Evaluation,
        view: &ArgumentView,
        tags: &'e [String],
        text: impl Fn(&HoldStanding) -> Option<StoredView>,
    ) -> Self {
        let carrying: HashSet<&str> = view
            .nodes
            .iter()
            .filter(|node| carries(&node.tags, tags))
            .map(|node| node.id.as_str())
            .collect();
        let holds: Vec<ShownHold<'e>> = evaluation
            .holds
            .iter()
            .filter(|hold| carries(&hold.tags, tags))
            .map(|hold| ShownHold {
                hold,
                without_target: !view
                    .nodes
                    .iter()
                    .any(|node| format!("{}:{}", node.mode.name(), node.id) == hold.target),
                text: text(hold),
            })
            .collect();
        let left_out = evaluation
            .left_out
            .iter()
            .filter(|record| match (&record.node, &record.hold) {
                (_, Some(hold)) => holds.iter().any(|shown| &shown.hold.id == hold),
                (Some(node), None) => carrying.contains(node.as_str()),
                (None, None) => true,
            })
            .collect();
        Self {
            tags,
            nodes: evaluation
                .nodes
                .iter()
                .filter(|node| carrying.contains(node.id.as_str()))
                .collect(),
            blame: evaluation
                .blame
                .iter()
                .filter(|blame| carrying.contains(blame.node.as_str()))
                .collect(),
            holds,
            left_out,
        }
    }
}

/// The summary line and, when anything failed, the blame list — one line per
/// reason, spelled `<kind>:<id>: <reason>`.
fn write_human(
    evaluation: &Evaluation,
    shown: &Shown<'_>,
    verbose: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    writeln!(
        out,
        "established {}/{}",
        evaluation.established_count(),
        evaluation.total()
    )?;
    if !shown.tags.is_empty() {
        let listed = format!(
            "{} of {} nodes and {} of {} holds are listed",
            shown.nodes.len(),
            evaluation.nodes.len(),
            shown.holds.len(),
            evaluation.holds.len()
        );
        writeln!(
            out,
            "{}",
            filter_line(shown.tags, &listed, "the count above and the exit code are")
        )?;
    }
    // Not narrowed by a filter: it is said of the policy, not of a node.
    if let Some(not_formal) = &evaluation.policy_not_formal {
        for line in inka_core::policy::formal::not_formal_lines(not_formal) {
            writeln!(out, "{line}")?;
        }
    }
    for line in inka_core::policy::formal::formal_holds_lines(&evaluation.policy_holds) {
        writeln!(out, "{line}")?;
    }
    if !shown.blame.is_empty() {
        writeln!(out, "blame:")?;
        for blame in &shown.blame {
            for reason in &blame.reasons {
                writeln!(out, "  {}:{}: {reason}", blame.mode.name(), blame.node)?;
            }
        }
    }
    write_holds(&shown.holds, out)?;
    for line in left_out_lines(&shown.left_out, verbose) {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// What `inka eval` and `inka review` say of the records the filters of
/// the policy leave out, `left_out`: nothing when there is none; how many,
/// with that `--verbose` lists them; or, `verbose`, how many and each
/// below it, indented, with the reason.
pub(crate) fn left_out_lines(left_out: &[&LeftOutRecord], verbose: bool) -> Vec<String> {
    if left_out.is_empty() {
        return Vec::new();
    }
    let count = inka_core::eval::left_out_count(left_out.len());
    if !verbose {
        return vec![format!("{count} (--verbose lists them)")];
    }
    std::iter::once(count)
        .chain(
            left_out
                .iter()
                .map(|record| format!("  {}", inka_core::eval::left_out_entry(record))),
        )
        .collect()
}

/// The holds that have not been released, which only a project of format 2
/// has: each with where it is in force, and the ones that fail the overall
/// result apart, since no node's blame names those.
///
/// A hold whose own node is gone is named a hold without a target, with the
/// node it is in force on now.
fn write_holds(holds: &[ShownHold<'_>], out: &mut impl Write) -> io::Result<()> {
    if holds.is_empty() {
        return Ok(());
    }
    writeln!(out, "holds:")?;
    for shown in holds {
        let hold = shown.hold;
        writeln!(
            out,
            "  {} by {} on {}: {} ({})",
            hold.id,
            hold.by,
            hold.target,
            hold.comment,
            place_of_a_hold(shown.without_target, &hold.in_force_on)
        )?;
        let left_out = hold
            .left_out_on
            .iter()
            .map(|left| (left.node.as_str(), left.rules.as_slice()));
        for note in hold_notes(&hold.unmet, left_out) {
            writeln!(out, "    {note}")?;
        }
    }
    let failing: Vec<&HoldStanding> = holds
        .iter()
        .map(|shown| shown.hold)
        .filter(|hold| hold.fails)
        .collect();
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

/// Where a hold is, as `inka eval` and `inka review` both say it: the nodes
/// it is in force on, after the name of a hold whose own node is gone.
pub(crate) fn place_of_a_hold(without_target: bool, in_force_on: &[String]) -> String {
    let place = if in_force_on.is_empty() {
        "in force on no node".to_owned()
    } else {
        format!("in force on {}", in_force_on.join(", "))
    };
    if without_target {
        format!("hold without a target, {place}")
    } else {
        place
    }
}

/// What is said under a hold beyond where it is, as `inka eval` and `inka
/// review` both say it: each `release` rule its releases do not meet
/// (`unmet`), and each node it is in force on and stops nothing on, with
/// the `hold` rules that leave it out there (`left_out`).
pub(crate) fn hold_notes<'h>(
    unmet: &[String],
    left_out: impl Iterator<Item = (&'h str, &'h [String])>,
) -> Vec<String> {
    let mut notes: Vec<String> = unmet
        .iter()
        .map(|rule| inka_core::eval::release_not_met(rule))
        .collect();
    for (node, rules) in left_out {
        for rule in rules {
            notes.push(format!("on {node}: {}", inka_core::eval::left_out_by(rule)));
        }
    }
    notes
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
    /// The counts of the whole argument, whatever is listed below.
    established: usize,
    total: usize,
    /// Whether the records were checked against the history.
    #[serde(skip_serializing_if = "Option::is_none")]
    history_check: Option<HistoryCheck>,
    /// The range `--since` had checked before that. Left out without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    history_range: Option<HistoryRange>,
    /// The tags the lists below are narrowed by; left out when there are
    /// none.
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<JsonFilter<'e>>,
    nodes: &'e [&'e NodeStatus],
    blame: &'e [&'e Blame],
    /// One entry for each hold in force. Left out when there is none.
    #[serde(skip_serializing_if = "<[ShownHold<'_>]>::is_empty")]
    holds: &'e [ShownHold<'e>],
    /// Each record the filters of the policy leave out, `--verbose` or
    /// not. Left out when there is none.
    #[serde(skip_serializing_if = "<[&LeftOutRecord]>::is_empty")]
    left_out: &'e [&'e LeftOutRecord],
    /// What the version of the policy in the file lacks to be formal,
    /// whatever is listed above. Left out when it is formal, and without a
    /// policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    policy_not_formal: Option<&'e NotFormal>,
    /// The holds in force on parts of a policy that is formal. Left out
    /// when there is none.
    #[serde(skip_serializing_if = "<[PartHold]>::is_empty")]
    policy_holds: &'e [PartHold],
}

#[derive(Debug, Serialize)]
struct JsonFilter<'e> {
    tags: Vec<&'e str>,
}

fn write_json(
    evaluation: &Evaluation,
    shown: &Shown<'_>,
    (history_check, history_range): (Option<HistoryCheck>, Option<HistoryRange>),
    out: &mut impl Write,
) -> io::Result<()> {
    let report = JsonReport {
        established: evaluation.established_count(),
        total: evaluation.total(),
        history_check,
        history_range,
        filter: (!shown.tags.is_empty()).then(|| JsonFilter {
            tags: shown.tags.iter().map(|tag| tag_named(tag)).collect(),
        }),
        nodes: &shown.nodes,
        blame: &shown.blame,
        holds: &shown.holds,
        left_out: &shown.left_out,
        policy_not_formal: evaluation.policy_not_formal.as_ref(),
        policy_holds: &evaluation.policy_holds,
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

    /// Everything of `evaluation`, as a report with no filter lists it.
    fn whole(evaluation: &Evaluation) -> Shown<'_> {
        Shown {
            tags: &[],
            nodes: evaluation.nodes.iter().collect(),
            blame: evaluation.blame.iter().collect(),
            holds: evaluation
                .holds
                .iter()
                .map(|hold| ShownHold {
                    hold,
                    without_target: false,
                    text: None,
                })
                .collect(),
            left_out: evaluation.left_out.iter().collect(),
        }
    }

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
                reasons: vec![BlameReason::MissingAcceptance],
            }],
            holds: Vec::new(),
            left_out: Vec::new(),
            policy_not_formal: None,
            policy_holds: Vec::new(),
        }
    }

    /// An acceptance by `bob` that the rule `accept fiat *` leaves out.
    fn left_out() -> LeftOutRecord {
        LeftOutRecord {
            id: "sha256:11".to_owned(),
            label: inka_core::record::v2::Label::Accept,
            by: inka_core::judge::Judge {
                reviewer: "bob".to_owned(),
                display_name: None,
                frontend: inka_core::record::v2::Frontend::Review,
            },
            target: "fiat:leaf".to_owned(),
            node: Some("leaf".to_owned()),
            hold: None,
            rules: vec![inka_core::counting::LeftOut {
                rule: "accept fiat *".to_owned(),
                filters: vec!["signed".to_owned()],
            }],
        }
    }

    #[test]
    fn records_left_out_are_counted_in_one_line_and_listed_with_verbose() {
        // Arrange
        let record = left_out();
        let records = [&record, &record];

        // Act
        let counted = left_out_lines(&records, false);
        let listed = left_out_lines(&records, true);
        let none = left_out_lines(&[], true);

        // Assert
        assert_eq!(
            counted,
            ["records left out by the policy: 2 (--verbose lists them)"]
        );
        let entry = "  accept by ? bob in inka review on leaf: left out by the rule `accept fiat *` \
                     of the policy: not signed";
        assert_eq!(listed, ["records left out by the policy: 2", entry, entry]);
        assert_eq!(none, Vec::<String>::new());
    }

    #[test]
    fn the_human_report_says_the_records_left_out_after_the_holds() {
        // Arrange
        let mut evaluation = evaluation();
        evaluation.left_out = vec![left_out()];
        let mut out = Vec::new();

        // Act
        write_human(&evaluation, &whole(&evaluation), false, &mut out)
            .expect("writing to a vec succeeds");

        // Assert
        let text = String::from_utf8(out).expect("the report is UTF-8");
        assert!(
            text.ends_with("records left out by the policy: 1 (--verbose lists them)\n"),
            "{text}"
        );
    }

    #[test]
    fn the_human_report_is_a_summary_and_one_line_per_reason() {
        // Arrange
        let mut out = Vec::new();

        // Act
        write_human(&evaluation(), &whole(&evaluation()), false, &mut out)
            .expect("writing to a vec succeeds");

        // Assert
        let text = String::from_utf8(out).expect("the report is UTF-8");
        assert_eq!(
            text,
            "established 1/2\nblame:\n  objective:root: no acceptance covers the current content\n"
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
            left_out: Vec::new(),
            policy_not_formal: None,
            policy_holds: Vec::new(),
        };
        let mut out = Vec::new();

        // Act
        write_human(&clean, &whole(&clean), false, &mut out).expect("writing to a vec succeeds");

        // Assert
        assert_eq!(out, b"established 1/1\n");
    }

    #[test]
    fn the_command_of_the_help_names_the_project_as_it_was_given() {
        // Act / Assert: as it is when a shell leaves it as it is.
        for windows in [false, true] {
            assert_eq!(shell::word(".", windows), ".");
            assert_eq!(shell::word("../my-argument", windows), "../my-argument");
        }
        assert!(
            line_endings_help(Path::new("my-argument"), false, false)
                .contains("`inka fmt my-argument`")
        );
        // With a stored version of the policy among the files, its
        // attribute line is given too.
        let line = "records/policies/** -text";
        assert!(!line_endings_help(Path::new("p"), false, false).contains(line));
        assert!(line_endings_help(Path::new("p"), true, false).contains(line));

        // Act / Assert: quoted when it has a space or a quote in it.
        assert_eq!(shell::word("my argument", false), "'my argument'");
        assert_eq!(shell::word("it's", false), r"'it'\''s'");
        assert_eq!(shell::word("my argument", true), "\"my argument\"");
        assert_eq!(
            shell::word(r"C:\my argument\", true),
            r#""C:\my argument\\""#
        );

        // Act / Assert: a backslash is quoted where a POSIX shell would take
        // it away, and left as it is on Windows.
        assert_eq!(shell::word(r"my\dir", false), r"'my\dir'");
        assert_eq!(
            shell::word(r"C:\work\my-argument", true),
            r"C:\work\my-argument"
        );
    }

    #[test]
    fn the_help_of_a_project_of_format_3_has_the_line_of_the_stored_versions_too() {
        // Arrange: nothing of the stored versions is reported.
        let project = Path::new("p");

        // Act
        let help = |format: Format| {
            line_endings_help(
                project,
                names_versions(project, format, &[]),
                fmt_leaves_versions(project, format, &[]),
            )
        };
        let (of_format_2, of_format_3) = (help(Format::V2), help(Format::V3));

        // Assert: the lines of the records and the views in both, and that
        // of the versions of the policy where there are some.
        assert!(
            of_format_2.ends_with(
                "add these two lines to `.gitattributes` in the project directory:\n      \
                 records/*.jsonl -text\n      records/views/** -text\n"
            ),
            "{of_format_2}"
        );
        assert!(
            of_format_3.ends_with(
                "add these three lines to `.gitattributes` in the project directory:\n      \
                 records/*.jsonl -text\n      records/views/** -text\n      \
                 records/policies/** -text\n"
            ),
            "{of_format_3}"
        );
    }

    #[test]
    fn a_project_that_starts_with_a_dash_is_named_after_the_end_of_the_options() {
        assert!(
            line_endings_help(Path::new("-proj"), false, false).contains("`inka fmt -- -proj`")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_project_whose_path_is_not_utf8_is_formatted_from_its_directory() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // Arrange
        let path = Path::new(OsStr::from_bytes(b"argued\xff"));

        // Act
        let help = line_endings_help(path, false, false);

        // Assert: no command with another path in it.
        assert!(
            help.contains("  In the project directory, run `inka fmt .` to give the record files"),
            "{help}"
        );
        assert!(!help.contains("argued"), "{help}");
    }

    #[test]
    fn the_json_report_carries_counts_verdicts_and_blame() {
        // Arrange
        let mut out = Vec::new();

        // Act
        write_json(&evaluation(), &whole(&evaluation()), (None, None), &mut out)
            .expect("writing to a vec succeeds");

        // Assert
        let json: serde_json::Value =
            serde_json::from_slice(&out).expect("the report is valid JSON");
        assert_eq!(json["established"], 1);
        assert_eq!(json["total"], 2);
        assert_eq!(json["nodes"][1]["id"], "root");
        assert_eq!(json["nodes"][1]["established"], false);
        assert_eq!(json["blame"][0]["node"], "root");
        assert_eq!(
            json["blame"][0]["reasons"][0]["cause"],
            "missing_acceptance"
        );
    }
}

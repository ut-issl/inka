//! `inka eval --since <commit> --online`: the check before a shared branch.
//!
//! An evaluation is offline, and the timestamp of a record is what its
//! writer says, so `inka eval` cannot tell whether a certificate is valid
//! now. This check asks. For each signed record whose line was added after
//! the commit `--since` names — by a commit of the range, or in the working
//! tree alone — it holds the certificate the record carries to the issuer's
//! public log, read whole and held to its chain, and to the clock: the
//! certificate must be in the log, its key must not have been stopped, and
//! it must be valid now (`docs/en/design/cli.md`, Checking added records
//! online). What fails is reported as the range check reports what a commit
//! removed: one `error:` line for each record, and the evaluation stops.
//!
//! No request is made when no signed record was added.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::Path;

use inka_core::identity::Issuers;
use inka_core::public_log::{Finding, PublicLog};
use inka_core::signed::added_since;
use inka_core::source::{Diagnostics, Error, SourceMap};
use inka_core::storage::DiskText;

use crate::auth;
use crate::check::Outcome;
use crate::render::render;

/// Checks online the signed records of the project at `project_dir` added
/// since `since`, whose range changed the records in `commits`
/// ([`inka_core::history::Checked::commits`]).
///
/// What fails is an error on `err`, and so is a check that cannot be made:
/// the evaluation stops, and the outcome to return is the `Err`.
///
/// # Errors
///
/// Propagates any I/O error from writing to `err`.
pub fn check(
    project_dir: &Path,
    since: &str,
    commits: &BTreeSet<String>,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Result<(), Outcome>> {
    let errors = match findings(project_dir, since, commits, &auth::Endpoints::of_this_build) {
        Ok(errors) if errors.is_empty() => return Ok(Ok(())),
        Ok(errors) => errors,
        Err(reason) => vec![reason],
    };
    let diagnostics = Diagnostics {
        errors: errors.into_iter().map(Error::unanchored).collect(),
        warnings: Vec::new(),
    };
    render(&SourceMap::new(), &diagnostics, err, color)?;
    Ok(Err(Outcome::Failed))
}

/// One message for each added signed record that fails, in the order of
/// the files and their lines; the reason the check cannot be made, as the
/// `Err`.
fn findings(
    project_dir: &Path,
    since: &str,
    commits: &BTreeSet<String>,
    endpoints: &dyn Fn() -> Result<auth::Endpoints, String>,
) -> Result<Vec<String>, String> {
    let cannot = |reason: &dyn std::fmt::Display| {
        format!("the records added since `{since}` cannot be checked online: {reason}")
    };
    let added = added_since(project_dir, &DiskText, Issuers::shipped(), commits)
        .map_err(|error| error.to_string())?;
    if let Some(reason) = added.unread {
        return Err(cannot(&format_args!(
            "which lines were added cannot be read from the history: {reason}"
        )));
    }
    if added.records.is_empty() {
        return Ok(Vec::new());
    }
    let endpoints = endpoints().map_err(|reason| cannot(&reason))?;
    let rows = auth::public_log(&endpoints).map_err(|reason| {
        cannot(&format_args!(
            "the public log of the issuer cannot be read: {reason}"
        ))
    })?;
    let log = PublicLog::new(&rows).map_err(|broken| {
        cannot(&format_args!(
            "the public log of the issuer is not one chain: {broken}"
        ))
    })?;
    let now = auth::now();
    Ok(added
        .records
        .iter()
        .filter_map(|signed| {
            let found = log.findings(&signed.record, now);
            if found.is_empty() {
                return None;
            }
            let file = signed
                .path
                .strip_prefix(project_dir)
                .unwrap_or(&signed.path)
                .display();
            let said: Vec<String> = found.iter().map(ToString::to_string).collect();
            let expired = found
                .iter()
                .any(|finding| matches!(finding, Finding::Expired { .. }));
            let again = if expired {
                "; record the judgement again under a current certificate"
            } else {
                ""
            };
            Some(format!(
                "{file}:{}: {}{again}",
                signed.line,
                said.join("; ")
            ))
        })
        .collect())
}

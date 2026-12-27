//! `eval-clean`: the evaluation an acceptance of the part `current` is
//! recorded under (`docs/en/design/policy-language.md` → `eval-clean`).
//!
//! A rule on the part `current` of a policy can ask `eval-clean`. An
//! acceptance of `current` that names such a version as the one replaced
//! is recorded only while the evaluation passes: the argument as it
//! stands, evaluated with the replaced version in the place of the policy
//! in the file. That version is formal already, so what the requirement
//! asks does not depend on what it decides.
//!
//! The evaluation *passes* when it is clean ([`Evaluation::is_clean`]):
//! every node is in a good state, no hold fails the overall result, and
//! the version it is made under is formal — what `inka eval` reports with
//! the exit code 0, were the replaced version the one in the file.
//!
//! It is made in two places, and by this module for both: when the
//! acceptance is recorded ([`crate::recording::apply_on_part`]), on the
//! working tree, and by the check against the history
//! ([`crate::history`]), on the commit that adds the acceptance. The
//! evaluation of the argument itself does not make it again: an
//! acceptance that is recorded counts as recorded
//! ([`crate::policy::formal`]).

use crate::argument::Argument;
use crate::eval::{EvalError, Evaluation, PhaseOrder, evaluate, not_established_lines};
use crate::evidence::EvidenceSet;
use crate::hash::ViewHash;
use crate::manifest::PhasesSection;
use crate::policy::ast::Policy;
use crate::policy::canonical::Canonical;
use crate::policy::count::PartRules;
use crate::policy::effect;
use crate::records::Records;
use crate::view::ArgumentView;

/// A stored version of the policy whose rules ask `eval-clean` of the part
/// `current`: what an acceptance of `current` that names it is held to.
#[derive(Debug, Clone)]
pub struct Asking {
    /// The hash of the version.
    pub version: ViewHash,
    policy: Policy,
    /// The phases the version declares, with its `current`.
    phases: PhasesSection,
}

/// The version `named` cannot be read: it is not the version of the
/// policy in the file, and the store holds no copy of it that reads as a
/// policy. What it asks is not known, which is not that it asks nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotRead;

/// The version `named`, when a rule of it on the part `current` asks
/// `eval-clean`; `None` when none does.
///
/// Its text is that of `file`, the policy in the file in its canonical
/// form, when `named` is that version, whether or not the store holds a
/// copy of it: a record on a part can be left without its stored version
/// (`spec.md` → Records), and the version in the file is read all the
/// same. Any other version is read from the copy `records` store.
///
/// # Errors
///
/// Returns [`NotRead`] when the version is neither the one in the file
/// nor stored as a text that reads as a policy.
pub fn asking(
    records: &Records,
    file: Option<&Canonical>,
    named: ViewHash,
) -> Result<Option<Asking>, NotRead> {
    let policy = match file {
        Some(file) if file.version == named => effect::read(named, &file.text),
        _ => effect::stored(records, named),
    }
    .ok_or(NotRead)?;
    // A version whose phases do not read is an error of `inka check`; it
    // is read as one without phases, as the versions are read to decide
    // which of them is formal.
    let phases = crate::policy::phases(&policy).unwrap_or_default();
    let order = PhaseOrder::new(&phases).map_err(|_| NotRead)?;
    Ok(PartRules::new(&policy, &order)
        .ask_eval_clean_of_current()
        .then_some(Asking {
            version: named,
            policy,
            phases,
        }))
}

/// Why an evaluation under a replaced version does not pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotClean {
    /// The version the evaluation was made under.
    pub version: ViewHash,
    /// What `inka eval` says of an argument that is not established, a
    /// line each ([`not_established_lines`]); or the one reason the
    /// evaluation could not run.
    pub lines: Vec<String>,
    /// The same in a few words: the count of the nodes that are
    /// established, with how many holds fail the overall result and that
    /// the version is not formal, when either is so; or the reason the
    /// evaluation could not run.
    pub summary: String,
}

impl Asking {
    /// The evaluation of the argument of `view`, with `evidence` and
    /// `records`, under this version: its rules, its roles as the records
    /// give them, and its `current` phase, in the place of the policy in
    /// the file.
    ///
    /// # Errors
    ///
    /// As [`evaluate`].
    pub fn evaluate(
        &self,
        view: &ArgumentView,
        evidence: &EvidenceSet,
        records: &Records,
    ) -> Result<Evaluation, EvalError> {
        evaluate(view, &self.phases, Some(&self.policy), records, evidence)
    }

    /// Whether the evaluation of `argument` with `records` passes under
    /// this version: the policy `argument` was loaded with is not read.
    ///
    /// # Errors
    ///
    /// Returns what is not established, in the lines of `inka eval`, when
    /// the evaluation is not clean; an evaluation that cannot run does not
    /// pass either, and is said in one line.
    pub fn passes(&self, argument: &Argument, records: &Records) -> Result<(), NotClean> {
        let (lines, summary) = match self.evaluate(&argument.view, &argument.evidence, records) {
            Ok(evaluation) if evaluation.is_clean() => return Ok(()),
            Ok(evaluation) => (not_established_lines(&evaluation), summary_of(&evaluation)),
            Err(error) => (vec![error.to_string()], error.to_string()),
        };
        Err(NotClean {
            version: self.version,
            lines,
            summary,
        })
    }
}

/// An evaluation that is not clean, in a few words: each thing that keeps
/// it from being clean is named, so that one whose nodes are all
/// established does not read as one that passed.
fn summary_of(evaluation: &Evaluation) -> String {
    let established = format!(
        "established {}/{}",
        evaluation.established_count(),
        evaluation.total()
    );
    let failing = match evaluation.holds.iter().filter(|hold| hold.fails).count() {
        0 => None,
        1 => Some("1 hold fails the overall result".to_owned()),
        several => Some(format!("{several} holds fail the overall result")),
    };
    let not_formal =
        (evaluation.policy_not_formal.is_some()).then(|| "that version is not formal".to_owned());
    let said: Vec<String> = [Some(established), failing, not_formal]
        .into_iter()
        .flatten()
        .collect();
    said.join("; ")
}

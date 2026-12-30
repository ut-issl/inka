//! Evaluation: which nodes are established, and who is to blame.
//!
//! `inka eval` answers one question about a loaded argument: is it currently
//! valid? The answer is computed from repository content alone — the argument,
//! the records, and the declared phase order. No clock is read and no
//! external API is called, so the same repository state always evaluates the
//! same way, on any machine.
//!
//! Which records count is asked of the counting rule, [`Counting`]: an acceptance is matched by kind and hash, and a hold is in force
//! until it is released. The review-queue derivation asks the same rule, so
//! it agrees with evaluation about which acceptances are live. Expiry is hard:
//! once the current phase is past a node's `until:`, no acceptance of that node
//! counts — including acceptances granted after the deadline — because an
//! `until:` is a jointly-accepted decline placed toward the future, and
//! lifting it means editing the annotation, which changes the contract and
//! demands fresh acceptance.
//!
//! The state of a node is a fixpoint over the DAG, computed leaves first,
//! and decided by `good_state` for both sides of the argument: a node of the
//! pro side is *established* when it is accepted, nothing holds it, and every
//! node it lists — supporters and defeaters alike — is in a good state; a
//! node of the con side is *defeated* when it is accepted as resolved,
//! nothing holds it, and at least one node it lists is in a good state. The
//! evidence of a bind is one more thing it lists. A bind's current view hash
//! is computed from the interface hash of the imported evidence its `test:`
//! reference names, so acceptance staleness and evidence failure stay
//! independent causes; a reference no loaded evidence provides is the
//! per-bind missing-evidence cause, not an input error. veriq evidence is not
//! evaluated yet.
//!
//! Blame lists only nodes whose failure cause is their own — a missing,
//! stale, held, or expired acceptance, or missing/failed/incomplete evidence —
//! never nodes failing solely through what they list. The node that is not
//! in a good state is the finding; its ancestors are consequences.
//!
//! Under a policy, the acceptances that count for a node must meet every
//! `accept` or `resolved` rule that applies to it
//! ([`crate::policy::count`]); without one, or with no rule applying, every
//! target needs `any(1)`. Holds stay on top either way; the `release` and
//! `hold` rules of a policy say which releases end a hold and which holds
//! stop a node ([`crate::counting::HoldRuling`]).

use std::collections::{HashMap, VecDeque};
use std::fmt;

use serde::Serialize;

use crate::counting::{Counting, LeftOut};
use crate::evidence::{EvidenceSet, Outcome, TestEvidence};
use crate::graph::Side;
use crate::hash::{LocalView, LocalViewError, ViewHash};
use crate::judge::Judge;
use crate::manifest::PhasesSection;
use crate::policy::ast::Policy;
use crate::policy::formal::{Formality, NotFormal, PartHold};
use crate::record::node::Label;
use crate::records::Records;
use crate::view::{ArgumentView, EvidenceKind, Mode, ViewNode};

/// The declared phase order, resolved to ordinals for expiry comparison.
///
/// Phases are compared by their position in `phases.order`, never by a clock:
/// a node with `until: M2` is expired exactly when the current phase sits
/// after `M2` in the declared order.
#[derive(Debug, Clone)]
pub struct PhaseOrder {
    ordinals: HashMap<String, usize>,
    current: usize,
    /// The name of the current phase; `None` in a project without phases.
    current_name: Option<String>,
}

impl PhaseOrder {
    /// Resolves a manifest's phase section into comparable ordinals.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::CurrentPhaseNotInOrder`] when the current phase is
    /// not listed in the order. A manifest the loader validated cannot trip
    /// this; a hand-built section can.
    pub fn new(phases: &PhasesSection) -> Result<Self, EvalError> {
        // A project without phases: no `until:` can be compared,
        // and `inka check` rejects every one.
        if phases.is_empty() {
            return Ok(Self {
                ordinals: HashMap::new(),
                current: 0,
                current_name: None,
            });
        }
        let ordinals: HashMap<String, usize> = phases
            .order
            .iter()
            .enumerate()
            .map(|(ordinal, name)| (name.clone(), ordinal))
            .collect();
        let current =
            *ordinals
                .get(&phases.current)
                .ok_or_else(|| EvalError::CurrentPhaseNotInOrder {
                    current: phases.current.clone(),
                })?;
        Ok(Self {
            ordinals,
            current,
            current_name: Some(phases.current.clone()),
        })
    }

    /// The position of `phase` in the declared order, or `None` when it is
    /// not a declared phase.
    pub(crate) fn ordinal(&self, phase: &str) -> Option<usize> {
        self.ordinals.get(phase).copied()
    }

    /// The position of the current phase in the declared order, or `None`
    /// in a project without phases.
    pub(crate) fn current_ordinal(&self) -> Option<usize> {
        self.current_name.as_ref().map(|_| self.current)
    }

    /// The current phase, or `None` in a project without phases.
    pub(crate) fn current(&self) -> Option<&str> {
        self.current_name.as_deref()
    }

    /// Why a record whose own `until` names `until` is left out, or `None`
    /// when it still counts: the current phase is past the phase, or the
    /// phase cannot be placed — `phases` does not list it, as in a project
    /// without phases — and so cannot be shown not to have passed, as
    /// `fresh(p)` leaves out a record whose phase is not listed.
    pub(crate) fn past_own_until(&self, until: &str) -> Option<PastUntil> {
        let listed = match self.is_past(until) {
            Some(false) => return None,
            Some(true) => true,
            None => false,
        };
        Some(PastUntil {
            phase: until.to_owned(),
            current: self.current_name.clone(),
            listed,
        })
    }

    /// Whether the current phase is past `until`, or `None` when `until` is
    /// not a declared phase and therefore cannot be compared.
    fn is_past(&self, until: &str) -> Option<bool> {
        self.ordinals
            .get(until)
            .map(|&ordinal| self.current > ordinal)
    }
}

/// How one node stands under the counting rule ([`Counting`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    /// The acceptances that count meet every rule of the policy that
    /// applies to the node — with none, at least one counts — and nothing
    /// stops the node.
    Satisfied {
        /// Whose acceptances count, as judges are listed
        /// ([`crate::judge::judges_of`]).
        approvers: Vec<Judge>,
        /// Who gave each counted acceptance, as a review session is told
        /// apart: by name for an unsigned one, by its certificate for a
        /// signed one. Under a policy, only those every rule applying to
        /// the node keeps: one its filters leave out is no acceptance of
        /// the reviewer's under that rule.
        acceptors: Vec<crate::counting::Acceptor>,
    },
    /// A judgement against the node is in force: a hold.
    Stopped {
        /// Who stops it, as judges are listed.
        by: Vec<Judge>,
        /// What blame says of it, one reason per judgement.
        reasons: Vec<BlameReason>,
        /// The node's `until:`, when it has expired as well: a hold stops a
        /// node whatever its deadline, and once the hold is released no
        /// acceptance of the node would count.
        expired: Option<String>,
    },
    /// The node's `until:` has expired; no acceptance counts any more.
    Expired { until: String },
    /// Acceptances count, and nothing stops the node, but rules of the
    /// policy that apply to it are not met by them.
    Unmet {
        /// Whose acceptances count, as judges are listed.
        approvers: Vec<Judge>,
        /// Who gave each acceptance that every rule applying to the node
        /// keeps, as a review session is told apart.
        acceptors: Vec<crate::counting::Acceptor>,
        /// The headings of the rules not met, in the order of the file.
        rules: Vec<String>,
    },
    /// Acceptances exist, but only for earlier content.
    Stale { approvers: Vec<Judge> },
    /// No acceptance was ever given.
    Missing,
}

/// The rule the records of a project are counted by.
///
/// # Errors
///
/// Returns an [`EvalError`] when the rule cannot be prepared: a hand-built
/// view that cannot be hashed.
pub(crate) fn rule_of<'a>(
    view: &'a ArgumentView,
    phases: &'a PhaseOrder,
    policy: Option<&'a Policy>,
    records: &'a Records,
    evidence: &EvidenceSet,
) -> Result<Counting<'a>, EvalError> {
    let roles = Formality::of(policy, records).roles();
    Counting::new(view, records.on_nodes(), evidence, phases, policy, &roles)
}

/// The node's `until:` phase when it has expired, `None` when it has not or
/// the node carries no deadline. Hash-independent, so callers that cannot
/// compute a view hash can still judge it.
///
/// # Errors
///
/// Returns [`EvalError::UnknownUntilPhase`] when `until:` names a phase the
/// declared order does not list.
pub(crate) fn expired_deadline(
    node: &ViewNode,
    phases: &PhaseOrder,
) -> Result<Option<String>, EvalError> {
    let Some(deadline) = &node.deadline else {
        return Ok(None);
    };
    let expired = phases
        .is_past(&deadline.until)
        .ok_or_else(|| EvalError::UnknownUntilPhase {
            id: node.id.clone(),
            until: deadline.until.clone(),
        })?;
    Ok(expired.then(|| deadline.until.clone()))
}

/// A cause a node fails on its own, as blame reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "cause", rename_all = "snake_case")]
pub enum BlameReason {
    /// No record targets the node's current content or any earlier version.
    MissingAcceptance,
    /// Acceptances exist, but only for earlier content: `by` accepted an
    /// earlier version.
    ChangedSinceAccepted { by: Vec<Judge> },
    /// A hold that has not been released is in force on the node. `target`
    /// is where the hold was addressed, `<kind>:<id>`, which is another node
    /// when the hold reached this one through what it was placed on.
    /// `unmet` names, by their headings in canonical form, the `release`
    /// rules of the policy that the releases referring to the hold do not
    /// meet; it is left out when no release refers to it.
    OnHold {
        by: Judge,
        comment: String,
        target: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
        unmet: Vec<String>,
    },
    /// The node's `until:` has expired; no acceptance counts any more.
    UntilExpired { until: String },
    /// Acceptances count for the node, but a rule of the policy that applies
    /// to it is not met by them. `rule` is the rule's heading in canonical
    /// form, by which a rule is told apart.
    RuleNotMet { rule: String },
    /// The node is a counterclaim that nothing can defeat as the argument
    /// is written: it lists nothing, and no evidence it rests on fails. It
    /// stands, and stops the node it hangs from, whatever is recorded on it.
    DefeaterStanding,
    /// No loaded test evidence provides the bind's `test:` reference, in a
    /// project that imports test evidence.
    MissingEvidence { target: String },
    /// The project imports no test evidence, so nothing provides the bind's
    /// `test:` reference.
    NoEvidenceConfigured { target: String },
    /// Required executions reported `fail`.
    EvidenceFailed { cases: Vec<String> },
    /// Required executions were skipped, cancelled or reported no result.
    EvidenceIncomplete { cases: Vec<String> },
    /// veriq evidence is not evaluated yet.
    VeriqNotEvaluated,
}

impl fmt::Display for BlameReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlameReason::MissingAcceptance => {
                f.write_str("no acceptance covers the current content")
            }
            BlameReason::ChangedSinceAccepted { by: approvers } => write!(
                f,
                "changed since accepted: {} accepted an earlier version",
                crate::judge::list(approvers)
            ),
            BlameReason::OnHold {
                by,
                comment,
                target,
                unmet,
            } => {
                write!(f, "on hold by {by}, placed on {target}: {comment}")?;
                for rule in unmet {
                    write!(f, "; {}", release_not_met(rule))?;
                }
                Ok(())
            }
            BlameReason::UntilExpired { until } => write!(
                f,
                "acceptances no longer count: the current phase is past until:{until}"
            ),
            BlameReason::RuleNotMet { rule } => {
                write!(
                    f,
                    "the acceptances do not meet the rule `{rule}` of the policy"
                )
            }
            BlameReason::DefeaterStanding => f.write_str(
                "the counterclaim stands: it lists nothing that could defeat it, so it stops the \
                 node it hangs from",
            ),
            BlameReason::MissingEvidence { target } => {
                write!(f, "no imported test evidence provides `{target}`")
            }
            BlameReason::NoEvidenceConfigured { target } => write!(
                f,
                "the project imports no test evidence: nothing provides `{target}`"
            ),
            BlameReason::EvidenceFailed { cases } => {
                write!(f, "required executions failed: {}", cases.join(", "))
            }
            BlameReason::EvidenceIncomplete { cases } => write!(
                f,
                "required executions were skipped, cancelled or missing: {}",
                cases.join(", ")
            ),
            BlameReason::VeriqNotEvaluated => f.write_str("veriq evidence is not evaluated yet"),
        }
    }
}

/// One node that fails through its own cause, with every reason it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blame {
    /// The failing node's id.
    pub node: String,
    /// The failing node's mode, so the finding reads `<kind>:<id>`.
    pub mode: Mode,
    /// Every own cause the node fails on, in veto order.
    pub reasons: Vec<BlameReason>,
}

/// One node's verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeStatus {
    /// The node's id.
    pub id: String,
    /// The node's mode.
    pub mode: Mode,
    /// Whether the node is in a good state under the current records and
    /// phase: established, for a node of the pro side; defeated, for a
    /// node of the con side.
    pub established: bool,
}

/// A hold that has not been released, and where it stands in the current
/// argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HoldStanding {
    /// The identifier of the hold record, which a release names it by.
    pub id: String,
    /// Where the hold was addressed when it was recorded, `<kind>:<id>`.
    pub target: String,
    /// The hash of the local view it was placed on: the name the view is
    /// stored under beside the records.
    pub view_hash: ViewHash,
    /// Who placed it, and where.
    pub by: Judge,
    /// Why.
    pub comment: String,
    /// The tags its target carried when it was recorded: what a hold is
    /// found by. They play no part in where it is in force.
    pub tags: Vec<String>,
    /// The ids of the nodes the hold is in force on, in the view's order.
    pub in_force_on: Vec<String>,
    /// The ids of the recorded nodes at which a branch of the climb was
    /// lost: nodes that are gone, with no lister recorded above them.
    pub lost_at: Vec<String>,
    /// Whether the hold fails the overall result: it is in force on no node,
    /// or a branch was lost.
    pub fails: bool,
    /// The nodes of `in_force_on` that it stops nothing on, since the
    /// `hold` rules of the policy on them leave it out, in the view's
    /// order. Left out when there is none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out_on: Vec<LeftOutOn>,
    /// The `release` rules on it that the releases referring to it do not
    /// meet, by their headings in canonical form. Left out when no release
    /// refers to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmet: Vec<String>,
}

/// A node a hold is in force on and stops nothing on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOutOn {
    /// The id of the node.
    pub node: String,
    /// The `hold` rules on it that leave the hold out, by their headings in
    /// canonical form, in the order of the file.
    pub rules: Vec<String>,
}

/// Why the `until` of a record, the reservation of its reviewer, leaves it
/// out of what counts (`spec.md` → Evaluation semantics).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PastUntil {
    /// The phase the `until` of the record names.
    pub phase: String,
    /// The current phase of the project; `null` in a project without
    /// phases.
    pub current: Option<String>,
    /// Whether the `phases` of the policy lists the phase: when it does,
    /// the current phase is past it; when it does not, the phase cannot be
    /// placed, and the record is left out all the same.
    pub listed: bool,
}

/// A record left out of what counts: one the filters of a rule of the
/// policy leave out under that rule (`policy-language.md` → Filters) — an
/// acceptance on a node, a release of a hold in force, or a hold on a node
/// it is in force on — or an acceptance past its own `until`. It is listed
/// so that none is dropped silently.
///
/// A record is listed once for each node, or hold, it is left out on, with
/// every rule there that leaves it out. Another rule there may keep it, and
/// it counts under that one. An acceptance past its own `until` counts
/// under no rule, and is listed with its `until` and no rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct LeftOutRecord {
    /// The identifier of the record.
    pub id: String,
    /// What it states: an acceptance (`accept`, `resolved`, `dismiss`), a
    /// `release` or a `hold`.
    pub label: Label,
    /// Who recorded it, and where.
    pub by: Judge,
    /// Where it was addressed when it was recorded, `<kind>:<id>`.
    pub target: String,
    /// The node it is left out on, for an acceptance or a hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub node: Option<String>,
    /// The identifier of the hold it refers to, for a release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub hold: Option<String>,
    /// The rules there that leave it out, in the order of the file, each
    /// with the filters it does not pass. Empty for an acceptance past its
    /// own `until`.
    pub rules: Vec<LeftOut>,
    /// Why its own `until` leaves it out, for an acceptance past it; left
    /// out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub until: Option<PastUntil>,
}

/// What is said of a record its own `until` leaves out, as every front end
/// words it: the phase it names, and the current phase it is read against.
#[must_use]
pub fn past_own_until(until: &PastUntil) -> String {
    let phase = &until.phase;
    match (&until.current, until.listed) {
        (Some(current), true) => {
            format!("left out by its own until:{phase}: the current phase `{current}` is past it")
        }
        (Some(current), false) => format!(
            "left out by its own until:{phase}: the `phases` of the policy does not list \
             it, and the current phase is `{current}`"
        ),
        (None, _) => {
            format!("left out by its own until:{phase}: the project has no phases")
        }
    }
}

/// How many records the filters of the policy leave out, as every front
/// end says it; `inka eval` and `inka review` add that `--verbose` lists
/// them.
#[must_use]
pub fn left_out_count(count: usize) -> String {
    format!("records left out by the policy: {count}")
}

/// One record left out, as every front end words it: what it is, who made
/// it and where, the node it is left out on or the hold it refers to, and
/// each rule there that leaves it out with the filters it does not pass, as
/// in `` accept by ? bob in inka review on cell: left out by the rule
/// `accept fiat *` of the policy: not frontend(browser), signed ``. An
/// acceptance past its own `until` says that instead ([`past_own_until`]).
#[must_use]
pub fn left_out_entry(record: &LeftOutRecord) -> String {
    let place = match (&record.node, &record.hold) {
        (_, Some(hold)) => format!("of hold {hold}"),
        (Some(node), None) => format!("on {node}"),
        (None, None) => format!("on {}", record.target),
    };
    let rules: Vec<String> = record
        .until
        .iter()
        .map(past_own_until)
        .chain(record.rules.iter().map(|rule| {
            format!(
                "left out by the rule `{}` of the policy: not {}",
                rule.rule,
                rule.filters.join(", ")
            )
        }))
        .collect();
    format!(
        "{} by {} {place}: {}",
        record.label.name(),
        record.by,
        rules.join("; ")
    )
}

/// What is said of a `release` rule that the releases of a hold do not
/// meet, by its heading: the words `inka eval`, `inka review` and the page
/// share.
#[must_use]
pub fn release_not_met(rule: &str) -> String {
    format!("the releases do not meet the rule `{rule}` of the policy")
}

/// What is said of a `hold` rule that leaves a hold out on a node, by its
/// heading.
#[must_use]
pub fn left_out_by(rule: &str) -> String {
    format!("left out by the rule `{rule}` of the policy: it stops nothing here")
}

/// Why a hold that fails the overall result does, `lost_at` being where its
/// climb was lost: the words every front end gives.
#[must_use]
pub fn why_a_hold_fails(lost_at: &[String]) -> String {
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

/// What `inka eval` says of an evaluation that is not clean, a line each,
/// in its order and its words: how many nodes are established, what the
/// policy it was made under lacks to be formal, the blame, and the holds
/// that fail the overall result. The holds in force and the records the
/// policy leaves out, which fail nothing by themselves, are not among
/// them.
#[must_use]
pub fn not_established_lines(evaluation: &Evaluation) -> Vec<String> {
    let mut lines = vec![format!(
        "established {}/{}",
        evaluation.established_count(),
        evaluation.total()
    )];
    if let Some(not_formal) = &evaluation.policy_not_formal {
        lines.extend(crate::policy::formal::not_formal_lines(not_formal));
    }
    if !evaluation.blame.is_empty() {
        lines.push("blame:".to_owned());
        for blame in &evaluation.blame {
            for reason in &blame.reasons {
                lines.push(format!("  {}:{}: {reason}", blame.mode.name(), blame.node));
            }
        }
    }
    let failing: Vec<&HoldStanding> = evaluation.holds.iter().filter(|hold| hold.fails).collect();
    if !failing.is_empty() {
        lines.push("holds that fail the overall result:".to_owned());
        for hold in failing {
            let why = why_a_hold_fails(&hold.lost_at);
            lines.push(format!("  {} on {}: {why}", hold.id, hold.target));
        }
    }
    lines
}

/// The whole argument, evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evaluation {
    /// Every node's verdict, in the view's sorted block-ID order.
    pub nodes: Vec<NodeStatus>,
    /// Every node failing through its own cause, in the same order.
    pub blame: Vec<Blame>,
    /// Every hold that has not been released, in record order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<HoldStanding>,
    /// Every record the filters of the policy leave out somewhere: the
    /// acceptances and the holds on each node, in the view's order, then
    /// the releases of the holds in force, in record order. Empty without
    /// a policy.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOutRecord>,
    /// What the version of the policy in the file lacks to be formal
    /// (`policy-language.md` → Reviewing the policy): the evaluation is
    /// computed with it all the same, and the argument is not established
    /// while it is there. `None` when the version is formal, and without a
    /// policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_not_formal: Option<NotFormal>,
    /// The holds in force on parts of the version of the policy in the
    /// file, when it is formal: a version that was formal when a hold was
    /// written stays formal, and the hold is reported. They keep the
    /// versions that would replace it from being formal, and do not fail
    /// the evaluation. Empty while the version is not formal, whose holds
    /// are in [`Evaluation::policy_not_formal`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub policy_holds: Vec<PartHold>,
}

impl Evaluation {
    /// How many nodes are established.
    #[must_use]
    pub fn established_count(&self) -> usize {
        self.nodes.iter().filter(|node| node.established).count()
    }

    /// How many nodes the argument has.
    #[must_use]
    pub fn total(&self) -> usize {
        self.nodes.len()
    }

    /// Whether every node is established, no hold fails the overall
    /// result, and the policy in the file is formal: a hold that is in
    /// force on no node stops no node, and the argument is not established
    /// while it is unreleased; nor is it under a policy that is not
    /// accepted, whatever its nodes say.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.nodes.iter().all(|node| node.established)
            && !self.holds.iter().any(|hold| hold.fails)
            && self.policy_not_formal.is_none()
    }
}

/// A reason evaluation could not run at all.
///
/// These are failures of the inputs, not verdicts about the argument: a
/// verdict — however bad — is an [`Evaluation`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvalError {
    #[error("`current {current}` of the policy names a phase its `phases` does not list")]
    CurrentPhaseNotInOrder { current: String },
    #[error("`{id}` names until:{until}, which the `phases` of the policy does not list")]
    UnknownUntilPhase { id: String, until: String },
    #[error("a rule of the policy names the phase `{phase}`, which its `phases` does not list")]
    UnknownPolicyPhase { phase: String },
    #[error(transparent)]
    LocalView(#[from] LocalViewError),
    #[error("the argument graph has a cycle; run `inka check` first")]
    Cycle,
}

/// Evaluates a whole argument against the records of its project, by the
/// rule of [`crate::counting`], under which an acceptance is matched by kind
/// and hash and a hold is in force until it is released.
///
/// `policy` is the policy of a project that names one: the
/// acceptances that count for a node must then meet every rule of it that
/// applies to the node. With `None`, or no rule applying, one acceptance
/// from anyone is enough. The roles of a reviewer are read from the formal
/// version of the policy their record names, and while the version in the
/// file is not formal the evaluation says what it lacks
/// ([`Evaluation::policy_not_formal`]).
///
/// Nodes are judged leaves first, so every parent reads settled verdicts.
/// The result carries every node's verdict and the blame list; the caller
/// decides how bad a verdict is (the CLI maps a non-clean evaluation to a
/// non-zero exit status).
///
/// # Errors
///
/// Returns an [`EvalError`] when the current phase or a node's `until:` phase
/// is not in the declared order, when the view is not a DAG, or when a
/// hand-built view names a node it does not define. A view projected from a
/// checked project only trips the phase errors.
pub fn evaluate(
    view: &ArgumentView,
    phases: &PhasesSection,
    policy: Option<&Policy>,
    records: &Records,
    evidence: &EvidenceSet,
) -> Result<Evaluation, EvalError> {
    let order = PhaseOrder::new(phases)?;
    let formality = Formality::of(policy, records);
    let rule = Counting::new(
        view,
        records.on_nodes(),
        evidence,
        &order,
        policy,
        &formality.roles(),
    )?;
    let mut evaluation = evaluate_by(view, &order, evidence, &rule)?;
    evaluation.policy_not_formal = formality.not_formal().cloned();
    if evaluation.policy_not_formal.is_none() {
        evaluation.policy_holds = formality.holds().to_vec();
    }
    Ok(evaluation)
}

/// The evaluation itself, whatever rule the records are counted by.
fn evaluate_by(
    view: &ArgumentView,
    order: &PhaseOrder,
    evidence: &EvidenceSet,
    rule: &Counting<'_>,
) -> Result<Evaluation, EvalError> {
    let index_of: HashMap<&str, usize> = view
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.as_str(), index))
        .collect();
    let (parents_of, mut pending_children) = dependencies(view, &index_of);

    let mut queue: VecDeque<usize> = pending_children
        .iter()
        .enumerate()
        .filter(|&(_, &pending)| pending == 0)
        .map(|(index, _)| index)
        .collect();

    let mut established: Vec<Option<bool>> = vec![None; view.nodes.len()];
    let mut reasons: Vec<Vec<BlameReason>> = vec![Vec::new(); view.nodes.len()];
    let mut left_out: Vec<Vec<LeftOutRecord>> = vec![Vec::new(); view.nodes.len()];
    while let Some(index) = queue.pop_front() {
        let node = &view.nodes[index];
        let own = judge(view, node, rule, order, evidence)?;
        if let Some(hash) = own.hash {
            left_out[index] = rule.acceptances_left_out(node, hash);
        }
        left_out[index].extend(rule.holds_left_out(node));
        let listed: Vec<bool> = listed(node)
            .map(|id| {
                index_of
                    .get(id)
                    .is_some_and(|&listed| established[listed] == Some(true))
            })
            .collect();
        let (good, own_reasons) = good_state(node.side, own, &listed);
        established[index] = Some(good);
        reasons[index] = own_reasons;
        for &parent in &parents_of[index] {
            pending_children[parent] -= 1;
            if pending_children[parent] == 0 {
                queue.push_back(parent);
            }
        }
    }
    if established.iter().any(Option::is_none) {
        return Err(EvalError::Cycle);
    }
    let mut left_out: Vec<LeftOutRecord> = left_out.into_iter().flatten().collect();
    left_out.extend(rule.releases_left_out());
    let mut evaluation = assemble(view, &established, reasons, rule.holds());
    evaluation.left_out = left_out;
    Ok(evaluation)
}

/// What a node says of itself, before what it lists is asked.
struct Own {
    /// The judgement on the node itself: an acceptance that counts, and
    /// nothing in force against it.
    judgement: bool,
    /// Why the judgement fails, when it does.
    reasons: Vec<BlameReason>,
    /// The evidence the node rests on; `None` for a node that is not a bind.
    evidence: Option<EvidenceVerdict>,
    /// The view hash the judgement was made on; `None` when the node has
    /// none, and no acceptance is matched.
    hash: Option<ViewHash>,
}

/// The evidence of a bind, as the one more thing the bind lists.
struct EvidenceVerdict {
    /// Every required execution passed.
    matches: bool,
    /// A required execution reported a failure: the evidence was run and
    /// says no, which is more than not saying yes.
    fails: bool,
    /// What blame says of evidence that does not match.
    reasons: Vec<BlameReason>,
    /// The evidence is not there: not imported, or not evaluated. A
    /// counterclaim that rests on it can still be defeated — by its
    /// evidence once it is there, or by a dismissal — so it is
    /// not one that nothing could defeat.
    not_there: bool,
}

/// The ids a node lists, supporters and defeaters alike.
fn listed(node: &ViewNode) -> impl Iterator<Item = &str> {
    node.children
        .iter()
        .map(String::as_str)
        .chain(node.defeaters.iter().map(|entry| entry.id.as_str()))
}

/// The one rule that decides whether a node is in a good state — established
/// on the pro side, defeated on the con side — with the causes the
/// node carries itself:
///
/// ```text
/// good state = the judgement on the node itself ∧ the condition on what it lists
/// ```
///
/// `listed` is the state of each node it lists, supporters and defeaters
/// alike. The condition is an *and* on the pro side: every one in a good
/// state, and a bind's evidence matching. It is an *or* on the con
/// side: one of them in a good state, or a bind's evidence failing. The
/// evidence of a bind is one more thing the bind lists, on either side; what
/// else a bind comes to rest on enters the same way.
///
/// A node on neither side — no objective reaches it — is judged as a claim.
fn good_state(side: Option<Side>, own: Own, listed: &[bool]) -> (bool, Vec<BlameReason>) {
    let mut reasons = own.reasons;
    let condition = if side == Some(Side::Con) {
        let evidence_fails = own.evidence.as_ref().is_some_and(|evidence| evidence.fails);
        let evidence_not_there = own
            .evidence
            .as_ref()
            .is_some_and(|evidence| evidence.not_there);
        let one_is_enough = listed.contains(&true) || evidence_fails;
        // An or over nothing fails. That is the counterclaim's own cause,
        // not one of a node it lists: there is none. A bind whose evidence
        // is not there is not such a counterclaim: why its evidence is not
        // there is among its reasons already, and a dismissal or the
        // evidence can still defeat it.
        if !one_is_enough && listed.is_empty() && !evidence_not_there {
            reasons.push(BlameReason::DefeaterStanding);
        }
        // Evidence that does not match is no fault of a counterclaim.
        one_is_enough
    } else {
        let evidence_matches = match own.evidence {
            Some(evidence) => {
                reasons.extend(evidence.reasons);
                evidence.matches
            }
            None => true,
        };
        listed.iter().all(|&good| good) && evidence_matches
    };
    (own.judgement && condition, reasons)
}

/// The reverse adjacency and per-node dependency counts Kahn's algorithm
/// consumes, so a node is judged only after every node it lists.
///
/// Both are read from each node's own lists — the same lists the judgement
/// walks — so evaluation never assumes `view.edges` agrees with it.
/// A child id the view does not define can only appear in a hand-built view;
/// the judging pass reports it through [`LocalView::of_node`] rather than
/// panicking here.
fn dependencies(
    view: &ArgumentView,
    index_of: &HashMap<&str, usize>,
) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut parents_of: Vec<Vec<usize>> = vec![Vec::new(); view.nodes.len()];
    let mut pending_children: Vec<usize> = vec![0; view.nodes.len()];
    for (parent, node) in view.nodes.iter().enumerate() {
        for child in listed(node) {
            if let Some(&child_index) = index_of.get(child) {
                parents_of[child_index].push(parent);
                pending_children[parent] += 1;
            }
        }
    }
    (parents_of, pending_children)
}

/// Folds the per-node verdicts and reasons into the evaluation, keeping the
/// view's sorted block-ID order in both lists.
fn assemble(
    view: &ArgumentView,
    established: &[Option<bool>],
    reasons: Vec<Vec<BlameReason>>,
    holds: Vec<HoldStanding>,
) -> Evaluation {
    let nodes = view
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| NodeStatus {
            id: node.id.clone(),
            mode: node.mode,
            established: established[index] == Some(true),
        })
        .collect();
    let blame = view
        .nodes
        .iter()
        .zip(reasons)
        .filter(|(_, reasons)| !reasons.is_empty())
        .map(|(node, reasons)| Blame {
            node: node.id.clone(),
            mode: node.mode,
            reasons,
        })
        .collect();
    Evaluation {
        nodes,
        blame,
        holds,
        left_out: Vec::new(),
        policy_not_formal: None,
        policy_holds: Vec::new(),
    }
}

/// Judges one node's own cause: whether its acceptance is satisfied, and the
/// blame reasons it carries itself.
///
/// A bind is judged by [`judge_bind`]: its view hash depends on the imported
/// evidence, and its verdict folds the evidence outcome in.
fn judge(
    view: &ArgumentView,
    node: &ViewNode,
    rule: &Counting<'_>,
    phases: &PhaseOrder,
    evidence: &EvidenceSet,
) -> Result<Own, EvalError> {
    if node.mode == Mode::Bind {
        return judge_bind(view, node, rule, phases, evidence);
    }

    let current_hash = LocalView::of_node(view, node, None)?.view_hash();
    let (judgement, reasons) = acceptance_verdict(rule.standing(node, current_hash)?);
    Ok(Own {
        judgement,
        reasons,
        evidence: None,
        hash: Some(current_hash),
    })
}

/// Judges a bind: its acceptance, and apart from it the evidence it rests on,
/// which [`good_state`] reads as one more thing the bind lists.
///
/// Without imported evidence for the `test:` reference there is no interface
/// hash, so no current view hash and no record-based judgement. The `until:`
/// deadline needs no hash, so it is still judged: an expired bind is reported
/// as both expired and missing its evidence, and an unknown `until:` phase
/// fails loudly whether or not the evidence has been delivered. veriq
/// references stay unevaluated.
///
/// In a project such a bind has a hash all the same, made with
/// its reference ([`LocalView::bind_without_evidence`]), so what is recorded
/// on it is read: the holds in force on it, and a dismissal. A bind of the
/// con side dismissed on that text, with no hold in force on it, is
/// defeated, as one whose test fails is with a resolved; nothing else is
/// said of an acceptance, since none can be recorded on it.
fn judge_bind(
    view: &ArgumentView,
    node: &ViewNode,
    rule: &Counting<'_>,
    phases: &PhaseOrder,
    evidence: &EvidenceSet,
) -> Result<Own, EvalError> {
    // Evidence that was not read neither matches nor fails; why is already
    // among the reasons of the judgement, which has no hash to be made on.
    let unread = |reasons| Own {
        judgement: false,
        reasons,
        evidence: Some(EvidenceVerdict {
            matches: false,
            fails: false,
            reasons: Vec::new(),
            not_there: true,
        }),
        hash: None,
    };
    let Some(reference) = node.evidence.as_ref() else {
        // Projection always carries a bind's evidence reference; a hand-built
        // view without one cannot be hashed, which is already an error.
        return Err(LocalViewError::MissingInterfaceHash {
            id: node.id.clone(),
        }
        .into());
    };
    let delivered = match reference.kind {
        EvidenceKind::Veriq => None,
        EvidenceKind::Test => evidence.get(&reference.target),
    };
    if delivered.is_none() {
        return without_evidence(view, node, reference, evidence, rule);
    }
    match reference.kind {
        EvidenceKind::Veriq => {
            let mut reasons = rule.without_hash(node);
            reasons.push(BlameReason::VeriqNotEvaluated);
            Ok(unread(reasons))
        }
        EvidenceKind::Test => {
            let Some(test) = evidence.get(&reference.target) else {
                let mut reasons = rule.without_hash(node);
                if let Some(until) = expired_deadline(node, phases)? {
                    reasons.push(BlameReason::UntilExpired { until });
                }
                reasons.push(missing(evidence, &reference.target));
                return Ok(unread(reasons));
            };
            let current_hash =
                LocalView::of_node(view, node, Some(test.interface_hash))?.view_hash();
            let (judgement, reasons) = acceptance_verdict(rule.standing(node, current_hash)?);
            let evidence_blame = evidence_reasons(test);
            Ok(Own {
                judgement,
                reasons,
                evidence: Some(EvidenceVerdict {
                    matches: evidence_blame.is_empty(),
                    fails: evidence_blame
                        .iter()
                        .any(|reason| matches!(reason, BlameReason::EvidenceFailed { .. })),
                    reasons: evidence_blame,
                    not_there: false,
                }),
                hash: Some(current_hash),
            })
        }
    }
}

/// Why no evidence provides the test `target`: the project imports none, or
/// what it imports lacks the test.
fn missing(evidence: &EvidenceSet, target: &str) -> BlameReason {
    let target = target.to_owned();
    if evidence.configured() {
        BlameReason::MissingEvidence { target }
    } else {
        BlameReason::NoEvidenceConfigured { target }
    }
}

/// [`judge_bind`] for a bind of a project whose evidence is not
/// imported: judged on the hash made with its reference. Its reasons are the
/// holds in force on it, a deadline that has passed, then the evidence. A
/// bind on veriq evidence too: it takes records, so past its deadline a
/// dismissal of it no longer counts, and the deadline is said before the
/// evidence, as the queue says it.
fn without_evidence(
    view: &ArgumentView,
    node: &ViewNode,
    reference: &crate::view::Evidence,
    evidence: &EvidenceSet,
    rule: &Counting<'_>,
) -> Result<Own, EvalError> {
    let hash = LocalView::of_node(view, node, None)?.view_hash();
    let veriq = reference.kind == EvidenceKind::Veriq;
    let (dismissed, mut reasons) = match rule.standing(node, hash)? {
        Standing::Satisfied { .. } => (true, Vec::new()),
        Standing::Stopped {
            mut reasons,
            expired,
            ..
        } => {
            if let Some(until) = expired {
                reasons.push(BlameReason::UntilExpired { until });
            }
            (false, reasons)
        }
        Standing::Expired { until } => (false, vec![BlameReason::UntilExpired { until }]),
        Standing::Unmet { rules, .. } => (false, not_met(rules)),
        Standing::Stale { .. } | Standing::Missing => (false, Vec::new()),
    };
    // A dismissal that counts sets the evidence aside: the bind is blamed
    // for none, as a con-side bind whose test fails is not.
    if !dismissed {
        reasons.push(if veriq {
            BlameReason::VeriqNotEvaluated
        } else {
            missing(evidence, &reference.target)
        });
    }
    Ok(Own {
        judgement: dismissed,
        reasons,
        // Not read, so it neither matches nor fails; dismissed, it stands
        // for evidence that fails, which defeats a counterclaim.
        evidence: Some(EvidenceVerdict {
            matches: false,
            fails: dismissed,
            reasons: Vec::new(),
            not_there: true,
        }),
        hash: Some(hash),
    })
}

/// Folds nonpass executions into blame: failures and skipped/cancelled/
/// missing results are distinct causes, reported together when both occur.
/// An empty result means every execution passed, which is the bind's
/// evidence verdict; the match is exhaustive so a new outcome cannot leave
/// a bind unestablished without a reason.
fn evidence_reasons(test: &TestEvidence) -> Vec<BlameReason> {
    let mut failed = Vec::new();
    let mut incomplete = Vec::new();
    for execution in &test.executions {
        match execution.outcome {
            Some(Outcome::Pass) => {}
            Some(Outcome::Fail) => failed.push(execution.case.clone()),
            None | Some(Outcome::Skip | Outcome::Cancelled) => {
                incomplete.push(execution.case.clone());
            }
        }
    }
    let mut reasons = Vec::new();
    if !failed.is_empty() {
        reasons.push(BlameReason::EvidenceFailed { cases: failed });
    }
    if !incomplete.is_empty() {
        reasons.push(BlameReason::EvidenceIncomplete { cases: incomplete });
    }
    reasons
}

/// Maps a standing onto the shared (satisfied, blame) shape.
fn acceptance_verdict(standing: Standing) -> (bool, Vec<BlameReason>) {
    match standing {
        Standing::Satisfied { .. } => (true, Vec::new()),
        Standing::Stopped { reasons, .. } => (false, reasons),
        Standing::Expired { until } => (false, vec![BlameReason::UntilExpired { until }]),
        Standing::Stale { approvers } => (
            false,
            vec![BlameReason::ChangedSinceAccepted { by: approvers }],
        ),
        Standing::Missing => (false, vec![BlameReason::MissingAcceptance]),
        Standing::Unmet { rules, .. } => (false, not_met(rules)),
    }
}

/// What blame says of the rules of the policy a node's acceptances do not
/// meet: one reason per rule, in the order of the file.
fn not_met(rules: Vec<String>) -> Vec<BlameReason> {
    rules
        .into_iter()
        .map(|rule| BlameReason::RuleNotMet { rule })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unsigned judge, as the records of these tests are made.
    fn unsigned(reviewer: &str) -> crate::judge::Judge {
        crate::judge::Judge {
            reviewer: reviewer.to_owned(),
            display_name: None,
            frontend: crate::record::node::Frontend::Review,
        }
    }

    use crate::graph::EdgeKind;
    use crate::record::Target;
    use crate::record::node::{Frontend, Label, NodeFields, Record};
    use crate::view::{Deadline, Evidence, EvidenceKind, NodeComments, ViewEdge};

    fn phases(current: &str) -> PhasesSection {
        PhasesSection {
            order: vec!["M1".to_owned(), "M2".to_owned(), "M3".to_owned()],
            current: current.to_owned(),
        }
    }

    fn node(id: &str, mode: Mode, description: &str, children: &[&str]) -> ViewNode {
        ViewNode {
            id: id.to_owned(),
            mode,
            namespace: "test".to_owned(),
            file: String::new(),
            description: description.to_owned(),
            tags: Vec::new(),
            evidence: match mode {
                Mode::Bind => Some(Evidence {
                    kind: EvidenceKind::Test,
                    target: "tests/x.rs".to_owned(),
                }),
                _ => None,
            },
            deadline: None,
            children: children.iter().map(|&child| child.to_owned()).collect(),
            defeaters: Vec::new(),
            side: Some(Side::Pro),
            comments: NodeComments::default(),
            references: Vec::new(),
        }
    }

    /// Assembles a view from nodes, deriving edges the way projection does.
    fn view(nodes: Vec<ViewNode>) -> ArgumentView {
        let edges = nodes
            .iter()
            .flat_map(|parent| {
                parent.children.iter().map(|child| ViewEdge {
                    parent: parent.id.clone(),
                    child: child.clone(),
                    kind: EdgeKind::Supporter,
                })
            })
            .collect();
        let roots = nodes
            .iter()
            .filter(|candidate| {
                candidate.mode == Mode::Objective
                    && !nodes
                        .iter()
                        .any(|other| other.children.contains(&candidate.id))
            })
            .map(|root| root.id.clone())
            .collect();
        ArgumentView {
            nodes,
            edges,
            roots,
            declared_at: std::collections::BTreeMap::new(),
            items: Vec::new(),
        }
    }

    /// The current view hash of one node, as evaluation recomputes it.
    fn hash_of(view: &ArgumentView, id: &str) -> ViewHash {
        let node = view.node(id).expect("the fixture defines the node");
        LocalView::of_node(view, node, None)
            .expect("test nodes are hashable")
            .view_hash()
    }

    fn record(
        kind: Mode,
        id: &str,
        hash: ViewHash,
        approver: &str,
        label: Label,
        comment: Option<&str>,
    ) -> Record {
        Record::new(NodeFields {
            target: Target::new(kind, id).expect("a valid target"),
            view_hash: hash,
            side: Side::Pro,
            label,
            comment: comment.map(str::to_owned),
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            reviewer: approver.to_owned(),
            timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            phase: Some("M1".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        })
        .expect("a valid record")
    }

    fn accept(kind: Mode, id: &str, hash: ViewHash, approver: &str) -> Record {
        record(kind, id, hash, approver, Label::Accept, None)
    }

    /// Evaluates `view` against `records`.
    fn evaluate(
        view: &ArgumentView,
        phases: &PhasesSection,
        records: &[Record],
        evidence: &EvidenceSet,
    ) -> Result<Evaluation, EvalError> {
        super::evaluate(
            view,
            phases,
            None,
            &Records::on_nodes_of(records.to_vec()),
            evidence,
        )
    }

    /// objective root → structure branch → fiat leaf.
    fn chain() -> ArgumentView {
        view(vec![
            node("branch", Mode::Structure, "the branch claim", &["leaf"]),
            node("leaf", Mode::Fiat, "taken as given", &[]),
            node("root", Mode::Objective, "the root claim", &["branch"]),
        ])
    }

    /// One acceptance per node, bound to the current hashes of `view`.
    fn accept_all(view: &ArgumentView) -> Vec<Record> {
        view.nodes
            .iter()
            .map(|node| accept(node.mode, &node.id, hash_of(view, &node.id), "iwata"))
            .collect()
    }

    fn established_ids(evaluation: &Evaluation) -> Vec<&str> {
        evaluation
            .nodes
            .iter()
            .filter(|node| node.established)
            .map(|node| node.id.as_str())
            .collect()
    }

    fn blamed_ids(evaluation: &Evaluation) -> Vec<&str> {
        evaluation
            .blame
            .iter()
            .map(|blame| blame.node.as_str())
            .collect()
    }

    #[test]
    fn a_fully_accepted_argument_is_clean() {
        // Arrange
        let view = chain();
        let records = accept_all(&view);

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the fixpoint reaches the objective and nothing is blamed.
        assert!(evaluation.is_clean());
        assert_eq!(evaluation.established_count(), 3);
        assert_eq!(evaluation.blame, []);
    }

    #[test]
    fn a_missing_acceptance_blames_only_the_node_itself() {
        // Arrange: everyone accepted except the leaf.
        let view = chain();
        let records: Vec<Record> = accept_all(&view)
            .into_iter()
            .filter(|record| record.target().id() != "leaf")
            .collect();

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the ancestors fail only through the leaf, so only the leaf
        // is blamed — and its reason is its own.
        assert_eq!(established_ids(&evaluation), Vec::<&str>::new());
        assert_eq!(blamed_ids(&evaluation), ["leaf"]);
        assert_eq!(
            evaluation.blame[0].reasons,
            [BlameReason::MissingAcceptance]
        );
    }

    #[test]
    fn editing_a_leaf_blames_the_leaf_and_its_direct_parent_only() {
        // Arrange: acceptances were granted against the original wording…
        let before = chain();
        let records = accept_all(&before);
        // …and then the leaf's contract changed.
        let after = view(vec![
            node("branch", Mode::Structure, "the branch claim", &["leaf"]),
            node("leaf", Mode::Fiat, "taken as given, but edited", &[]),
            node("root", Mode::Objective, "the root claim", &["branch"]),
        ]);

        // Act
        let evaluation = evaluate(&after, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the leaf and its direct parent are stale; the grandparent's
        // hash covers only its own children's text, so it stays satisfied and
        // is not blamed — the most important sanity check of local hashing.
        assert_eq!(blamed_ids(&evaluation), ["branch", "leaf"]);
        assert!(evaluation.blame.iter().all(|blame| blame.reasons
            == [BlameReason::ChangedSinceAccepted {
                by: vec![unsigned("iwata")],
            }]));
        assert_eq!(established_ids(&evaluation), Vec::<&str>::new());
    }

    #[test]
    fn an_expired_until_discounts_even_current_acceptances() {
        // Arrange: the leaf was accepted toward M2, and the project moved on.
        // A post-deadline acceptance is the same record set — an acceptance on the
        // current hash — and must not count either.
        let mut nodes = vec![
            node("leaf", Mode::Fiat, "holds until the freeze", &[]),
            node("root", Mode::Objective, "the root claim", &["leaf"]),
        ];
        nodes[0].deadline = Some(Deadline {
            until: "M2".to_owned(),
            promote: None,
        });
        let view = view(nodes);
        let records = accept_all(&view);

        // Act
        let at_m2 = evaluate(&view, &phases("M2"), &records, &EvidenceSet::default())
            .expect("evaluation runs");
        let at_m3 = evaluate(&view, &phases("M3"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: valid at the deadline, hard-expired one phase later.
        assert!(at_m2.is_clean());
        assert_eq!(blamed_ids(&at_m3), ["leaf"]);
        assert_eq!(
            at_m3.blame[0].reasons,
            [BlameReason::UntilExpired {
                until: "M2".to_owned(),
            }]
        );
    }

    #[test]
    fn a_test_bind_without_imported_evidence_is_blamed_for_the_evidence_it_lacks_or_for_none_imported()
     {
        // Arrange
        let view = view(vec![
            node("root", Mode::Objective, "the root claim", &["tested"]),
            node("tested", Mode::Bind, "checked in CI", &[]),
        ]);
        let reasons_with = |evidence: &EvidenceSet| -> Vec<BlameReason> {
            // No records at all — the missing-evidence lookup returns before
            // acceptance checking.
            let evaluation =
                evaluate(&view, &phases("M1"), &[], evidence).expect("evaluation runs");
            evaluation
                .blame
                .into_iter()
                .find(|blame| blame.node == "tested")
                .expect("the bind is blamed")
                .reasons
        };

        // Act & Assert: evidence that lacks the test, and none imported.
        assert_eq!(
            reasons_with(&EvidenceSet::configured_without_tests()),
            [BlameReason::MissingEvidence {
                target: "tests/x.rs".to_owned()
            }]
        );
        let none = reasons_with(&EvidenceSet::default());
        assert_eq!(
            none,
            [BlameReason::NoEvidenceConfigured {
                target: "tests/x.rs".to_owned()
            }]
        );
        assert_eq!(
            none[0].to_string(),
            "the project imports no test evidence: nothing provides `tests/x.rs`"
        );
        let evaluation =
            evaluate(&view, &phases("M1"), &[], &EvidenceSet::default()).expect("evaluation runs");
        assert!(
            !evaluation
                .nodes
                .iter()
                .find(|node| node.id == "tested")
                .expect("the bind has a verdict")
                .established
        );
    }

    #[test]
    fn an_not_accepted_objective_is_blamed_itself() {
        // Arrange: the children are all established; only the root is bare.
        let view = chain();
        let records: Vec<Record> = accept_all(&view)
            .into_iter()
            .filter(|record| record.target().id() != "root")
            .collect();

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the root's wording is agreed like any other contract.
        assert_eq!(blamed_ids(&evaluation), ["root"]);
        assert_eq!(
            evaluation.blame[0].reasons,
            [BlameReason::MissingAcceptance]
        );
        assert_eq!(established_ids(&evaluation), ["branch", "leaf"]);
    }

    #[test]
    fn an_acceptance_under_the_wrong_kind_does_not_count_and_is_not_stale() {
        // Arrange: the record targets `fiat:branch`, but `branch` is a
        // structure — re-moding a block stops old acceptances from matching.
        let view = chain();
        let mut records: Vec<Record> = accept_all(&view)
            .into_iter()
            .filter(|record| record.target().id() != "branch")
            .collect();
        records.push(accept(
            Mode::Fiat,
            "branch",
            hash_of(&view, "branch"),
            "iwata",
        ));

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: a kind mismatch is a different target entirely, so the node
        // reads as missing, not stale.
        assert_eq!(blamed_ids(&evaluation), ["branch"]);
        assert_eq!(
            evaluation.blame[0].reasons,
            [BlameReason::MissingAcceptance]
        );
    }

    #[test]
    fn a_test_bind_without_evidence_is_still_judged_against_its_deadline() {
        // Arrange: the bind's evidence has not been delivered, and its
        // `until:` is already behind the project.
        let mut nodes = vec![
            node("root", Mode::Objective, "the root claim", &["tested"]),
            node("tested", Mode::Bind, "checked in CI", &[]),
        ];
        nodes[1].deadline = Some(Deadline {
            until: "M2".to_owned(),
            promote: None,
        });
        let view = view(nodes);

        // Act
        let evaluation =
            evaluate(&view, &phases("M3"), &[], &EvidenceSet::default()).expect("evaluation runs");

        // Assert: both hash-independent causes are reported, expiry first as
        // in the evidence-present path.
        let tested = evaluation
            .blame
            .iter()
            .find(|blame| blame.node == "tested")
            .expect("the bind is blamed");
        assert_eq!(
            tested.reasons,
            [
                BlameReason::UntilExpired {
                    until: "M2".to_owned(),
                },
                BlameReason::NoEvidenceConfigured {
                    target: "tests/x.rs".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_test_bind_without_evidence_fails_loudly_on_an_unknown_until_phase() {
        // Arrange: the error must not wait for the evidence to arrive.
        let mut nodes = vec![node("tested", Mode::Bind, "checked in CI", &[])];
        nodes[0].deadline = Some(Deadline {
            until: "FM".to_owned(),
            promote: None,
        });
        let view = view(nodes);

        // Act
        let error = evaluate(&view, &phases("M1"), &[], &EvidenceSet::default())
            .expect_err("FM is not a phase");

        // Assert
        assert_eq!(
            error,
            EvalError::UnknownUntilPhase {
                id: "tested".to_owned(),
                until: "FM".to_owned(),
            }
        );
    }

    #[test]
    fn an_unknown_until_phase_fails_loudly() {
        // Arrange
        let mut nodes = vec![node("leaf", Mode::Fiat, "taken as given", &[])];
        nodes[0].deadline = Some(Deadline {
            until: "FM".to_owned(),
            promote: None,
        });
        let view = view(nodes);

        // Act
        let error = evaluate(&view, &phases("M1"), &[], &EvidenceSet::default())
            .expect_err("FM is not a phase");

        // Assert
        assert_eq!(
            error,
            EvalError::UnknownUntilPhase {
                id: "leaf".to_owned(),
                until: "FM".to_owned(),
            }
        );
    }

    #[test]
    fn an_unknown_current_phase_fails_loudly() {
        // Arrange
        let section = PhasesSection {
            order: vec!["M1".to_owned()],
            current: "M9".to_owned(),
        };

        // Act
        let error = evaluate(&chain(), &section, &[], &EvidenceSet::default())
            .expect_err("M9 is not a phase");

        // Assert
        assert_eq!(
            error,
            EvalError::CurrentPhaseNotInOrder {
                current: "M9".to_owned(),
            }
        );
    }

    #[test]
    fn a_cyclic_view_is_an_input_error_not_a_verdict() {
        // Arrange: a hand-built cycle; a checked project cannot contain one.
        let view = view(vec![
            node("a", Mode::Structure, "a", &["b"]),
            node("b", Mode::Structure, "b", &["a"]),
        ]);

        // Act & Assert
        assert_eq!(
            evaluate(&view, &phases("M1"), &[], &EvidenceSet::default())
                .expect_err("a cycle cannot be evaluated"),
            EvalError::Cycle
        );
    }
}

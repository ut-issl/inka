//! Evaluation: which nodes are established, and who is to blame.
//!
//! `inka eval` answers one question about a loaded argument: is it currently
//! valid? The answer is computed from repository content alone — the argument,
//! the approval records, and the declared phase order. No clock is read and no
//! external API is called, so the same repository state always evaluates the
//! same way, on any machine.
//!
//! Whether one approval still counts is decided by [`approval_status`], which
//! is the shared validity function: the review-queue derivation must agree
//! with evaluation about which approvals are live, so both read this one
//! judgement. A record counts iff its target and view hash match the current
//! values, no decline exists on the same hash (a decline is a veto regardless
//! of quorum), and the node's `until:` has not expired against the declared
//! phase order. Expiry is hard: once the current phase is past `until:`, no
//! approval of that node counts — including approvals granted after the
//! deadline — because an `until:` is a jointly-approved decline placed toward
//! the future, and lifting it means editing the annotation, which changes the
//! contract and demands fresh approval.
//!
//! `established` is a fixpoint over the DAG, computed leaves first: a fiat is
//! established by a satisfied approval alone; a structure or objective needs a
//! satisfied approval and every child established; a bind needs a satisfied
//! approval and passing test evidence. A bind's current view hash is computed
//! from the interface hash of the imported evidence its `test:` reference
//! names, so approval staleness and evidence failure stay independent causes;
//! a reference no loaded evidence provides is the per-bind missing-evidence
//! cause, not an input error. veriq evidence is not evaluated yet.
//!
//! Blame lists only nodes whose failure cause is their own — a missing, stale,
//! declined, or expired approval, or missing/failed/incomplete evidence —
//! never nodes failing solely through their children. The unestablished
//! child is the finding; its
//! ancestors are consequences.
//!
//! Policy is the built-in default only: every target needs `any(1)`, with the
//! decline veto on top.
//!
//! # Format 2
//!
//! The paragraphs above are the evaluation of a project of format 1, and
//! still describe it exactly. A project of format 2 is evaluated by the same
//! pass under two wider rules. Which records count is asked of a `Rule`:
//! [`crate::counting`] matches approvals by kind and hash and keeps a hold in
//! force until it is released. And the state of a node is decided by
//! `good_state` for both sides of the argument: a node of the pro side is
//! *established* when it is approved, nothing holds it, and every node it
//! lists — supporters and defeaters alike — is in a good state; a node of the
//! con side is *defeated* when it is approved as resolved, nothing holds
//! it, and at least one node it lists is in a good state. The evidence of a
//! bind is one more thing it lists. A project of format 1 has no con
//! side, and for it the rule is the one described above.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use serde::Serialize;

use crate::counting::Counting;
use crate::evidence::{EvidenceSet, Outcome, TestEvidence};
use crate::graph::Side;
use crate::hash::{LocalView, LocalViewError, ViewHash};
use crate::manifest::{Format, PhasesSection};
use crate::record::{Label, Record};
use crate::records::Records;
use crate::review::EndedBy;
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
        Ok(Self { ordinals, current })
    }

    /// Whether the current phase is past `until`, or `None` when `until` is
    /// not a declared phase and therefore cannot be compared.
    fn is_past(&self, until: &str) -> Option<bool> {
        self.ordinals
            .get(until)
            .map(|&ordinal| self.current > ordinal)
    }
}

/// What the records say about one node, under the default `any(1)` policy.
///
/// The variants are mutually exclusive and decided in veto order: a decline on
/// the current hash wins over everything, expiry wins over counting, and only
/// then does an approval on the current hash satisfy the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalStatus<'r> {
    /// At least one approval counts.
    Satisfied {
        /// The approvals that count, in record order.
        approvals: Vec<&'r Record>,
    },
    /// A decline exists on the current hash: a veto regardless of quorum.
    Declined {
        /// Every decline on the current hash, in record order.
        declines: Vec<&'r Record>,
    },
    /// The node's `until:` has expired; no approval counts any more.
    Expired {
        /// The phase the node was approved toward.
        until: String,
    },
    /// Approvals exist, but only for earlier content.
    Stale {
        /// Who approved an earlier version, sorted and deduplicated.
        approvers: Vec<String>,
    },
    /// No record targets this node at all.
    Missing,
}

/// Judges one node's records against its current content.
///
/// This is the validity function evaluation and the review-queue derivation
/// share. The judgement, in order:
///
/// 1. Only records whose target and view hash match the current values are
///    considered live; a mismatch is stale — not an error, just not counted.
/// 2. Any decline on the current hash is a veto regardless of quorum.
/// 3. When the node's `until:` has expired, no approval counts — including
///    approvals granted after the deadline; `record.phase` is never read.
/// 4. What remains satisfies the node when at least one approval is left, the
///    built-in `any(1)` policy.
///
/// # Errors
///
/// Returns [`EvalError::UnknownUntilPhase`] when the node's `until:` names a
/// phase the declared order does not list: an incomparable deadline must fail
/// loudly, not silently count or discount approvals.
pub fn approval_status<'r>(
    records: &'r [Record],
    node: &ViewNode,
    current_hash: ViewHash,
    phases: &PhaseOrder,
) -> Result<ApprovalStatus<'r>, EvalError> {
    let targeting: Vec<&Record> = records
        .iter()
        .filter(|record| record.target().kind() == node.mode && record.target().id() == node.id)
        .collect();
    let (live, stale): (Vec<&Record>, Vec<&Record>) = targeting
        .into_iter()
        .partition(|record| record.view_hash() == current_hash);

    let declines: Vec<&Record> = live
        .iter()
        .filter(|record| record.label() == Label::Decline)
        .copied()
        .collect();
    if !declines.is_empty() {
        return Ok(ApprovalStatus::Declined { declines });
    }

    if let Some(until) = expired_deadline(node, phases)? {
        return Ok(ApprovalStatus::Expired { until });
    }

    let approvals: Vec<&Record> = live
        .into_iter()
        .filter(|record| record.label() == Label::Approve)
        .collect();
    if !approvals.is_empty() {
        return Ok(ApprovalStatus::Satisfied { approvals });
    }

    let mut approvers: Vec<String> = stale
        .into_iter()
        .filter(|record| record.label() == Label::Approve)
        .map(|record| record.approver().to_owned())
        .collect();
    approvers.sort_unstable();
    approvers.dedup();
    if approvers.is_empty() {
        Ok(ApprovalStatus::Missing)
    } else {
        Ok(ApprovalStatus::Stale { approvers })
    }
}

/// What the records of a project say about its nodes: the counting rule of
/// the project's format, as evaluation and the review queue ask it.
///
/// Format 1 answers from v1 records by [`approval_status`]; format 2 answers
/// from v2 records by [`Counting`]. Everything else about an evaluation — the
/// order nodes are judged in, evidence, what a node needs of the nodes it
/// lists — is the same code for both.
pub(crate) trait Rule {
    /// How `node` stands, its current view hash being `hash`.
    fn standing(&self, node: &ViewNode, hash: ViewHash) -> Result<Standing, EvalError>;

    /// What stops `node` whatever its hash is, for a node that has none: a
    /// bind without its evidence cannot be hashed, and can still be on hold.
    fn without_hash(&self, _node: &ViewNode) -> Vec<BlameReason> {
        Vec::new()
    }

    /// Whether `reviewer` has judged `node` at `hash`. The reviewer is the
    /// approver a review session names itself as, which is an unsigned name.
    fn judged(&self, node: &ViewNode, hash: ViewHash, reviewer: &str) -> bool;

    /// Whether a hold is in force on `node` that `reviewer` has yet to deal
    /// with: one they have not abstained on. A hold that was released is in
    /// force nowhere. Only the rule of format 2 has holds.
    fn holds_to_deal_with(&self, _node: &ViewNode, _reviewer: &str) -> bool {
        false
    }

    /// Whether two approver names are the name of one approver, as the
    /// records of this rule have it: exactly equal under format 1, equal the
    /// case of letters apart under format 2.
    fn same_name(&self, one: &str, other: &str) -> bool {
        one == other
    }

    /// Who holds `node`, sorted and deduplicated, whether or not it has a
    /// hash. Empty under a rule that has no holds.
    fn held_by(&self, _node: &ViewNode) -> Vec<String> {
        Vec::new()
    }

    /// Every hold that has not been released, with where it is in force.
    fn holds(&self) -> Vec<HoldStanding> {
        Vec::new()
    }
}

/// How one node stands under a [`Rule`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    /// At least one approval counts, and nothing stops the node.
    Satisfied {
        /// Whose approvals count, sorted and deduplicated.
        approvers: Vec<String>,
        /// Those of them a review session can be: the approvers of the
        /// counted approvals that are not signed. A session names its
        /// approver without a signature, and a signed record under the same
        /// name is another approver's.
        sessions: Vec<String>,
    },
    /// A judgement against the node is in force: a decline on its current
    /// content under format 1, a hold under format 2.
    Stopped {
        /// Who stops it, sorted and deduplicated.
        by: Vec<String>,
        /// What blame says of it, one reason per judgement.
        reasons: Vec<BlameReason>,
        /// What ends the judgement.
        ended_by: EndedBy,
        /// The node's `until:`, when it has expired as well: a hold stops a
        /// node whatever its deadline, and once the hold is released no
        /// approval of the node would count. `None` under format 1, where a
        /// decline is read before the deadline and that is all there is.
        expired: Option<String>,
    },
    /// The node's `until:` has expired; no approval counts any more.
    Expired { until: String },
    /// Approvals exist, but only for earlier content.
    Stale { approvers: Vec<String> },
    /// No approval was ever given.
    Missing,
}

/// The rule of format 1: [`approval_status`] over v1 records.
struct V1Rule<'a> {
    records: &'a [Record],
    phases: &'a PhaseOrder,
}

impl Rule for V1Rule<'_> {
    fn standing(&self, node: &ViewNode, hash: ViewHash) -> Result<Standing, EvalError> {
        let approvers = |records: &[&Record]| {
            let mut names: Vec<String> = records
                .iter()
                .map(|record| record.approver().to_owned())
                .collect();
            names.sort_unstable();
            names.dedup();
            names
        };
        Ok(
            match approval_status(self.records, node, hash, self.phases)? {
                // A v1 record is of the approver it names.
                ApprovalStatus::Satisfied { approvals } => Standing::Satisfied {
                    approvers: approvers(&approvals),
                    sessions: approvers(&approvals),
                },
                ApprovalStatus::Declined { declines } => Standing::Stopped {
                    by: approvers(&declines),
                    reasons: declines
                        .iter()
                        .map(|decline| BlameReason::Declined {
                            by: decline.approver().to_owned(),
                            comment: decline
                                .comment()
                                .expect("a decline record carries a comment")
                                .to_owned(),
                        })
                        .collect(),
                    ended_by: EndedBy::EditOrRetraction,
                    expired: None,
                },
                ApprovalStatus::Expired { until } => Standing::Expired { until },
                ApprovalStatus::Stale { approvers } => Standing::Stale { approvers },
                ApprovalStatus::Missing => Standing::Missing,
            },
        )
    }

    fn judged(&self, node: &ViewNode, hash: ViewHash, reviewer: &str) -> bool {
        self.records.iter().any(|record| {
            record.approver() == reviewer
                && record.target().kind() == node.mode
                && record.target().id() == node.id
                && record.view_hash() == hash
        })
    }
}

/// The rule the records of a project are counted by, which follows the
/// version of the records, and so the format of the project.
///
/// # Errors
///
/// Returns an [`EvalError`] when the rule of format 2 cannot be prepared: a
/// hand-built view that cannot be hashed.
pub(crate) fn rule_of<'a>(
    view: &'a ArgumentView,
    phases: &'a PhaseOrder,
    records: &'a Records,
    evidence: &EvidenceSet,
) -> Result<Box<dyn Rule + 'a>, EvalError> {
    Ok(match records {
        Records::V1(records) => Box::new(V1Rule { records, phases }),
        Records::V2(records) => Box::new(Counting::new(view, records, evidence, phases)?),
    })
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
    MissingApproval,
    /// Approvals exist, but only for earlier content.
    StaleApproval { approvers: Vec<String> },
    /// A decline on the current content: a veto regardless of quorum.
    Declined { by: String, comment: String },
    /// A hold that has not been released is in force on the node. `target`
    /// is where the hold was addressed, `<kind>:<id>`, which is another node
    /// when the hold reached this one through what it was placed on.
    ///
    /// Only a project of format 2 has holds.
    OnHold {
        by: String,
        comment: String,
        target: String,
    },
    /// The node's `until:` has expired; no approval counts any more.
    UntilExpired { until: String },
    /// The node is a counterclaim that nothing can defeat as the argument
    /// is written: it lists nothing, and no evidence it rests on fails. It
    /// stands, and stops the node it hangs from, whatever is recorded on it.
    ///
    /// Only a project of format 2 has counterclaims.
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
            BlameReason::MissingApproval => f.write_str("no approval covers the current content"),
            BlameReason::StaleApproval { approvers } => write!(
                f,
                "approvals are stale: {} approved an earlier version",
                approvers.join(", ")
            ),
            BlameReason::Declined { by, comment } => write!(f, "declined by {by}: {comment}"),
            BlameReason::OnHold {
                by,
                comment,
                target,
            } => write!(f, "on hold by {by}, placed on {target}: {comment}"),
            BlameReason::UntilExpired { until } => write!(
                f,
                "approvals no longer count: the current phase is past until:{until}"
            ),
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
    /// Who placed it.
    pub approver: String,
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
}

/// The whole argument, evaluated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evaluation {
    /// Every node's verdict, in the view's sorted block-ID order.
    pub nodes: Vec<NodeStatus>,
    /// Every node failing through its own cause, in the same order.
    pub blame: Vec<Blame>,
    /// Every hold that has not been released, in record order. Always empty
    /// for a project of format 1, which has no holds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<HoldStanding>,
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

    /// Whether every node is established, and no hold fails the overall
    /// result: one that is in force on no node stops no node, and the
    /// argument is not established while it is unreleased.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.nodes.iter().all(|node| node.established) && !self.holds.iter().any(|hold| hold.fails)
    }
}

/// A reason evaluation could not run at all.
///
/// These are failures of the inputs, not verdicts about the argument: a
/// verdict — however bad — is an [`Evaluation`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvalError {
    #[error("phases.current `{current}` is not listed in phases.order")]
    CurrentPhaseNotInOrder { current: String },
    #[error("`{id}` names until:{until}, which phases.order does not list")]
    UnknownUntilPhase { id: String, until: String },
    #[error(transparent)]
    LocalView(#[from] LocalViewError),
    #[error("the argument graph has a cycle; run `inka check` first")]
    Cycle,
}

/// Evaluates a whole argument against its records and phase order.
///
/// Nodes are judged leaves first, so every parent reads settled child
/// verdicts. The result carries every node's verdict and the blame list; the
/// caller decides how bad a verdict is (the CLI maps a non-clean evaluation to
/// a non-zero exit status).
///
/// # Errors
///
/// Returns an [`EvalError`] when the current phase or a node's `until:` phase
/// is not in the declared order, when the view is not a DAG, or when a
/// hand-built view names a child it does not define. A view projected from a
/// checked project only trips the phase errors.
pub fn evaluate(
    view: &ArgumentView,
    phases: &PhasesSection,
    records: &[Record],
    evidence: &EvidenceSet,
) -> Result<Evaluation, EvalError> {
    let order = PhaseOrder::new(phases)?;
    let rule = V1Rule {
        records,
        phases: &order,
    };
    evaluate_by(view, &order, evidence, &rule)
}

/// Evaluates a whole argument against the records of its project, by the
/// rule of the project's format: [`evaluate`] for v1 records; for v2 records
/// the rule of [`crate::counting`], under which an approval is matched by kind and
/// hash and a hold is in force until it is released.
///
/// # Errors
///
/// As [`evaluate`].
pub fn evaluate_records(
    view: &ArgumentView,
    phases: &PhasesSection,
    records: &Records,
    evidence: &EvidenceSet,
) -> Result<Evaluation, EvalError> {
    let order = PhaseOrder::new(phases)?;
    let rule = rule_of(view, &order, records, evidence)?;
    evaluate_by(view, &order, evidence, rule.as_ref())
}

/// The evaluation itself, whatever rule the records are counted by.
fn evaluate_by(
    view: &ArgumentView,
    order: &PhaseOrder,
    evidence: &EvidenceSet,
    rule: &dyn Rule,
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
    while let Some(index) = queue.pop_front() {
        let node = &view.nodes[index];
        let own = judge(view, node, rule, order, evidence)?;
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
    Ok(assemble(view, &established, reasons, rule.holds()))
}

/// What a node says of itself, before what it lists is asked.
struct Own {
    /// The judgement on the node itself: an approval that counts, and
    /// nothing in force against it.
    judgement: bool,
    /// Why the judgement fails, when it does.
    reasons: Vec<BlameReason>,
    /// The evidence the node rests on; `None` for a node that is not a bind.
    evidence: Option<EvidenceVerdict>,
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
    /// evidence once it is there, or in format 2 by a dismissal — so it is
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
/// So is every node of a project of format 1, which has no con side.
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
    }
}

/// Judges one node's own cause: whether its approval is satisfied, and the
/// blame reasons it carries itself.
///
/// A bind is judged by [`judge_bind`]: its view hash depends on the imported
/// evidence, and its verdict folds the evidence outcome in.
fn judge(
    view: &ArgumentView,
    node: &ViewNode,
    rule: &dyn Rule,
    phases: &PhaseOrder,
    evidence: &EvidenceSet,
) -> Result<Own, EvalError> {
    if node.mode == Mode::Bind {
        return judge_bind(view, node, rule, phases, evidence);
    }

    let current_hash = LocalView::of_node(view, node, None)?.view_hash();
    let (judgement, reasons) = approval_verdict(rule.standing(node, current_hash)?);
    Ok(Own {
        judgement,
        reasons,
        evidence: None,
    })
}

/// Judges a bind: its approval, and apart from it the evidence it rests on,
/// which [`good_state`] reads as one more thing the bind lists.
///
/// Without imported evidence for the `test:` reference there is no interface
/// hash, so no current view hash and no record-based judgement. The `until:`
/// deadline needs no hash, so it is still judged: an expired bind is reported
/// as both expired and missing its evidence, and an unknown `until:` phase
/// fails loudly whether or not the evidence has been delivered. veriq
/// references stay unevaluated.
///
/// In a project of format 2 such a bind has a hash all the same, made with
/// its reference ([`LocalView::bind_without_evidence`]), so what is recorded
/// on it is read: the holds in force on it, and a dismissal. A bind of the
/// con side dismissed on that text, with no hold in force on it, is
/// defeated, as one whose test fails is with a resolved; nothing else is
/// said of an approval, since none can be recorded on it.
fn judge_bind(
    view: &ArgumentView,
    node: &ViewNode,
    rule: &dyn Rule,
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
    if delivered.is_none() && view.format == Format::V2 {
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
            let (judgement, reasons) = approval_verdict(rule.standing(node, current_hash)?);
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

/// [`judge_bind`] for a bind of a project of format 2 whose evidence is not
/// imported: judged on the hash made with its reference. Its reasons are the
/// holds in force on it, a deadline that has passed, then the evidence. A
/// bind on veriq evidence too: it takes records, so past its deadline a
/// dismissal of it no longer counts, and the deadline is said before the
/// evidence, as the queue says it. Format 1 does not say it.
fn without_evidence(
    view: &ArgumentView,
    node: &ViewNode,
    reference: &crate::view::Evidence,
    evidence: &EvidenceSet,
    rule: &dyn Rule,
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
fn approval_verdict(standing: Standing) -> (bool, Vec<BlameReason>) {
    match standing {
        Standing::Satisfied { .. } => (true, Vec::new()),
        Standing::Stopped { reasons, .. } => (false, reasons),
        Standing::Expired { until } => (false, vec![BlameReason::UntilExpired { until }]),
        Standing::Stale { approvers } => (false, vec![BlameReason::StaleApproval { approvers }]),
        Standing::Missing => (false, vec![BlameReason::MissingApproval]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::EdgeKind;
    use crate::record::{RecordFields, Target};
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
            side: None,
            comments: NodeComments::default(),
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
            format: crate::manifest::Format::V1,
        }
    }

    /// The current view hash of one node, as evaluation recomputes it.
    fn hash_of(view: &ArgumentView, id: &str) -> ViewHash {
        let node = view.node(id).expect("the fixture defines the node");
        LocalView::of_node(view, node, None)
            .expect("test nodes are hashable")
            .view_hash()
    }

    fn fields(kind: Mode, id: &str, hash: ViewHash, approver: &str) -> RecordFields {
        RecordFields {
            target: Target::new(kind, id).expect("a valid target"),
            view_hash: hash,
            approver: approver.to_owned(),
            key_id: format!("{approver}-2026"),
            timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            phase: "M1".to_owned(),
            until: None,
            policy_hash: None,
        }
    }

    fn approve(kind: Mode, id: &str, hash: ViewHash, approver: &str) -> Record {
        Record::approve(fields(kind, id, hash, approver), None).expect("a valid record")
    }

    fn decline(kind: Mode, id: &str, hash: ViewHash, approver: &str, comment: &str) -> Record {
        Record::decline(fields(kind, id, hash, approver), comment.to_owned())
            .expect("a valid record")
    }

    /// objective root → structure branch → fiat leaf.
    fn chain() -> ArgumentView {
        view(vec![
            node("branch", Mode::Structure, "the branch claim", &["leaf"]),
            node("leaf", Mode::Fiat, "taken as given", &[]),
            node("root", Mode::Objective, "the root claim", &["branch"]),
        ])
    }

    /// One approval per node, bound to the current hashes of `view`.
    fn approve_all(view: &ArgumentView) -> Vec<Record> {
        view.nodes
            .iter()
            .map(|node| approve(node.mode, &node.id, hash_of(view, &node.id), "iwata"))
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
    fn a_fully_approved_argument_is_clean() {
        // Arrange
        let view = chain();
        let records = approve_all(&view);

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the fixpoint reaches the objective and nothing is blamed.
        assert!(evaluation.is_clean());
        assert_eq!(evaluation.established_count(), 3);
        assert_eq!(evaluation.blame, []);
    }

    #[test]
    fn a_missing_approval_blames_only_the_node_itself() {
        // Arrange: everyone approved except the leaf.
        let view = chain();
        let records: Vec<Record> = approve_all(&view)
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
        assert_eq!(evaluation.blame[0].reasons, [BlameReason::MissingApproval]);
    }

    #[test]
    fn editing_a_leaf_blames_the_leaf_and_its_direct_parent_only() {
        // Arrange: approvals were granted against the original wording…
        let before = chain();
        let records = approve_all(&before);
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
            == [BlameReason::StaleApproval {
                approvers: vec!["iwata".to_owned()],
            }]));
        assert_eq!(established_ids(&evaluation), Vec::<&str>::new());
    }

    #[test]
    fn a_decline_vetoes_however_many_approvals_exist() {
        // Arrange: two approvals and one decline, all on the current hash.
        let view = chain();
        let leaf_hash = hash_of(&view, "leaf");
        let mut records = approve_all(&view);
        records.push(approve(Mode::Fiat, "leaf", leaf_hash, "tanaka"));
        records.push(decline(
            Mode::Fiat,
            "leaf",
            leaf_hash,
            "sato",
            "the margin math is wrong",
        ));

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert
        assert_eq!(blamed_ids(&evaluation), ["leaf"]);
        assert_eq!(
            evaluation.blame[0].reasons,
            [BlameReason::Declined {
                by: "sato".to_owned(),
                comment: "the margin math is wrong".to_owned(),
            }]
        );
    }

    #[test]
    fn a_decline_on_an_earlier_version_does_not_veto() {
        // Arrange: the decline is bound to a hash the argument no longer has.
        let view = chain();
        let mut records = approve_all(&view);
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        records.push(decline(
            Mode::Fiat,
            "leaf",
            old_hash,
            "sato",
            "objection to the earlier wording",
        ));

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: a stale decline is simply not counted.
        assert!(evaluation.is_clean());
    }

    #[test]
    fn an_expired_until_discounts_even_current_approvals() {
        // Arrange: the leaf was approved toward M2, and the project moved on.
        // A post-deadline approval is the same record set — an approval on the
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
        let records = approve_all(&view);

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
            // approval checking.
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
    fn an_unapproved_objective_is_blamed_itself() {
        // Arrange: the children are all established; only the root is bare.
        let view = chain();
        let records: Vec<Record> = approve_all(&view)
            .into_iter()
            .filter(|record| record.target().id() != "root")
            .collect();

        // Act
        let evaluation = evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert: the root's wording is agreed like any other contract.
        assert_eq!(blamed_ids(&evaluation), ["root"]);
        assert_eq!(evaluation.blame[0].reasons, [BlameReason::MissingApproval]);
        assert_eq!(established_ids(&evaluation), ["branch", "leaf"]);
    }

    #[test]
    fn an_approval_under_the_wrong_kind_does_not_count_and_is_not_stale() {
        // Arrange: the record targets `fiat:branch`, but `branch` is a
        // structure — re-moding a block stops old approvals from matching.
        let view = chain();
        let mut records: Vec<Record> = approve_all(&view)
            .into_iter()
            .filter(|record| record.target().id() != "branch")
            .collect();
        records.push(approve(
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
        assert_eq!(evaluation.blame[0].reasons, [BlameReason::MissingApproval]);
    }

    #[test]
    fn a_declined_node_reports_the_veto_over_its_expiry() {
        // Arrange: the node is both declined and expired; the veto order puts
        // the decline first, so the accountable objection is what surfaces.
        let mut nodes = vec![
            node("leaf", Mode::Fiat, "holds until the freeze", &[]),
            node("root", Mode::Objective, "the root claim", &["leaf"]),
        ];
        nodes[0].deadline = Some(Deadline {
            until: "M2".to_owned(),
            promote: None,
        });
        let view = view(nodes);
        let mut records = approve_all(&view);
        records.push(decline(
            Mode::Fiat,
            "leaf",
            hash_of(&view, "leaf"),
            "sato",
            "the assumption no longer holds",
        ));

        // Act
        let evaluation = evaluate(&view, &phases("M3"), &records, &EvidenceSet::default())
            .expect("evaluation runs");

        // Assert
        assert_eq!(
            evaluation.blame[0].reasons,
            [BlameReason::Declined {
                by: "sato".to_owned(),
                comment: "the assumption no longer holds".to_owned(),
            }]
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

    #[test]
    fn satisfied_status_returns_the_approvals_that_count() {
        // Arrange
        let view = chain();
        let leaf_hash = hash_of(&view, "leaf");
        let records = vec![
            approve(Mode::Fiat, "leaf", leaf_hash, "iwata"),
            approve(Mode::Fiat, "leaf", leaf_hash, "tanaka"),
        ];
        let order = PhaseOrder::new(&phases("M1")).expect("a valid section");
        let leaf = view.node("leaf").expect("the fixture defines leaf");

        // Act
        let status =
            approval_status(&records, leaf, leaf_hash, &order).expect("the status resolves");

        // Assert: the shared validity function hands the queue every record
        // that counts, in record order.
        let ApprovalStatus::Satisfied { approvals } = status else {
            panic!("expected Satisfied, got {status:?}");
        };
        let approvers: Vec<&str> = approvals
            .iter()
            .map(|approval| approval.approver())
            .collect();
        assert_eq!(approvers, ["iwata", "tanaka"]);
    }

    #[test]
    fn stale_approvers_are_sorted_and_deduplicated() {
        // Arrange: the same approver endorsed two earlier versions.
        let view = chain();
        let old_one = LocalView::fiat("first wording", None).view_hash();
        let old_two = LocalView::fiat("second wording", None).view_hash();
        let records = vec![
            approve(Mode::Fiat, "leaf", old_one, "tanaka"),
            approve(Mode::Fiat, "leaf", old_two, "iwata"),
            approve(Mode::Fiat, "leaf", old_two, "tanaka"),
        ];
        let order = PhaseOrder::new(&phases("M1")).expect("a valid section");
        let leaf = view.node("leaf").expect("the fixture defines leaf");

        // Act
        let status = approval_status(&records, leaf, hash_of(&view, "leaf"), &order)
            .expect("the status resolves");

        // Assert
        assert_eq!(
            status,
            ApprovalStatus::Stale {
                approvers: vec!["iwata".to_owned(), "tanaka".to_owned()],
            }
        );
    }
}

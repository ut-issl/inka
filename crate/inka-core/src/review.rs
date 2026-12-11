//! The review queue: which approval targets need a decision right now.
//!
//! `inka review` walks every approval target — objective, structure, fiat and
//! bind nodes alike — and asks the same question evaluation asks: does a valid
//! approval cover the current content? The judgement is [`approval_status`](crate::eval::approval_status),
//! the validity function shared with `inka eval`, so the queue and the
//! evaluation can never disagree about which approvals are live.
//!
//! A target enters the queue when it is missing an approval, when its
//! approvals cover only earlier content, or when a decline vetoes the current
//! content. The way out of a veto is an edit or a retraction, not another
//! approval, so a declined target is listed whoever reads the queue.
//!
//! The queue is one reviewer's: every reviewer is entitled to judge every
//! target, whatever the others have said of it. A target someone else's
//! approval already satisfies still enters the queue of a reviewer who has
//! not approved its current content, and leaves it when they do. A target
//! someone else declined still takes the judgement of a reviewer who has
//! recorded none on its current content — an approval that will count once
//! the veto is gone, or a veto of their own. Derived for no reviewer in
//! particular, the queue holds exactly the targets evaluation blames,
//! satisfied targets stay out, and a declined target is information only.
//!
//! Some unestablished targets cannot be acted on from the queue at all: a bind
//! whose evidence has not been delivered has no interface hash and therefore
//! no current view hash to approve, a veriq bind is not evaluated yet, and a
//! node whose `until:` has expired would not be helped by a new approval.
//! These are reported separately as blocked, never silently dropped.
//!
//! The queue runs from the leaves up, one subtree at a time: a node comes
//! after everything below it, so a reviewer who follows the queue finishes a
//! subtree before judging the claim it supports. See [`leaves_first`].
//!
//! The API a front end reviews through is one pair of functions: [`page`]
//! generates the data of a page — the queue and the evaluated argument, read
//! against the records in the store — and [`decide`] applies an operation to
//! it by recording one decision. `inka review` and `inka serve` read and
//! record through those two; everything else here is what they are made of.
//!
//! One function stands beside the pair: [`check_store`], which only says
//! whether the records can be read. `inka review` calls it before it records
//! a single decision, which reads no page; `inka serve` does not.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::approvals::{self, StoreError};
use crate::argument::Argument;
use crate::counting;
use crate::eval::{
    EvalError, Evaluation, PhaseOrder, Rule, Standing, evaluate_records, expired_deadline, rule_of,
};
use crate::evidence::EvidenceSet;
use crate::graph::Side;
use crate::hash::{InterfaceHash, LocalView, LocalViewError, StoredView, ViewHash};
use crate::manifest::{Format, PhasesSection};
use crate::record::v2::{self, Frontend};
use crate::record::{InvalidTarget, Label, Record, RecordError, RecordFields, Target, Timestamp};
use crate::recording;
use crate::records::{self, Records};
use crate::storage::{ReadText, Storage, WorkingTree};
use crate::view::{ArgumentView, EvidenceKind, Mode, ViewNode};
use crate::wire::{self, Snapshot};

pub use crate::recording::{
    Expected, Operation, RAISED_IN_REVIEW, REGISTERED_FROM_SOURCE, Raise, RaiseError, Refusal,
    Uncovered, covers, uncovered, unregistered,
};

/// Why a target needs a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueState {
    /// No record targets this node at all.
    Missing,
    /// Approvals exist, but only for earlier content.
    Stale {
        /// Who approved an earlier version, sorted and deduplicated.
        approvers: Vec<String>,
    },
    /// Approvals cover the current content, but none of them is the
    /// reviewer's own. Evaluation is satisfied; the reviewer has still not
    /// judged the target.
    ApprovedByOthers {
        /// Who approved the current content, sorted and deduplicated.
        approvers: Vec<String>,
    },
    /// A decline of the target's current content is in force: format 1
    /// only. Approving over it does not lift it; an edit of the target
    /// leaves it behind, and so does retracting it.
    Declined {
        /// Who declined the current content, sorted and deduplicated.
        by: Vec<String>,
        /// Whether the reviewer has yet to judge the current content: no
        /// record of theirs, approval or decline, names it. `false` when the
        /// queue is derived for no reviewer.
        undecided: bool,
    },
    /// A hold is in force on the target: format 2 only. It stays until a
    /// release names it; neither an approval nor an edit of the target ends
    /// it.
    OnHold {
        /// Who holds the target, sorted and deduplicated.
        by: Vec<String>,
        /// Whether the reviewer has yet to deal with a hold in force on the
        /// target. `false` when the queue is derived for no reviewer.
        undecided: bool,
    },
}

impl QueueState {
    /// Whether a walk of the queue offers the target for a decision. Only a
    /// declined or held target the reviewer has already judged, or that is
    /// read for no reviewer, is listed for information alone.
    #[must_use]
    pub const fn takes_decision(&self) -> bool {
        !matches!(
            self,
            QueueState::Declined {
                undecided: false,
                ..
            } | QueueState::OnHold {
                undecided: false,
                ..
            }
        )
    }

    /// Whether an approval of the target is offered where the target is
    /// offered for a decision. It is not while a hold is in force on the
    /// target: the rules refuse an accept or a resolved there until every
    /// hold on it is released ([`recording::Refusal::OnHold`]), and a front
    /// end does not offer what the rules refuse. What they take on such a
    /// target is still offered: a hold of the reviewer's own.
    ///
    /// This is read off the state the queue already gives: a target on hold
    /// is one a hold is in force on, placed by the same
    /// [`crate::counting::place`] the rule asks. A decline of format 1
    /// refuses nothing, and an approval beside it is offered as it was.
    #[must_use]
    pub const fn offers_approval(&self) -> bool {
        !matches!(self, QueueState::OnHold { .. })
    }
}

/// One target needing a decision, with the hash a decision would bind to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
    /// The node's id.
    pub id: String,
    /// The node's mode.
    pub mode: Mode,
    /// The view hash a decision recorded now would name.
    pub current_hash: ViewHash,
    /// Why the target is queued.
    pub state: QueueState,
    /// Why the evidence the target rests on is not there, for a bind of a
    /// project of format 2 whose evidence is not imported: it takes a hold,
    /// an abstain and, on the con side, a dismissal, and no accept or
    /// resolved. `None` for every other target.
    pub without_evidence: Option<BlockedReason>,
}

/// What ends a judgement against a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    /// A decline of format 1 is on the content it was made on: an edit of
    /// the target leaves it behind, and so does retracting it.
    EditOrRetraction,
    /// A hold of format 2 is in force until a release names it. An edit of
    /// the target does not end it.
    Release,
}

/// Why review cannot act on an unestablished target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "cause", rename_all = "snake_case")]
pub enum BlockedReason {
    /// No imported evidence provides the bind's `test:` reference, in a
    /// project that imports test evidence, so there is no interface hash.
    MissingEvidence {
        /// The `test:` reference no loaded evidence provides.
        target: String,
    },
    /// The project imports no test evidence, so nothing provides the bind's
    /// `test:` reference and there is no interface hash.
    NoEvidenceConfigured {
        /// The `test:` reference nothing provides.
        target: String,
    },
    /// veriq evidence is not evaluated yet.
    VeriqNotEvaluated,
    /// The node's `until:` has expired; no new approval would count.
    UntilExpired {
        /// The phase the node was approved toward.
        until: String,
    },
    /// No objective reaches the node, so it is on neither side, and a record
    /// of a project of format 2 says which side its target is on: nothing
    /// can be recorded on it. A project of format 1 has no such state.
    OnNeitherSide,
}

/// One unestablished target the queue cannot offer a decision on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedItem {
    /// The node's id.
    pub id: String,
    /// The node's mode.
    pub mode: Mode,
    /// Every reason no decision can be recorded, never none: that it is on
    /// neither side first, then in the order `inka eval` gives them — the
    /// deadline before the evidence.
    pub reasons: Vec<BlockedReason>,
    /// Who holds the target, sorted and deduplicated: a hold is in force on
    /// a target whether or not a decision can be recorded on it. Empty when
    /// none is, as it always is under format 1.
    pub held_by: Vec<String>,
}

/// Everything review derives: actionable items and blocked information, both
/// leaves first, each subtree before the node it hangs from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewQueue {
    /// Targets a decision can be recorded on, including the declined ones
    /// that are listed for information (see [`QueueState::takes_decision`]).
    pub items: Vec<QueueItem>,
    /// Unestablished targets no decision can reach.
    pub blocked: Vec<BlockedItem>,
}

/// Derives the review queue from the same inputs evaluation reads.
///
/// `reviewer` is whose queue it is. A target the approvals of others satisfy
/// is queued for a reviewer who has not approved its current content, as
/// [`QueueState::ApprovedByOthers`], and a target others declined is theirs to
/// judge until a record of theirs names its current content. With `None` no
/// satisfied target is queued, no declined target takes a decision, and the
/// queue is the same for everyone.
///
/// # Errors
///
/// Returns an [`EvalError`] when the current phase or a node's `until:` phase
/// is not in the declared order, or when a hand-built view names a bind
/// without an evidence reference. A view projected from a checked project
/// only trips the phase errors.
pub fn derive_queue(
    view: &ArgumentView,
    phases: &PhasesSection,
    records: &[Record],
    evidence: &EvidenceSet,
    reviewer: Option<&str>,
) -> Result<ReviewQueue, EvalError> {
    // Counted by the rule of v1 records, as `derive_queue_records` does for
    // a project of format 1; the clone is the price of one rule for both.
    derive_queue_records(
        view,
        phases,
        &Records::V1(records.to_vec()),
        evidence,
        reviewer,
    )
}

/// Derives the review queue against the records of a project, by the rule
/// of the project's format: see [`derive_queue`], which this is for v1
/// records. Under format 2 a target a hold is in force on is queued as on
/// hold; one that is blocked is listed as blocked, with who holds it.
///
/// # Errors
///
/// As [`derive_queue`].
pub fn derive_queue_records(
    view: &ArgumentView,
    phases: &PhasesSection,
    records: &Records,
    evidence: &EvidenceSet,
    reviewer: Option<&str>,
) -> Result<ReviewQueue, EvalError> {
    let order = PhaseOrder::new(phases)?;
    let rule = rule_of(view, &order, records, evidence)?;
    derive_queue_by(view, evidence, reviewer, rule.as_ref(), &order)
}

/// Every reason `node`, which takes no record, is blocked for: on neither
/// side first, then a deadline that has passed, then the evidence that is
/// not there. A bind on veriq evidence of a project of format 1 is blocked
/// for that alone, as `inka eval` gives it; one of format 2 takes records,
/// so its deadline is said as any other's.
fn blocked_reasons(
    node: &crate::view::ViewNode,
    neither_side: bool,
    resolution: Resolution,
    order: &PhaseOrder,
) -> Result<Vec<BlockedReason>, EvalError> {
    let mut reasons = Vec::new();
    if neither_side {
        reasons.push(BlockedReason::OnNeitherSide);
    }
    match resolution {
        Resolution::Blocked(reason @ BlockedReason::VeriqNotEvaluated) => {
            reasons.push(reason);
        }
        Resolution::Blocked(reason) | Resolution::WithoutEvidence(reason) => {
            if let Some(until) = expired_deadline(node, order)? {
                reasons.push(BlockedReason::UntilExpired { until });
            }
            reasons.push(reason);
        }
        Resolution::Hashable(_) => {
            if let Some(until) = expired_deadline(node, order)? {
                reasons.push(BlockedReason::UntilExpired { until });
            }
        }
    }
    Ok(reasons)
}

fn derive_queue_by(
    view: &ArgumentView,
    evidence: &EvidenceSet,
    reviewer: Option<&str>,
    rule: &dyn Rule,
    order: &PhaseOrder,
) -> Result<ReviewQueue, EvalError> {
    let mut queue = ReviewQueue::default();
    for node in leaves_first(view) {
        // What `decide` would refuse is not offered for a decision: a node
        // on neither side, and one without a hash, with every reason it is
        // blocked for.
        let neither_side = view.format == Format::V2 && node.side.is_none();
        let resolution = interface_hash(node, evidence, view.format)?;
        if neither_side || matches!(resolution, Resolution::Blocked(_)) {
            // A target without a hash takes no record, and a hold on it is
            // in force all the same: it is shown, not offered.
            queue.blocked.push(BlockedItem {
                id: node.id.clone(),
                mode: node.mode,
                reasons: blocked_reasons(node, neither_side, resolution, order)?,
                held_by: rule.held_by(node),
            });
            continue;
        }
        // A bind of format 2 whose evidence is not imported is hashed with
        // its reference: a target like any other, which says why its
        // evidence is not there.
        let (interface, without_evidence) = match resolution {
            Resolution::Blocked(_) => unreachable!("a node without a hash is blocked above"),
            Resolution::Hashable(interface) => (interface, None),
            Resolution::WithoutEvidence(reason) => (None, Some(reason)),
        };
        // What blocks it is said first, then the evidence that is not
        // there. A bind on veriq evidence too: it takes records, so its
        // deadline is what takes them away, and past it a dismissal no
        // longer counts. `inka eval` gives the two in the same order.
        let blocked_for = |first: BlockedReason| -> Vec<BlockedReason> {
            match &without_evidence {
                Some(reason) => vec![first, reason.clone()],
                None => vec![first],
            }
        };
        let current_hash = LocalView::of_node(view, node, interface)?.view_hash();
        match rule.standing(node, current_hash)? {
            Standing::Satisfied {
                approvers,
                sessions,
            } => {
                // Whether one of the approvals is the reviewer's own
                // is asked of the identity of the session; the names
                // of all who approved are for showing.
                if let Some(reviewer) = reviewer
                    && sessions
                        .iter()
                        .all(|approver| !rule.same_name(approver, reviewer))
                {
                    queue.push_item(
                        node,
                        current_hash,
                        QueueState::ApprovedByOthers { approvers },
                        without_evidence.clone(),
                    );
                }
            }
            Standing::Missing => {
                queue.push_item(
                    node,
                    current_hash,
                    QueueState::Missing,
                    without_evidence.clone(),
                );
            }
            Standing::Stale { approvers } => {
                queue.push_item(
                    node,
                    current_hash,
                    QueueState::Stale { approvers },
                    without_evidence.clone(),
                );
            }
            // The deadline first: past it no approval would count,
            // also once the hold is released, so the target is not
            // offered. It is blocked, and says who holds it.
            Standing::Stopped {
                by,
                expired: Some(until),
                ..
            } => queue.blocked.push(BlockedItem {
                id: node.id.clone(),
                mode: node.mode,
                reasons: blocked_for(BlockedReason::UntilExpired { until }),
                held_by: by,
            }),
            Standing::Stopped { by, ended_by, .. } => {
                let state = match ended_by {
                    EndedBy::EditOrRetraction => QueueState::Declined {
                        by,
                        undecided: reviewer
                            .is_some_and(|reviewer| !rule.judged(node, current_hash, reviewer)),
                    },
                    // A target on hold stays with a reviewer who
                    // has neither released nor abstained on each
                    // hold in force on it.
                    EndedBy::Release => QueueState::OnHold {
                        by,
                        undecided: reviewer
                            .is_some_and(|reviewer| rule.holds_to_deal_with(node, reviewer)),
                    },
                };
                queue.push_item(node, current_hash, state, without_evidence.clone());
            }
            Standing::Expired { until } => queue.blocked.push(BlockedItem {
                id: node.id.clone(),
                mode: node.mode,
                reasons: blocked_for(BlockedReason::UntilExpired { until }),
                held_by: Vec::new(),
            }),
        }
    }
    Ok(queue)
}

impl ReviewQueue {
    fn push_item(
        &mut self,
        node: &ViewNode,
        current_hash: ViewHash,
        state: QueueState,
        without_evidence: Option<BlockedReason>,
    ) {
        self.items.push(QueueItem {
            id: node.id.clone(),
            mode: node.mode,
            current_hash,
            state,
            without_evidence,
        });
    }
}

/// Every node of the view in the order review visits it: depth first from
/// each root, a node after everything it lists, so a whole subtree precedes
/// the node that rests on it.
///
/// What a node lists is its supporters and then its defeaters, each in the
/// order their block declares them: a counterclaim is visited before the
/// node it argues against, as a supporter is before the node it supports. A
/// project of format 1 has no defeaters, and its order is that of the
/// supporters alone. Roots are taken in the view's order. A node several
/// parents share is placed where the first of them reaches it. Nodes no root reaches follow, walked the same way in the
/// view's node order, so nothing is left out. A child the view does not
/// define is skipped, and a cycle in a hand-built view is cut where the walk
/// meets a node it has already entered.
fn leaves_first(view: &ArgumentView) -> Vec<&ViewNode> {
    let by_id: HashMap<&str, &ViewNode> = view
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let starts = view
        .roots
        .iter()
        .filter_map(|root| by_id.get(root.as_str()).copied())
        .chain(&view.nodes);

    let mut entered: HashSet<&str> = HashSet::with_capacity(view.nodes.len());
    let mut ordered = Vec::with_capacity(view.nodes.len());
    for start in starts {
        if !entered.insert(start.id.as_str()) {
            continue;
        }
        // Each frame is a node and what it lists still to walk; the node is
        // emitted when the frame runs dry. A loop rather than recursion, so a
        // deep argument cannot overflow the stack.
        let mut stack = vec![(start, listed_by(start))];
        while let Some((node, listed)) = stack.last_mut() {
            if let Some(child) = listed.next() {
                if let Some(&child) = by_id.get(child)
                    && entered.insert(child.id.as_str())
                {
                    stack.push((child, listed_by(child)));
                }
            } else {
                ordered.push(*node);
                stack.pop();
            }
        }
    }
    ordered
}

/// The ids `node` lists: its supporters, then its defeaters.
fn listed_by(node: &ViewNode) -> impl Iterator<Item = &str> {
    node.children
        .iter()
        .map(String::as_str)
        .chain(node.defeaters.iter().map(|entry| entry.id.as_str()))
}

/// Whether a node's current hash can be computed, and with which interface.
enum Resolution {
    Hashable(Option<InterfaceHash>),
    /// A bind of a project of format 2 whose evidence is not imported, for
    /// the reason given: hashed with its reference, it takes a hold, an
    /// abstain and a dismissal, and no approval.
    WithoutEvidence(BlockedReason),
    Blocked(BlockedReason),
}

/// Resolves the interface hash a node's view hash folds in, mirroring how
/// evaluation treats binds: delivered test evidence hashes; anything else is
/// hashed with its reference in a project of format 2, and blocked rather
/// than guessed in a project of format 1.
fn interface_hash(
    node: &ViewNode,
    evidence: &EvidenceSet,
    format: Format,
) -> Result<Resolution, EvalError> {
    Ok(match plain_interface_hash(node, evidence)? {
        Resolution::Blocked(reason) if format == Format::V2 => Resolution::WithoutEvidence(reason),
        resolution => resolution,
    })
}

/// Why the evidence of `node`, a bind of a project of format 2, is not
/// there; `None` for a node whose evidence is imported, for a node that is
/// not a bind, and for every node of a project of format 1.
pub(crate) fn without_evidence(
    view: &ArgumentView,
    node: &ViewNode,
    evidence: &EvidenceSet,
) -> Option<BlockedReason> {
    match interface_hash(node, evidence, view.format) {
        Ok(Resolution::WithoutEvidence(reason)) => Some(reason),
        _ => None,
    }
}

/// [`interface_hash`] as format 1 reads it: evidence that is not there
/// blocks the node.
fn plain_interface_hash(node: &ViewNode, evidence: &EvidenceSet) -> Result<Resolution, EvalError> {
    if node.mode != Mode::Bind {
        return Ok(Resolution::Hashable(None));
    }
    let Some(reference) = node.evidence.as_ref() else {
        // Projection always carries a bind's evidence reference; a hand-built
        // view without one cannot be hashed, which is already an error.
        return Err(LocalViewError::MissingInterfaceHash {
            id: node.id.clone(),
        }
        .into());
    };
    Ok(match reference.kind {
        EvidenceKind::Veriq => Resolution::Blocked(BlockedReason::VeriqNotEvaluated),
        EvidenceKind::Test => match evidence.get(&reference.target) {
            Some(test) => Resolution::Hashable(Some(test.interface_hash)),
            None if evidence.configured() => Resolution::Blocked(BlockedReason::MissingEvidence {
                target: reference.target.clone(),
            }),
            None => Resolution::Blocked(BlockedReason::NoEvidenceConfigured {
                target: reference.target.clone(),
            }),
        },
    })
}

/// The data of a page: one reading of an argument against the records in the
/// store, from which every screen of a review is drawn.
///
/// Both halves come from the same records, so the state the queue gives a
/// target is the state the snapshot gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageData {
    /// The review queue of the reviewer the page was generated for, with the
    /// hash a decision on each target would name.
    pub queue: ReviewQueue,
    /// The argument, evaluated and arranged for presentation.
    pub snapshot: Snapshot,
    /// Every node a record can be made on as the argument stands, by id, in
    /// the order a review visits them: the targets of the queue are among
    /// them, in this order, and so are those the reviewer has judged. A
    /// node that is blocked is not.
    pub targets: Vec<String>,
}

/// Whether a resolved is offered on `node`, a node of the con side: it is
/// when the node lists a supporter or a defeater, or is a bind. With nothing
/// listed and no evidence there is no shape to agree to, and nothing that
/// could defeat the node.
#[must_use]
pub fn takes_resolved(node: &ViewNode) -> bool {
    node.mode == Mode::Bind || !node.children.is_empty() || !node.defeaters.is_empty()
}

/// Why no page could be generated for a loaded argument.
#[derive(Debug, thiserror::Error)]
pub enum PageError {
    /// The records in the store could not be read.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The argument could not be evaluated against them.
    #[error(transparent)]
    Eval(#[from] EvalError),
}

/// Generates the data of a page: reads the records in `approvals_dir`
/// through `reader`, and evaluates `argument` and derives its review queue
/// against them. The one place a page is computed; [`decide`] is its
/// counterpart for recording.
///
/// A front end that goes on to record from the page passes the storage it
/// records through, so that the write is conditional on the records the
/// page was computed from.
///
/// `reviewer` is whose review queue the page carries (see [`derive_queue`]):
/// a reviewer is also offered the targets only others have approved. `None`
/// reads the queue that is the same for everyone.
///
/// # Errors
///
/// Returns [`PageError::Store`] when the records cannot be read, and
/// [`PageError::Eval`] with what evaluation or the queue reports. A project
/// that loads can still trip it: loading does not check that every `until:`
/// names a declared phase, `inka check` does.
pub fn page(
    argument: &Argument,
    approvals_dir: &Path,
    reader: &dyn ReadText,
    reviewer: Option<&str>,
) -> Result<PageData, PageError> {
    let Argument {
        manifest,
        evidence,
        view,
        ..
    } = argument;
    let records = records::load_with(approvals_dir, view.format, reader)?;
    let evaluation = evaluate_records(view, &manifest.phases, &records, evidence)?;
    let queue = derive_queue_records(view, &manifest.phases, &records, evidence, reviewer)?;
    let recorded = reviewed(
        argument,
        &records,
        &evaluation,
        approvals_dir,
        reader,
        reviewer,
    );
    // A blocked node takes no record as the argument stands, whatever
    // blocks it: evidence that is not there, a deadline that has passed.
    let blocked: HashSet<&str> = queue.blocked.iter().map(|item| item.id.as_str()).collect();
    let targets: Vec<String> = leaves_first(view)
        .into_iter()
        .filter(|node| view.format == Format::V1 || node.side.is_some())
        .filter(|node| current_hash(view, node, evidence).is_ok())
        .filter(|node| !blocked.contains(node.id.as_str()))
        .map(|node| node.id.clone())
        .collect();
    let snapshot = wire::snapshot(argument, &evaluation, &queue, &recorded, &targets);
    Ok(PageData {
        queue,
        snapshot,
        targets,
    })
}

/// What a page says of the records beyond the evaluation: read from the
/// store for the holds in force and for the page's reviewer. Empty for a
/// project of format 1.
#[derive(Debug, Default)]
pub(crate) struct Reviewed {
    /// The view hash each unreleased hold names, by its identifier.
    pub hashes: HashMap<String, ViewHash>,
    /// The defeaters of the source that no hold registers, by id.
    pub unregistered: Vec<String>,
    /// The places an unreleased hold stands on by its text and does not
    /// reach.
    pub uncovered: Vec<crate::recording::Uncovered>,
    /// For each of `uncovered`, in the same order, whether no session can
    /// cover it: the holds stand on the node by its id, and the stored view
    /// of the text they hold is not in the store.
    pub not_stored: Vec<bool>,
    /// The local view each unreleased hold was placed on, by the identifier
    /// of the hold: the view stored beside the records when the hold was
    /// written. A hold whose view is not stored, or is stored and cannot be
    /// read as the view its record names — the file does not read, is not a
    /// stored view, or holds one that hashes to something else — has no
    /// entry: the page then says so, and `inka check` says what is wrong
    /// with the store.
    pub texts: HashMap<String, StoredView>,
    /// The side each unreleased hold was placed on, by its identifier.
    pub sides: HashMap<String, Side>,
    /// Every node of the argument as a record names one, `<kind>:<id>`: a
    /// hold placed on none of them is a hold without a target.
    pub targets: HashSet<String>,
    /// The unreleased holds the reviewer has abstained on, by identifier.
    pub abstained: HashSet<String>,
    /// The reviewer's last judgement on each node as it reads now, by id.
    pub own: HashMap<String, wire::OwnJudgement>,
    /// The local view of each node as the reviewer last approved it, by id,
    /// when that is not the one it has now and they have not judged it as
    /// it reads now.
    pub approved_before: HashMap<String, StoredView>,
    /// What differs between that view and the one the node has now, by id.
    pub differences: HashMap<String, wire::ViewDifference>,
}

/// What differs between `before`, a local view as it was stored, and the
/// local view `node` has now: item by item, over everything the view hash
/// covers. `None` when the node has no local view to compare.
fn difference(
    before: &StoredView,
    view: &ArgumentView,
    node: &ViewNode,
    evidence: &EvidenceSet,
) -> Option<wire::ViewDifference> {
    let now = current_local(view, node, evidence).ok()?.stored();
    // The entries a list has now, each with the node it lists.
    let listed = |entries: Vec<(&String, Option<&String>)>| -> Vec<wire::ListedNow> {
        entries
            .into_iter()
            .filter_map(|(id, comment)| {
                let listed = view.node(id)?;
                Some(wire::ListedNow {
                    kind: listed.mode,
                    id: listed.id.clone(),
                    description: crate::normalize::description(&listed.description),
                    comment: comment.filter(|comment| !comment.is_empty()).cloned(),
                })
            })
            .collect()
    };
    // What is on one side of a list and not on the other, an entry being
    // its text and its comment, counted as often as it is there.
    let list = |before: &[crate::hash::StoredEntry], now: Vec<wire::ListedNow>| {
        let mut removed: Vec<crate::hash::StoredEntry> = before.to_vec();
        let mut added = Vec::new();
        for entry in now {
            match removed.iter().position(|old| {
                old.description == entry.description && old.comment == entry.comment
            }) {
                Some(same) => {
                    removed.remove(same);
                }
                None => added.push(entry),
            }
        }
        wire::ListChange { removed, added }
    };
    let anchors: std::collections::BTreeSet<&String> =
        before.comments.keys().chain(now.comments.keys()).collect();
    Some(wire::ViewDifference {
        description: (before.description != now.description).then(|| wire::TextChange {
            before: before.description.clone(),
            now: now.description.clone(),
            lines: crate::lines::line_by_line(&before.description, &now.description),
        }),
        deadline: (before.deadline != now.deadline).then(|| wire::DeadlineChange {
            before: before.deadline.clone(),
            now: now.deadline.clone(),
        }),
        comments: anchors
            .into_iter()
            .filter(|anchor| before.comments.get(*anchor) != now.comments.get(*anchor))
            .map(|anchor| {
                let (was, is) = (before.comments.get(anchor), now.comments.get(anchor));
                wire::CommentChange {
                    anchor: anchor.clone(),
                    before: was.cloned(),
                    now: is.cloned(),
                    lines: crate::lines::line_by_line(
                        was.map_or("", String::as_str),
                        is.map_or("", String::as_str),
                    ),
                }
            })
            .collect(),
        supporters: list(
            &before.supporters,
            listed(
                node.children
                    .iter()
                    .map(|id| (id, node.comments.children.get(id)))
                    .collect(),
            ),
        ),
        defeaters: list(
            &before.defeaters,
            listed(
                node.defeaters
                    .iter()
                    .map(|entry| (&entry.id, entry.comment.as_ref()))
                    .collect(),
            ),
        ),
        interface_hash: (before.interface_hash != now.interface_hash).then(|| wire::HashChange {
            before: before.interface_hash.clone(),
            now: now.interface_hash.clone(),
        }),
    })
}

fn reviewed(
    argument: &Argument,
    records: &Records,
    evaluation: &Evaluation,
    records_dir: &Path,
    reader: &dyn ReadText,
    reviewer: Option<&str>,
) -> Reviewed {
    let Records::V2(records) = records else {
        return Reviewed::default();
    };
    let stored = |hash: ViewHash| {
        records::load_view_with(records_dir, hash, reader)
            .ok()
            .flatten()
    };
    let mut found = Reviewed {
        targets: argument
            .view
            .nodes
            .iter()
            .map(|node| format!("{}:{}", node.mode.name(), node.id))
            .collect(),
        ..Reviewed::default()
    };
    found.unregistered =
        crate::recording::unregistered(&argument.view, &argument.evidence, records);
    found.uncovered = crate::recording::uncovered(&argument.view, &argument.evidence, records);
    found.not_stored = found
        .uncovered
        .iter()
        .map(|gap| {
            gap.held_text
                .is_some_and(|(_, hash)| stored(hash).is_none())
        })
        .collect();
    let held = holds_by_id(records);
    for hold in &evaluation.holds {
        let Some(record) = held.get(&hold.id) else {
            continue;
        };
        found.sides.insert(hold.id.clone(), record.side());
        found.hashes.insert(hold.id.clone(), record.view_hash());
        if let Some(view) = stored(record.view_hash()) {
            found.texts.insert(hold.id.clone(), view);
        }
        if reviewer.is_some_and(|reviewer| counting::abstained_on(records, record.id(), reviewer)) {
            found.abstained.insert(hold.id.clone());
        }
    }
    let Some(reviewer) = reviewer else {
        return found;
    };
    for node in &argument.view.nodes {
        let Ok(hash) = current_hash(&argument.view, node, &argument.evidence) else {
            continue;
        };
        if let Some(record) = counting::own_judgement(records, node.mode, hash, node.side, reviewer)
        {
            found.own.insert(
                node.id.clone(),
                wire::OwnJudgement {
                    label: record.label(),
                    comment: record.comment().map(str::to_owned),
                },
            );
        } else if let Some(view) =
            counting::approved_before(records, node.mode, &node.id, hash, reviewer)
                .and_then(|record| stored(record.view_hash()))
        {
            if let Some(changed) = difference(&view, &argument.view, node, &argument.evidence) {
                found.differences.insert(node.id.clone(), changed);
            }
            found.approved_before.insert(node.id.clone(), view);
        }
    }
    found
}

/// The hold records of `records` by their identifier, as a page spells it.
/// The identifier of a record is a hash over the whole of it: it is worked
/// out once for each hold here, and not again for every hold looked up.
fn holds_by_id(records: &[v2::Record]) -> HashMap<String, &v2::Record> {
    records
        .iter()
        .filter(|record| record.label() == v2::Label::Hold)
        .map(|record| (record.id().to_string(), record))
        .collect()
}

/// Checks that the records in `approvals_dir`, the store of a project of
/// `format`, read through `reader`, can be read, and nothing else: no
/// argument is evaluated and no page is generated.
///
/// [`decide`] appends to the reviewer's own file and reads no other, so it
/// records whatever state the rest of the store is in. A front end that must
/// not record into a store that does not read, and has generated no [`page`]
/// to tell it so, asks here first — through the storage it records through,
/// which also makes the write conditional on every record read here.
///
/// # Errors
///
/// Returns the [`StoreError`] reading the records reports.
pub fn check_store(
    approvals_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
) -> Result<(), StoreError> {
    records::load_to_record_with(approvals_dir, format, reader).map(|_| ())
}

/// A judgement on one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// An approval, with an optional note.
    Approve {
        /// The note the record carries.
        comment: Option<String>,
    },
    /// A veto; it must say why.
    Decline {
        /// Why the content is vetoed.
        comment: String,
    },
}

impl Decision {
    /// The label the record of this decision carries.
    #[must_use]
    pub const fn label(&self) -> Label {
        match self {
            Decision::Approve { .. } => Label::Approve,
            Decision::Decline { .. } => Label::Decline,
        }
    }
}

/// Who is deciding, and where their decisions are kept: everything a record
/// needs besides the target, its hash, the decision and the instant.
#[derive(Debug)]
pub struct Reviewer<'a, S = WorkingTree> {
    /// What the records are written through. A decision is recorded only if
    /// everything read through it so far is unchanged, so the project the
    /// decision is made on has to be loaded through it too.
    pub storage: &'a S,
    /// The directory records append to, one file per approver: the store
    /// of the project, `approvals/` or `records/` by its format.
    pub approvals_dir: &'a Path,
    /// Who is reviewing.
    pub approver: &'a str,
    /// The key id records name; the approver name when not given.
    pub key_id: Option<&'a str>,
    /// The project's current phase, which every record carries.
    pub phase: &'a str,
    /// The front end the decision is made in, which a v2 record names. A v1
    /// record has no place for it.
    pub frontend: Frontend,
}

impl<S> Clone for Reviewer<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S> Copy for Reviewer<'_, S> {}

/// Why a decision was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum DecideError {
    #[error("no block named `{target}` in the argument")]
    UnknownTarget { target: String },
    /// A defeater could not be written into the source as asked.
    #[error(transparent)]
    Raise(#[from] RaiseError),
    /// The target has no current view hash a decision could name.
    #[error("{}", unhashable(.id, .reason))]
    Unhashable { id: String, reason: BlockedReason },
    /// The target's content is not what the decision was taken on.
    #[error(
        "`{id}` has changed since it was shown: the decision names {expected} but the current \
         content hashes to {current}"
    )]
    Changed {
        id: String,
        expected: ViewHash,
        current: ViewHash,
    },
    /// The target is not on the side the decision was taken on.
    #[error(
        "`{id}` has changed since it was shown: it was on the {} side and is now on {}",
        .shown.name(),
        .current.map_or("neither side", |side| match side {
            Side::Pro => "the pro side",
            Side::Con => "the con side",
        })
    )]
    SideChanged {
        id: String,
        shown: Side,
        current: Option<Side>,
    },
    #[error(transparent)]
    LocalView(#[from] LocalViewError),
    #[error(transparent)]
    Target(#[from] InvalidTarget),
    #[error(transparent)]
    Record(#[from] RecordError),
    #[error(transparent)]
    RecordV2(#[from] v2::RecordError),
    /// A rule for what may be recorded refuses the operation.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// No objective reaches the target, so it is on neither side, and a v2
    /// record says which side its target is on.
    #[error("`{id}` is on neither side: no objective reaches it, so nothing can be recorded on it")]
    NoSide { id: String },
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The words of a reason a target is blocked for, as every front end says
/// it: `inka eval`, `inka review --list` and the page.
#[must_use]
pub fn blocked_words(reason: &BlockedReason) -> String {
    match reason {
        BlockedReason::MissingEvidence { target } => {
            format!("no imported test evidence provides `{target}`")
        }
        BlockedReason::NoEvidenceConfigured { target } => {
            format!("the project imports no test evidence: nothing provides `{target}`")
        }
        BlockedReason::VeriqNotEvaluated => "veriq evidence is not evaluated yet".to_owned(),
        BlockedReason::UntilExpired { until } => {
            format!("approvals no longer count: the current phase is past until:{until}")
        }
        BlockedReason::OnNeitherSide => {
            "no objective reaches it, so it is on neither side and takes no record".to_owned()
        }
    }
}

fn unhashable(id: &str, reason: &BlockedReason) -> String {
    match reason {
        BlockedReason::VeriqNotEvaluated => {
            format!("`{id}` is a veriq bind; veriq evidence is not evaluated yet")
        }
        BlockedReason::MissingEvidence { target } => format!(
            "bind `{id}` has no imported evidence for `{target}`; deliver the evidence first"
        ),
        BlockedReason::NoEvidenceConfigured { target } => format!(
            "bind `{id}` has no imported evidence for `{target}`: the project imports no test \
             evidence; configure it under `[evidence]` first"
        ),
        BlockedReason::UntilExpired { until } => {
            format!("`{id}` is past until:{until}; no approval of it counts")
        }
        BlockedReason::OnNeitherSide => format!(
            "`{id}` is on neither side: no objective reaches it, so nothing can be recorded on it"
        ),
    }
}

/// The view hash a decision on `node` recorded now would name.
///
/// # Errors
///
/// As [`current_local`].
pub(crate) fn current_hash(
    view: &ArgumentView,
    node: &ViewNode,
    evidence: &EvidenceSet,
) -> Result<ViewHash, DecideError> {
    Ok(current_local(view, node, evidence)?.view_hash())
}

/// The local view a decision on `node` recorded now would be made on.
///
/// # Errors
///
/// Returns [`DecideError::Unhashable`] for a bind whose evidence has not been
/// delivered or is not evaluated, and [`DecideError::LocalView`] when a
/// hand-built view cannot be hashed.
pub(crate) fn current_local<'a>(
    view: &'a ArgumentView,
    node: &'a ViewNode,
    evidence: &EvidenceSet,
) -> Result<LocalView<'a>, DecideError> {
    let interface = match interface_hash(node, evidence, view.format).map_err(local_view_error)? {
        Resolution::Hashable(interface) => interface,
        // Hashed with its reference.
        Resolution::WithoutEvidence(_) => None,
        Resolution::Blocked(reason) => {
            return Err(DecideError::Unhashable {
                id: node.id.clone(),
                reason,
            });
        }
    };
    Ok(LocalView::of_node(view, node, interface)?)
}

/// [`interface_hash`] fails only on a view that cannot be hashed.
fn local_view_error(error: EvalError) -> DecideError {
    match error {
        EvalError::LocalView(error) => DecideError::LocalView(error),
        other => unreachable!("resolving an interface hash reads no phase and no graph: {other}"),
    }
}

/// Builds the v1 record of `decision` on `node` at `view_hash` and appends
/// it to the reviewer's file: the write path of a project of format 1.
/// Nothing existing is rewritten or removed, and nothing is written if what
/// was read through the reviewer's storage has changed since (see
/// [`approvals::append`]).
///
/// The instant is passed in rather than read here, so the core stays free of
/// a clock.
///
/// # Errors
///
/// Returns [`DecideError::Record`] when the fields do not make a valid record
/// and [`DecideError::Store`] when the append fails.
fn record_decision<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    node: &ViewNode,
    view_hash: ViewHash,
    decision: Decision,
    timestamp: Timestamp,
) -> Result<Record, DecideError> {
    let fields = RecordFields {
        target: Target::new(node.mode, &node.id)?,
        view_hash,
        approver: reviewer.approver.to_owned(),
        key_id: reviewer.key_id.unwrap_or(reviewer.approver).to_owned(),
        timestamp,
        phase: reviewer.phase.to_owned(),
        until: None,
        policy_hash: None,
    };
    let record = match decision {
        Decision::Approve { comment } => Record::approve(fields, comment),
        Decision::Decline { comment } => Record::decline(fields, comment),
    }?;
    approvals::append(reviewer.storage, reviewer.approvals_dir, &record)?;
    Ok(record)
}

/// The word for the record a `decision` on `node` is written as: `approve`
/// or `decline` in a project of format 1; in one of format 2 `accept` on a
/// node of the pro side, `resolved` on one of the con side, and
/// `hold` for a decline.
#[must_use]
pub fn written_label(view: &ArgumentView, node: &ViewNode, decision: &Decision) -> &'static str {
    match (view.format, decision) {
        (Format::V1, Decision::Approve { .. }) => "approve",
        (Format::V1, Decision::Decline { .. }) => "decline",
        (Format::V2, Decision::Decline { .. }) => v2::Label::Hold.name(),
        (Format::V2, Decision::Approve { .. }) => {
            v2::Label::approval_on(node.side.unwrap_or(crate::graph::Side::Pro)).name()
        }
    }
}

/// The edges above each of `ids` in `view`: `[lister, listed]` id pairs,
/// from the nodes that list them up to the roots. A record's ancestry is
/// that of the node it is addressed to; a hold that covers a place another
/// hold does not reach records that of every node of its text.
///
/// Nearest first: the edges into `ids`, then the edges into the nodes that
/// list them, and so on, each edge once, and the edges of one step sorted
/// by lister and then listed. Edges of both lists are edges above a node.
pub(crate) fn ancestors_of(view: &ArgumentView, ids: &[&str]) -> Vec<[String; 2]> {
    let mut found: Vec<[String; 2]> = Vec::new();
    let mut reached: HashSet<&str> = ids.iter().copied().collect();
    let mut step: Vec<&str> = ids.to_vec();
    while !step.is_empty() {
        let mut edges: Vec<(&str, &str)> = view
            .edges
            .iter()
            .filter(|edge| step.contains(&edge.child.as_str()))
            .map(|edge| (edge.parent.as_str(), edge.child.as_str()))
            .collect();
        edges.sort_unstable();
        edges.dedup();
        step = Vec::new();
        for (lister, listed) in edges {
            found.push([lister.to_owned(), listed.to_owned()]);
            if reached.insert(lister) {
                step.push(lister);
            }
        }
    }
    found
}

/// Applies an operation: the one place a record is written, and with
/// [`page`], which is its counterpart for reading, the whole of what a front
/// end calls. `inka review`, `inka serve` and whatever comes after them read
/// and record through this pair and nothing else.
///
/// The operation is any of those a review is made of ([`Operation`]): the
/// five labels a record can carry, the hold a release or an abstain refers
/// to, and the reattachment of a hold. Whether it is recorded is for the
/// rules of the project's format:
///
/// - In a project of format 2 it passes through [`recording::apply`], which
///   writes the records it stands for — one, or the two of a reattachment —
///   or refuses it with the rule that is not met.
/// - In a project of format 1 an approval is recorded as an approval and a
///   hold, which there is a decline, as a decline, on the target whatever
///   its queue state: an extra approval or a veto is a judgement too, and
///   counting is eval's job. Nothing else can be said in that format, and
///   every other operation is refused.
///
/// A refused operation writes nothing.
///
/// The function is given the project it applies the operation to: where it
/// is, `project_dir`, and `argument`, as it was read through the reviewer's
/// storage. An operation that records a judgement reads the argument only;
/// one that writes to the argument itself needs its files, and there is one
/// function for both.
///
/// With `expected`, an operation on a node is recorded only if the node is
/// still what was shown — its current hash and its side ([`Expected`]) — the
/// guard a caller needs when the node was shown at one moment and judged at
/// a later one. In a project of format 2 a hash is given with the side: one
/// without it is refused. In a project of format 1, which has no sides, the
/// hash is given alone.
///
/// # Errors
///
/// Returns [`DecideError::Refused`] with the rule that refuses the
/// operation, [`DecideError::UnknownTarget`] when the view has no node the
/// operation names, [`DecideError::Changed`] when `expected` is not the
/// current hash, [`DecideError::SideChanged`] when it is not the node's
/// side, and otherwise whatever [`current_hash`],
/// [`record_decision`] or [`recording::apply`] return.
pub fn apply<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    project_dir: &Path,
    argument: &Argument,
    expected: impl Into<Expected>,
    operation: Operation,
    timestamp: Timestamp,
) -> Result<Records, DecideError> {
    // The one operation that writes to the argument: the source and the
    // records it stands for are one conditional write, or nothing.
    if let Operation::Raise(raise) = &operation {
        return recording::raise(
            reviewer,
            project_dir,
            argument,
            expected.into(),
            raise,
            timestamp,
        )
        .map(Records::V2);
    }
    judge(
        reviewer,
        &argument.view,
        &argument.evidence,
        expected.into(),
        operation,
        timestamp,
    )
}

/// [`apply`] for an operation that records a judgement and leaves the
/// argument as it is: it is decided on the view and the evidence alone. A
/// defeater cannot be written through it, and is refused.
fn judge<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    view: &ArgumentView,
    evidence: &EvidenceSet,
    expected: Expected,
    operation: Operation,
    timestamp: Timestamp,
) -> Result<Records, DecideError> {
    if view.format == Format::V2 {
        return recording::apply(reviewer, view, evidence, expected, operation, timestamp)
            .map(Records::V2);
    }
    let (target, decision) = match operation {
        Operation::Approve { target, comment } => (target, Decision::Approve { comment }),
        Operation::Hold {
            target,
            comment: Some(comment),
        } => (target, Decision::Decline { comment }),
        Operation::Hold { comment: None, .. } => {
            return Err(Refusal::CommentRequired {
                label: v2::Label::Hold,
            }
            .into());
        }
        Operation::Abstain { .. }
        | Operation::Dismiss { .. }
        | Operation::AbstainOnHold { .. }
        | Operation::Release { .. }
        | Operation::Reattach { .. }
        | Operation::Raise(_) => return Err(Refusal::Format1.into()),
        // A project of format 1 has no defeaters to register, and no holds
        // to cover.
        Operation::Register | Operation::Cover => return Ok(Records::V1(Vec::new())),
    };
    // A project of format 1 has no sides: one that is stated belongs to
    // nothing, and is not taken as if it had been read.
    if expected.side.is_some() {
        return Err(Refusal::SideInFormat1.into());
    }
    let Some(node) = view.node(&target) else {
        return Err(DecideError::UnknownTarget { target });
    };
    let local = current_local(view, node, evidence)?;
    let current = local.view_hash();
    // Only the hash is held.
    if let Some(expected) = expected.view_hash
        && expected != current
    {
        return Err(DecideError::Changed {
            id: node.id.clone(),
            expected,
            current,
        });
    }
    record_decision(reviewer, node, current, decision, timestamp)
        .map(|record| Records::V1(vec![record]))
}

/// Records `decision` on the target named `target`: [`apply`] for the two
/// decisions every format has, an approval and a decline, answered with the
/// record in the shape the two versions share. In a project of format 2 the
/// approval is an accept or a resolved by the side of the node, and the
/// decline a hold.
///
/// # Errors
///
/// As [`apply`].
///
/// # Panics
///
/// Never in practice: an approval or a decline that was recorded is one
/// record, with the shape of a v1 one.
pub fn decide<S: Storage>(
    reviewer: &Reviewer<'_, S>,
    view: &ArgumentView,
    evidence: &EvidenceSet,
    target: &str,
    expected: Option<ViewHash>,
    decision: Decision,
    timestamp: Timestamp,
) -> Result<Record, DecideError> {
    // The view given is the one the target was shown from, so the side it
    // was shown on is the one it has there: in a project of format 2 the
    // hash is held together with it. A node on neither side takes no
    // record, which the rules say for themselves.
    let shown = match (view.format, view.node(target).and_then(|node| node.side)) {
        (Format::V1, _) => expected.into(),
        (Format::V2, Some(side)) => Expected {
            view_hash: expected,
            side: expected.map(|_| side),
        },
        (Format::V2, None) => Expected::default(),
    };
    let target = target.to_owned();
    let operation = match decision {
        Decision::Approve { comment } => Operation::Approve { target, comment },
        Decision::Decline { comment } => Operation::Hold {
            target,
            comment: Some(comment),
        },
    };
    let written = judge(reviewer, view, evidence, shown, operation, timestamp)?;
    // What the callers of this function read of a record is what the two
    // versions share.
    let record = match written {
        Records::V1(mut written) => written.pop(),
        Records::V2(written) => written.first().and_then(records::as_counted),
    };
    Ok(record.expect("an approval or a decline is one record, with the shape of a v1 one"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::EdgeKind;
    use crate::storage::InMemory;
    use crate::view::{Deadline, Evidence, NodeComments, ViewEdge};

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
            key_id: approver.to_owned(),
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

    fn approve_all(view: &ArgumentView) -> Vec<Record> {
        view.nodes
            .iter()
            .map(|node| approve(node.mode, &node.id, hash_of(view, &node.id), "iwata"))
            .collect()
    }

    fn queued_ids(queue: &ReviewQueue) -> Vec<&str> {
        queue.items.iter().map(|item| item.id.as_str()).collect()
    }

    /// Where the tests' reviewer keeps records, in an [`InMemory`] storage.
    const STORE: &str = "project/approvals";

    fn reviewer(storage: &InMemory) -> Reviewer<'_, InMemory> {
        Reviewer {
            storage,
            approvals_dir: Path::new(STORE),
            approver: "iwata",
            key_id: None,
            phase: "M1",
            frontend: Frontend::Review,
        }
    }

    fn now() -> Timestamp {
        "2026-09-10T08:30:00Z".parse().expect("a valid timestamp")
    }

    fn approval() -> Decision {
        Decision::Approve { comment: None }
    }

    #[test]
    fn a_decision_is_appended_at_the_current_hash_under_the_reviewer() {
        // Arrange
        let view = chain();
        let storage = InMemory::new();

        // Act
        let record = decide(
            &reviewer(&storage),
            &view,
            &EvidenceSet::default(),
            "leaf",
            None,
            approval(),
            now(),
        )
        .expect("the decision records");

        // Assert
        assert_eq!(record.view_hash(), hash_of(&view, "leaf"));
        assert_eq!(record.key_id(), "iwata");
        assert_eq!(record.phase(), "M1");
        let stored =
            approvals::load_dir_with(Path::new(STORE), &storage).expect("the store reads back");
        assert_eq!(stored, [record]);
    }

    #[test]
    fn a_decision_on_content_that_changed_since_it_was_shown_is_refused_and_writes_nothing() {
        // Arrange: the hash on screen was the branch's, the target is the leaf.
        let view = chain();
        let storage = InMemory::new();
        let shown = hash_of(&view, "branch");

        // Act
        let error = decide(
            &reviewer(&storage),
            &view,
            &EvidenceSet::default(),
            "leaf",
            Some(shown),
            approval(),
            now(),
        )
        .expect_err("the hash on screen is not the current one");

        // Assert
        assert!(matches!(
            error,
            DecideError::Changed { expected, current, .. }
                if expected == shown && current == hash_of(&view, "leaf")
        ));
        let stored =
            approvals::load_dir_with(Path::new(STORE), &storage).expect("the store reads back");
        assert_eq!(stored, []);
    }

    #[test]
    fn a_decision_naming_the_current_hash_is_recorded() {
        // Arrange
        let view = chain();
        let storage = InMemory::new();

        // Act
        let result = decide(
            &reviewer(&storage),
            &view,
            &EvidenceSet::default(),
            "leaf",
            Some(hash_of(&view, "leaf")),
            Decision::Decline {
                comment: "not yet".to_owned(),
            },
            now(),
        );

        // Assert
        let record = result.expect("the hash matches");
        assert_eq!(record.label(), Label::Decline);
        assert_eq!(record.comment(), Some("not yet"));
    }

    #[test]
    fn a_decision_on_an_unknown_target_or_an_undelivered_bind_says_why() {
        // Arrange
        let view = view(vec![
            node("bound", Mode::Bind, "evidence says so", &[]),
            node("root", Mode::Objective, "the root claim", &["bound"]),
        ]);
        let storage = InMemory::new();
        let configured = EvidenceSet::configured_without_tests();
        let decide_with = |evidence: &EvidenceSet, target: &str| {
            decide(
                &reviewer(&storage),
                &view,
                evidence,
                target,
                None,
                approval(),
                now(),
            )
            .expect_err("no decision can be recorded")
            .to_string()
        };

        // Act & Assert
        assert_eq!(
            decide_with(&configured, "absent"),
            "no block named `absent` in the argument"
        );
        assert_eq!(
            decide_with(&configured, "bound"),
            "bind `bound` has no imported evidence for `tests/x.rs`; deliver the evidence first"
        );
        // The project imports no test evidence at all.
        assert_eq!(
            decide_with(&EvidenceSet::default(), "bound"),
            "bind `bound` has no imported evidence for `tests/x.rs`: the project imports no test \
             evidence; configure it under `[evidence]` first"
        );
    }

    #[test]
    fn a_fully_approved_argument_has_an_empty_queue() {
        // Arrange
        let view = chain();
        let records = approve_all(&view);

        // Act
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            None,
        )
        .expect("the queue derives");

        // Assert
        assert_eq!(queue, ReviewQueue::default());
    }

    #[test]
    fn every_bare_target_queues_as_missing_leaves_first() {
        // Arrange & Act
        let view = chain();
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert: leaves first, every state Missing, and the hash a decision
        // would bind to is the node's current hash.
        assert_eq!(queued_ids(&queue), ["leaf", "branch", "root"]);
        assert!(
            queue
                .items
                .iter()
                .all(|item| item.state == QueueState::Missing)
        );
        assert_eq!(queue.items[0].current_hash, hash_of(&view, "leaf"));
        assert_eq!(queue.blocked, []);
    }

    #[test]
    fn a_subtree_is_queued_whole_before_the_node_it_supports() {
        // Arrange: two subtrees whose ids sort against the tree's shape, and
        // children declared in an order that is not alphabetical.
        let view = view(vec![
            node(
                "a_root",
                Mode::Objective,
                "the root claim",
                &["z_left", "b_right"],
            ),
            node(
                "b_right",
                Mode::Structure,
                "the right claim",
                &["c_right_leaf"],
            ),
            node("c_right_leaf", Mode::Fiat, "right, taken as given", &[]),
            node("y_left_leaf", Mode::Fiat, "left, taken as given", &[]),
            node(
                "z_left",
                Mode::Structure,
                "the left claim",
                &["y_left_leaf", "x_left_leaf"],
            ),
            node("x_left_leaf", Mode::Fiat, "left again, taken as given", &[]),
        ]);

        // Act
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert: each structure follows its own leaves, siblings keep their
        // declared order, and the root comes last.
        assert_eq!(
            queued_ids(&queue),
            [
                "y_left_leaf",
                "x_left_leaf",
                "z_left",
                "c_right_leaf",
                "b_right",
                "a_root",
            ]
        );
    }

    #[test]
    fn a_shared_node_is_queued_once_under_its_first_parent() {
        // Arrange: both branches cite the same leaf.
        let view = view(vec![
            node("first", Mode::Structure, "the first claim", &["shared"]),
            node(
                "root",
                Mode::Objective,
                "the root claim",
                &["second", "first"],
            ),
            node(
                "second",
                Mode::Structure,
                "the second claim",
                &["own", "shared"],
            ),
            node("own", Mode::Fiat, "taken as given", &[]),
            node("shared", Mode::Fiat, "cited twice", &[]),
        ]);

        // Act
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert
        assert_eq!(
            queued_ids(&queue),
            ["own", "shared", "second", "first", "root"]
        );
    }

    #[test]
    fn satisfied_nodes_leave_the_order_of_the_rest_unchanged() {
        // Arrange: the middle of the chain is approved, its neighbours not.
        let view = chain();
        let records = vec![approve(
            Mode::Structure,
            "branch",
            hash_of(&view, "branch"),
            "iwata",
        )];

        // Act
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            None,
        )
        .expect("the queue derives");

        // Assert
        assert_eq!(queued_ids(&queue), ["leaf", "root"]);
    }

    #[test]
    fn a_target_others_approved_is_queued_for_a_reviewer_who_has_not() {
        // Arrange: iwata approved everything; sato has approved only the leaf.
        let view = chain();
        let mut records = approve_all(&view);
        records.push(approve(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "sato"));
        let queue_of = |reviewer: Option<&str>| {
            derive_queue(
                &view,
                &phases("M1"),
                &records,
                &EvidenceSet::default(),
                reviewer,
            )
            .expect("the queue derives")
        };

        // Act
        let sato = queue_of(Some("sato"));
        let iwata = queue_of(Some("iwata"));
        let nobody = queue_of(None);

        // Assert: sato is offered what only iwata approved, and nothing they
        // approved themselves; iwata and a queue without a reviewer see none.
        assert_eq!(queued_ids(&sato), ["branch", "root"]);
        assert!(sato.items.iter().all(|item| item.state
            == QueueState::ApprovedByOthers {
                approvers: vec!["iwata".to_owned()],
            }));
        assert_eq!(iwata, ReviewQueue::default());
        assert_eq!(nobody, ReviewQueue::default());
    }

    #[test]
    fn under_format_1_two_names_that_differ_in_case_are_two_approvers() {
        // Arrange: `alice` approved everything, and declined nothing.
        let view = chain();
        let records: Vec<Record> = view
            .nodes
            .iter()
            .map(|node| approve(node.mode, &node.id, hash_of(&view, &node.id), "alice"))
            .collect();
        let queue_of = |reviewer: &str| {
            derive_queue(
                &view,
                &phases("M1"),
                &records,
                &EvidenceSet::default(),
                Some(reviewer),
            )
            .expect("the queue derives")
        };

        // Act & Assert: nothing is left for `alice`, and all of it is left
        // for `Alice`, approved by another.
        assert_eq!(queued_ids(&queue_of("alice")), [] as [&str; 0]);
        let capital = queue_of("Alice");
        assert_eq!(queued_ids(&capital), ["leaf", "branch", "root"]);
        assert!(capital.items.iter().all(|item| item.state
            == QueueState::ApprovedByOthers {
                approvers: vec!["alice".to_owned()]
            }));
    }

    #[test]
    fn an_approval_of_earlier_content_does_not_count_as_the_reviewer_s_own() {
        // Arrange: sato approved an earlier wording of the leaf, iwata the
        // current one.
        let view = chain();
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        let records = vec![
            approve(Mode::Fiat, "leaf", old_hash, "sato"),
            approve(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "iwata"),
            approve(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "abe"),
        ];

        // Act
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            Some("sato"),
        )
        .expect("the queue derives");

        // Assert
        assert_eq!(
            queue.items[0],
            QueueItem {
                id: "leaf".to_owned(),
                mode: Mode::Fiat,
                current_hash: hash_of(&view, "leaf"),
                state: QueueState::ApprovedByOthers {
                    approvers: vec!["abe".to_owned(), "iwata".to_owned()],
                },
                without_evidence: None,
            }
        );
    }

    #[test]
    fn nodes_no_root_reaches_follow_the_rooted_ones_leaves_first() {
        // Arrange: an orphaned structure and its leaf beside the main chain.
        let view = view(vec![
            node(
                "a_orphan",
                Mode::Structure,
                "nothing cites this",
                &["b_orphan_leaf"],
            ),
            node("b_orphan_leaf", Mode::Fiat, "taken as given", &[]),
            node("branch", Mode::Structure, "the branch claim", &["leaf"]),
            node("leaf", Mode::Fiat, "taken as given", &[]),
            node("root", Mode::Objective, "the root claim", &["branch"]),
        ]);

        // Act
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert
        assert_eq!(
            queued_ids(&queue),
            ["leaf", "branch", "root", "b_orphan_leaf", "a_orphan"]
        );
    }

    #[test]
    fn blocked_targets_are_listed_leaves_first_too() {
        // Arrange: two undelivered binds whose ids sort against the tree.
        let view = view(vec![
            node("a_upper", Mode::Bind, "checked in CI", &["z_lower"]),
            node("root", Mode::Objective, "the root claim", &["a_upper"]),
            node("z_lower", Mode::Bind, "checked in CI", &[]),
        ]);

        // Act
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert
        let blocked: Vec<&str> = queue.blocked.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(blocked, ["z_lower", "a_upper"]);
    }

    #[test]
    fn a_cycle_in_a_hand_built_view_still_lists_every_node_once() {
        // Arrange: a checked project cannot contain a cycle; the walk must
        // end all the same.
        let view = view(vec![
            node("a", Mode::Structure, "leans on b", &["b"]),
            node("b", Mode::Structure, "leans on a", &["a"]),
        ]);

        // Act
        let order: Vec<&str> = leaves_first(&view)
            .into_iter()
            .map(|node| node.id.as_str())
            .collect();

        // Assert
        assert_eq!(order, ["b", "a"]);
    }

    #[test]
    fn editing_a_description_returns_the_target_and_its_direct_parent_as_stale() {
        // Arrange: approvals bound to the original wording, then the leaf's
        // contract changes.
        let before = chain();
        let records = approve_all(&before);
        let after = view(vec![
            node("branch", Mode::Structure, "the branch claim", &["leaf"]),
            node("leaf", Mode::Fiat, "taken as given, but edited", &[]),
            node("root", Mode::Objective, "the root claim", &["branch"]),
        ]);

        // Act
        let queue = derive_queue(
            &after,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            None,
        )
        .expect("the queue derives");

        // Assert: exactly the leaf and its direct parent come back, as Stale.
        assert_eq!(queued_ids(&queue), ["leaf", "branch"]);
        assert!(queue.items.iter().all(|item| item.state
            == QueueState::Stale {
                approvers: vec!["iwata".to_owned()],
            }));
    }

    #[test]
    fn a_declined_target_is_shown_as_declined() {
        // Arrange: approved everywhere, then one veto on the current leaf.
        let view = chain();
        let mut records = approve_all(&view);
        records.push(decline(
            Mode::Fiat,
            "leaf",
            hash_of(&view, "leaf"),
            "sato",
            "the margin math is wrong",
        ));

        // Act
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            None,
        )
        .expect("the queue derives");

        // Assert
        assert_eq!(queued_ids(&queue), ["leaf"]);
        assert_eq!(
            queue.items[0].state,
            QueueState::Declined {
                by: vec!["sato".to_owned()],
                undecided: false,
            }
        );
    }

    #[test]
    fn a_target_others_declined_takes_the_decision_of_a_reviewer_who_has_recorded_none() {
        // Arrange: iwata approved the leaf, sato declined it; abe has said
        // nothing of its current content, only of an earlier wording.
        let view = chain();
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        let leaf = hash_of(&view, "leaf");
        let records = vec![
            approve(Mode::Fiat, "leaf", leaf, "iwata"),
            decline(Mode::Fiat, "leaf", leaf, "sato", "the margin math is wrong"),
            approve(Mode::Fiat, "leaf", old_hash, "abe"),
        ];
        let state_for = |reviewer: Option<&str>| {
            derive_queue(
                &view,
                &phases("M1"),
                &records,
                &EvidenceSet::default(),
                reviewer,
            )
            .expect("the queue derives")
            .items
            .into_iter()
            .find(|item| item.id == "leaf")
            .expect("a declined target is queued")
            .state
        };
        let declined = |undecided: bool| QueueState::Declined {
            by: vec!["sato".to_owned()],
            undecided,
        };

        // Act & Assert: abe may still judge it; the one who declined it, the
        // one who approved it and a queue without a reviewer may not.
        assert_eq!(state_for(Some("abe")), declined(true));
        assert!(state_for(Some("abe")).takes_decision());
        assert_eq!(state_for(Some("sato")), declined(false));
        assert_eq!(state_for(Some("iwata")), declined(false));
        assert_eq!(state_for(None), declined(false));
        assert!(!state_for(None).takes_decision());
    }

    #[test]
    fn an_expired_target_is_blocked_not_queued() {
        // Arrange: a new approval would not count past the deadline, so the
        // queue must not invite one.
        let mut nodes = vec![node("leaf", Mode::Fiat, "holds until the freeze", &[])];
        nodes[0].deadline = Some(Deadline {
            until: "M2".to_owned(),
            promote: None,
        });
        let view = view(nodes);

        // Act
        let queue = derive_queue(&view, &phases("M3"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert
        assert_eq!(queue.items, []);
        assert_eq!(
            queue.blocked,
            [BlockedItem {
                id: "leaf".to_owned(),
                mode: Mode::Fiat,
                reasons: vec![BlockedReason::UntilExpired {
                    until: "M2".to_owned(),
                }],
                held_by: Vec::new(),
            }]
        );
    }

    #[test]
    fn a_bind_without_imported_evidence_is_blocked() {
        // Arrange & Act: the project imports evidence that lacks the test.
        let view = view(vec![node("tested", Mode::Bind, "checked in CI", &[])]);
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &[],
            &EvidenceSet::configured_without_tests(),
            None,
        )
        .expect("the queue derives");

        // Assert: no interface hash, so nothing to decide on.
        assert_eq!(queue.items, []);
        assert_eq!(
            queue.blocked,
            [BlockedItem {
                id: "tested".to_owned(),
                mode: Mode::Bind,
                reasons: vec![BlockedReason::MissingEvidence {
                    target: "tests/x.rs".to_owned(),
                }],
                held_by: Vec::new(),
            }]
        );

        // A project that imports no test evidence is blocked for that, in
        // other words.
        let none = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");
        let reason = &none.blocked[0].reasons[0];
        assert_eq!(
            *reason,
            BlockedReason::NoEvidenceConfigured {
                target: "tests/x.rs".to_owned(),
            }
        );
        assert_eq!(
            blocked_words(reason),
            "the project imports no test evidence: nothing provides `tests/x.rs`"
        );
    }

    #[test]
    fn a_node_on_neither_side_is_blocked_for_that_first_and_then_for_every_other_reason() {
        // Arrange: in a project of format 2, in M2, two nodes no objective
        // reaches and that are past until:M1 — a bind without its evidence
        // and a fiat — and a bind on veriq evidence that is.
        let deadline = || {
            Some(Deadline {
                until: "M1".to_owned(),
                promote: None,
            })
        };
        let mut tested = node("tested", Mode::Bind, "checked in CI", &[]);
        tested.deadline = deadline();
        let mut given = node("given", Mode::Fiat, "taken as given", &[]);
        given.deadline = deadline();
        let mut orphan_calc = node("orphan_calc", Mode::Bind, "verified by calc", &[]);
        orphan_calc.evidence = Some(Evidence {
            kind: EvidenceKind::Veriq,
            target: "calc/margin".to_owned(),
        });
        orphan_calc.deadline = deadline();
        let mut view = view(vec![tested, given, orphan_calc]);
        view.format = crate::manifest::Format::V2;

        // Act
        let queue = derive_queue(&view, &phases("M2"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert: on neither side first, then as `inka eval` gives them; a
        // bind on veriq evidence for that alone, not for its deadline.
        let reasons = |id: &str| -> Vec<BlockedReason> {
            queue
                .blocked
                .iter()
                .find(|item| item.id == id)
                .expect("blocked")
                .reasons
                .clone()
        };
        let expired = || BlockedReason::UntilExpired {
            until: "M1".to_owned(),
        };
        assert_eq!(
            reasons("tested"),
            [
                BlockedReason::OnNeitherSide,
                expired(),
                BlockedReason::NoEvidenceConfigured {
                    target: "tests/x.rs".to_owned(),
                },
            ]
        );
        assert_eq!(reasons("given"), [BlockedReason::OnNeitherSide, expired()]);
        // A bind on veriq evidence takes records in format 2: its deadline
        // is what takes them away, and is said before the evidence.
        assert_eq!(
            reasons("orphan_calc"),
            [
                BlockedReason::OnNeitherSide,
                expired(),
                BlockedReason::VeriqNotEvaluated
            ]
        );
    }

    #[test]
    fn a_veriq_bind_past_its_until_is_blocked_for_its_deadline_then_its_evidence() {
        // Arrange: a bind on veriq evidence, on the pro side, past until:M1.
        let mut calc = node("calc", Mode::Bind, "verified by calc", &[]);
        calc.evidence = Some(Evidence {
            kind: EvidenceKind::Veriq,
            target: "calc/margin".to_owned(),
        });
        calc.deadline = Some(Deadline {
            until: "M1".to_owned(),
            promote: None,
        });
        calc.side = Some(Side::Pro);
        let mut view = view(vec![calc]);
        view.format = crate::manifest::Format::V2;

        // Act
        let queue = derive_queue(&view, &phases("M2"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert: a bind on veriq evidence takes records in format 2, so
        // its deadline is what blocks it, said first, then the evidence.
        // `inka eval` gives the two in the same order.
        assert_eq!(
            queue.blocked[0].reasons,
            [
                BlockedReason::UntilExpired {
                    until: "M1".to_owned(),
                },
                BlockedReason::VeriqNotEvaluated
            ]
        );
    }

    #[test]
    fn a_bind_past_its_until_without_imported_evidence_is_blocked_for_both_in_the_order_of_eval() {
        // Arrange: a bind toward M1, in M2, whose evidence is not imported.
        let mut nodes = vec![node("tested", Mode::Bind, "checked in CI", &[])];
        nodes[0].deadline = Some(Deadline {
            until: "M1".to_owned(),
            promote: None,
        });
        let view = view(nodes);

        // Act
        let queue = derive_queue(&view, &phases("M2"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert: the deadline, then the evidence, as `inka eval` gives them.
        assert_eq!(
            queue.blocked,
            [BlockedItem {
                id: "tested".to_owned(),
                mode: Mode::Bind,
                reasons: vec![
                    BlockedReason::UntilExpired {
                        until: "M1".to_owned(),
                    },
                    BlockedReason::NoEvidenceConfigured {
                        target: "tests/x.rs".to_owned(),
                    },
                ],
                held_by: Vec::new(),
            }]
        );
    }

    #[test]
    fn a_veriq_bind_is_blocked_as_not_evaluated() {
        // Arrange
        let mut nodes = vec![node("calc", Mode::Bind, "verified by calc", &[])];
        nodes[0].evidence = Some(Evidence {
            kind: EvidenceKind::Veriq,
            target: "calc/margin".to_owned(),
        });
        let view = view(nodes);

        // Act
        let queue = derive_queue(&view, &phases("M1"), &[], &EvidenceSet::default(), None)
            .expect("the queue derives");

        // Assert
        assert_eq!(
            queue.blocked,
            [BlockedItem {
                id: "calc".to_owned(),
                mode: Mode::Bind,
                reasons: vec![BlockedReason::VeriqNotEvaluated],
                held_by: Vec::new(),
            }]
        );
    }

    #[test]
    fn the_queue_and_eval_agree_on_which_approvals_are_live() {
        // Arrange: one stale approval, one live, one decline — the shared
        // validity function must sort them the same way eval does.
        let view = chain();
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        let records = vec![
            approve(Mode::Fiat, "leaf", old_hash, "iwata"),
            approve(Mode::Structure, "branch", hash_of(&view, "branch"), "iwata"),
            decline(
                Mode::Objective,
                "root",
                hash_of(&view, "root"),
                "sato",
                "not yet",
            ),
        ];

        // Act
        let queue = derive_queue(
            &view,
            &phases("M1"),
            &records,
            &EvidenceSet::default(),
            None,
        )
        .expect("the queue derives");
        let evaluation =
            crate::eval::evaluate(&view, &phases("M1"), &records, &EvidenceSet::default())
                .expect("evaluation runs");

        // Assert: branch is satisfied in both; leaf stale, root declined, and
        // eval blames exactly the queued targets.
        assert_eq!(queued_ids(&queue), ["leaf", "root"]);
        let blamed: Vec<&str> = evaluation
            .blame
            .iter()
            .map(|blame| blame.node.as_str())
            .collect();
        assert_eq!(blamed, ["leaf", "root"]);
    }
}

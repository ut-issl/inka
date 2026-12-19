//! The review queue: which acceptance targets need a decision right now.
//!
//! `inka review` walks every acceptance target — objective, structure, fiat and
//! bind nodes alike — and asks the same question evaluation asks: does a valid
//! acceptance cover the current content? The judgement is the counting rule
//! [`crate::counting`] gives evaluation, so the queue and the evaluation can
//! never disagree about which acceptances are live.
//!
//! A target enters the queue when it is missing an acceptance, when its
//! acceptances cover only earlier content, or when a hold is in force on it.
//! The way out of a hold is its release, not another acceptance, so a held
//! target is listed whoever reads the queue.
//!
//! The queue is one reviewer's: every reviewer is entitled to judge every
//! target, whatever the others have said of it. A target someone else's
//! acceptance already satisfies still enters the queue of a reviewer who has
//! not accepted its current content, and leaves it when they do. A target
//! someone else holds is theirs to deal with until they have released the
//! hold or abstained on it. Derived for no reviewer in particular, the queue
//! holds exactly the targets evaluation blames, satisfied targets stay out,
//! and a held target is information only.
//!
//! Some unestablished targets cannot be acted on from the queue at all: a bind
//! whose evidence has not been delivered has no interface hash and therefore
//! no current view hash to accept, a veriq bind is not evaluated yet, and a
//! node whose `until:` has expired would not be helped by a new acceptance.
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

use crate::argument::Argument;
use crate::counting::{self, HoldRuling, Reviewing};
use crate::eval::{
    EvalError, Evaluation, PhaseOrder, Standing, evaluate, expired_deadline, rule_of,
};
use crate::evidence::EvidenceSet;
use crate::graph::Side;
use crate::hash::{InterfaceHash, LocalView, LocalViewError, StoredView, ViewHash};
use crate::identity::{Device, Issuers, SignError, SignatureError};
use crate::judge::{Judge, judges_of};
use crate::manifest::{Format, PhasesSection};
use crate::policy::ast::Policy;
use crate::policy::canonical::Canonical;
use crate::record::v2::{self, Frontend};
use crate::record::{InvalidTarget, Timestamp};
use crate::recording;
use crate::records::{self, Records, StoreError};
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
    NotAccepted,
    /// Acceptances exist, but only for earlier content.
    ChangedSinceAccepted {
        /// Who accepted an earlier version, and where, as judges are listed
        /// ([`crate::judge::judges_of`]).
        by: Vec<Judge>,
    },
    /// Acceptances cover the current content, but none of them is the
    /// reviewer's own. Evaluation is satisfied, or the rules of the policy
    /// ask for more acceptances than these; the reviewer has still not
    /// judged the target. Derived for no reviewer, it is the second case
    /// only.
    AcceptedByOthers {
        /// Who accepted the current content, and where, as judges are
        /// listed.
        by: Vec<Judge>,
    },
    /// A hold is in force on the target. It stays until a release names
    /// it; neither an acceptance nor an edit of the target ends it.
    OnHold {
        /// Who holds the target, and where, as judges are listed.
        by: Vec<Judge>,
        /// Whether the reviewer has yet to deal with a hold in force on the
        /// target. `false` when the queue is derived for no reviewer.
        undecided: bool,
    },
}

impl QueueState {
    /// Whether a walk of the queue offers the target for a decision. Only a
    /// held target the reviewer has already dealt with, or that is read for
    /// no reviewer, is listed for information alone.
    #[must_use]
    pub const fn takes_decision(&self) -> bool {
        !matches!(
            self,
            QueueState::OnHold {
                undecided: false,
                ..
            }
        )
    }

    /// Whether an acceptance of the target is offered where the target is
    /// offered for a decision. It is not while a hold is in force on the
    /// target: the rules refuse an accept or a resolved there until every
    /// hold on it is released ([`recording::Refusal::OnHold`]), and a front
    /// end does not offer what the rules refuse. What they take on such a
    /// target is still offered: a hold of the reviewer's own.
    ///
    /// This is read off the state the queue already gives: a target on hold
    /// is one a hold is in force on, placed by the same
    /// [`crate::counting::place`] the rule asks.
    #[must_use]
    pub const fn offers_acceptance(&self) -> bool {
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
    /// The node's `until:` has expired; no new acceptance would count.
    UntilExpired {
        /// The phase the node was accepted toward.
        until: String,
    },
    /// No objective reaches the node, so it is on neither side, and a record
    /// says which side its target is on: nothing can be recorded on it.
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
    /// Who holds the target, and where, as judges are listed: a hold is in
    /// force on a target whether or not a decision can be recorded on it.
    /// Empty when none is.
    pub held_by: Vec<Judge>,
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
/// `reviewer` is whose queue it is. A target the acceptances of others satisfy
/// is queued for a reviewer who has not accepted its current content, as
/// [`QueueState::AcceptedByOthers`], and a target others hold is theirs to
/// deal with until they have released the hold or abstained on it. With
/// `None` no satisfied target is queued, no held target takes a decision, and
/// the
/// queue is the same for everyone.
///
/// # Errors
///
/// Returns an [`EvalError`] when the current phase or a node's `until:` phase
/// is not in the declared order, or when a hand-built view names a bind
/// without an evidence reference. A view projected from a checked project
/// only trips the phase errors.
/// A target a hold is in force on is queued as on hold; one that is
/// blocked is listed as blocked, with who holds it.
pub fn derive_queue(
    view: &ArgumentView,
    phases: &PhasesSection,
    policy: Option<&Policy>,
    records: &Records,
    evidence: &EvidenceSet,
    reviewer: Option<&str>,
) -> Result<ReviewQueue, EvalError> {
    derive_queue_for(
        view,
        phases,
        policy,
        records,
        evidence,
        reviewer.map(Reviewing::unsigned),
    )
}

/// [`derive_queue`] for a session told apart as [`Reviewing`] says: one that
/// signs what it records owns its signed records.
///
/// # Errors
///
/// As [`derive_queue`].
pub fn derive_queue_for(
    view: &ArgumentView,
    phases: &PhasesSection,
    policy: Option<&Policy>,
    records: &Records,
    evidence: &EvidenceSet,
    reviewer: Option<Reviewing<'_>>,
) -> Result<ReviewQueue, EvalError> {
    let order = PhaseOrder::new(phases)?;
    let rule = rule_of(view, &order, policy, records, evidence)?;
    derive_queue_by(view, evidence, reviewer, &rule, &order)
}

/// Every reason `node`, which takes no record, is blocked for: on neither
/// side first, then a deadline that has passed, then the evidence that is
/// not there. A bind on veriq evidence takes records, so its deadline is said
/// as any other's.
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
    reviewer: Option<Reviewing<'_>>,
    rule: &crate::counting::Counting<'_>,
    order: &PhaseOrder,
) -> Result<ReviewQueue, EvalError> {
    let mut queue = ReviewQueue::default();
    for node in leaves_first(view) {
        // What `decide` would refuse is not offered for a decision: a node
        // on neither side, and one without a hash, with every reason it is
        // blocked for.
        let neither_side = node.side.is_none();
        let resolution = interface_hash(node, evidence)?;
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
                acceptors,
            } => {
                // Whether one of the acceptances is the reviewer's own
                // is asked of the identity of the session; the names
                // of all who accepted are for showing.
                if let Some(reviewer) = reviewer
                    && !acceptors.iter().any(|acceptor| acceptor.is(reviewer))
                {
                    queue.push_item(
                        node,
                        current_hash,
                        QueueState::AcceptedByOthers { by: approvers },
                        without_evidence.clone(),
                    );
                }
            }
            // Acceptances count, but the rules of the policy ask for more:
            // the target waits for another reviewer's acceptance. It stays
            // with a reviewer who has none that every rule keeps, and
            // leaves the queue of one who has, as a satisfied target does.
            Standing::Unmet {
                approvers,
                acceptors,
                ..
            } => {
                if !reviewer
                    .is_some_and(|reviewer| acceptors.iter().any(|acceptor| acceptor.is(reviewer)))
                {
                    queue.push_item(
                        node,
                        current_hash,
                        QueueState::AcceptedByOthers { by: approvers },
                        without_evidence.clone(),
                    );
                }
            }
            Standing::Missing => {
                queue.push_item(
                    node,
                    current_hash,
                    QueueState::NotAccepted,
                    without_evidence.clone(),
                );
            }
            Standing::Stale { approvers } => {
                queue.push_item(
                    node,
                    current_hash,
                    QueueState::ChangedSinceAccepted { by: approvers },
                    without_evidence.clone(),
                );
            }
            // The deadline first: past it no acceptance would count,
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
            Standing::Stopped { by, .. } => {
                // A target on hold stays with a reviewer who has neither
                // released nor abstained on each hold in force on it.
                let state = QueueState::OnHold {
                    by,
                    undecided: reviewer
                        .is_some_and(|reviewer| rule.holds_to_deal_with(node, reviewer)),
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
/// node it argues against, as a supporter is before the node it supports.
/// Roots are taken in the view's order. A node several
/// parents share is placed where the first of them reaches it. Nodes no root reaches follow, walked the same way in the
/// view's node order, so nothing is left out. A child the view does not
/// define is skipped, and a cycle in a hand-built view is cut where the walk
/// meets a node it has already entered.
pub(crate) fn leaves_first(view: &ArgumentView) -> Vec<&ViewNode> {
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
    /// abstain and a dismissal, and no acceptance.
    WithoutEvidence(BlockedReason),
    Blocked(BlockedReason),
}

/// Resolves the interface hash a node's view hash folds in, mirroring how
/// evaluation treats binds: delivered test evidence hashes; anything else is
/// hashed with its reference.
fn interface_hash(node: &ViewNode, evidence: &EvidenceSet) -> Result<Resolution, EvalError> {
    Ok(match plain_interface_hash(node, evidence)? {
        Resolution::Blocked(reason) => Resolution::WithoutEvidence(reason),
        resolution => resolution,
    })
}

/// Why the evidence of `node`, a bind, is not there; `None` for a node whose
/// evidence is imported and for a node that is not a bind.
pub(crate) fn without_evidence(node: &ViewNode, evidence: &EvidenceSet) -> Option<BlockedReason> {
    match interface_hash(node, evidence) {
        Ok(Resolution::WithoutEvidence(reason)) => Some(reason),
        _ => None,
    }
}

/// [`interface_hash`] before a bind without its evidence is given its
/// reference: evidence that is not there blocks the node.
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

/// Generates the data of a page: reads the records in `records_dir`
/// through `reader`, and evaluates `argument` and derives its review queue
/// against them. The one place a page is computed; [`decide`] is its
/// counterpart for recording.
///
/// A front end that goes on to record from the page passes the storage it
/// records through, so that the write is conditional on the records the
/// page was computed from.
///
/// `reviewer` is whose review queue the page carries (see [`derive_queue`]):
/// a reviewer is also offered the targets only others have accepted. `None`
/// reads the queue that is the same for everyone.
///
/// Signed records are verified under `issuers`.
///
/// # Errors
///
/// Returns [`PageError::Store`] when the records cannot be read, and
/// [`PageError::Eval`] with what evaluation or the queue reports. A project
/// that loads can still trip it: loading does not check that every `until:`
/// names a declared phase, `inka check` does.
pub fn page(
    argument: &Argument,
    records_dir: &Path,
    reader: &dyn ReadText,
    reviewer: Option<&str>,
    issuers: &Issuers,
) -> Result<PageData, PageError> {
    page_for(
        argument,
        records_dir,
        reader,
        reviewer.map(Reviewing::unsigned),
        issuers,
    )
}

/// [`page`] for a session told apart as [`Reviewing`] says: one that signs
/// what it records sees its own signed judgements as its own.
///
/// # Errors
///
/// As [`page`].
pub fn page_for(
    argument: &Argument,
    records_dir: &Path,
    reader: &dyn ReadText,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
) -> Result<PageData, PageError> {
    let Argument {
        manifest,
        evidence,
        view,
        policy,
        ..
    } = argument;
    let records = records::load_with(records_dir, view.format, reader, issuers)?;
    let evaluation = evaluate(view, &manifest.phases, policy.as_ref(), &records, evidence)?;
    let queue = derive_queue_for(
        view,
        &manifest.phases,
        policy.as_ref(),
        &records,
        evidence,
        reviewer,
    )?;
    let recorded = reviewed(
        argument,
        &records,
        &evaluation,
        records_dir,
        reader,
        reviewer,
    );
    // A blocked node takes no record as the argument stands, whatever
    // blocks it: evidence that is not there, a deadline that has passed.
    let blocked: HashSet<&str> = queue.blocked.iter().map(|item| item.id.as_str()).collect();
    let targets: Vec<String> = leaves_first(view)
        .into_iter()
        .filter(|node| node.side.is_some())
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
/// store for the holds in force and for the page's reviewer.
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
    /// The unreleased holds the reviewer has released, by identifier: their
    /// releases did not meet the `release` rules on the hold.
    pub released: HashSet<String>,
    /// Who holds each node a hold is in force on, by its id, as judges are
    /// listed ([`crate::judge::judges_of`]).
    pub holders: HashMap<String, Vec<Judge>>,
    /// Who would still hold a node were one hold on it released, by the id
    /// of the node and the identifier of the hold, as judges are listed.
    pub remaining_holders: HashMap<(String, String), Vec<Judge>>,
    /// The reviewer's last judgement on each node as it reads now, by id.
    pub own: HashMap<String, wire::OwnJudgement>,
    /// The local view of each node as the reviewer last accepted it, by id,
    /// when that is not the one it has now and they have not judged it as
    /// it reads now.
    pub accepted_before: HashMap<String, StoredView>,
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
    reviewer: Option<Reviewing<'_>>,
) -> Reviewed {
    let loaded = records;
    let records = records.on_nodes();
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
    // The page is read after the evaluation, which reads the policy the
    // ruling does: it reads here as it read there.
    if let Ok(ruling) = HoldRuling::of(argument, loaded) {
        found.unregistered = crate::recording::unregistered(&ruling, records);
        found.uncovered = crate::recording::uncovered(&ruling, records);
    }
    found.not_stored = found
        .uncovered
        .iter()
        .map(|gap| {
            gap.held_text
                .is_some_and(|(_, hash)| stored(hash).is_none())
        })
        .collect();
    let held = holds_by_id(records);
    // Who holds each node, and who would were one of its holds released:
    // worked out here, by the rule a person is told apart by, so that no
    // front end groups the holders of a node itself.
    let mut on: HashMap<&str, Vec<&v2::Record>> = HashMap::new();
    for hold in &evaluation.holds {
        let Some(record) = held.get(&hold.id) else {
            continue;
        };
        // A hold the `hold` rules of a node leave out holds nothing there.
        for node in &hold.in_force_on {
            if !hold.left_out_on.iter().any(|left| &left.node == node) {
                on.entry(node.as_str()).or_default().push(record);
            }
        }
    }
    for (node, holds) in &on {
        found
            .holders
            .insert((*node).to_owned(), judges_of(holds.iter().copied()));
        for released in holds {
            found.remaining_holders.insert(
                ((*node).to_owned(), released.id().to_string()),
                judges_of(
                    holds
                        .iter()
                        .copied()
                        .filter(|other| other.id() != released.id()),
                ),
            );
        }
    }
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
        if reviewer.is_some_and(|reviewer| counting::released_by(records, record.id(), reviewer)) {
            found.released.insert(hold.id.clone());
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
            counting::accepted_before(records, node.mode, &node.id, hash, reviewer)
                .and_then(|record| stored(record.view_hash()))
        {
            if let Some(changed) = difference(&view, &argument.view, node, &argument.evidence) {
                found.differences.insert(node.id.clone(), changed);
            }
            found.accepted_before.insert(node.id.clone(), view);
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

/// Checks that the records in `records_dir`, the store of a project of
/// `format`, read through `reader`, can be read, and nothing else: no
/// argument is evaluated and no page is generated.
///
/// [`apply`] appends to the reviewer's own file and reads no other, so it
/// records whatever state the rest of the store is in. A front end that must
/// not record into a store that does not read, and has generated no [`page`]
/// to tell it so, asks here first — through the storage it records through,
/// which also makes the write conditional on every record read here.
///
/// # Errors
///
/// Returns the [`StoreError`] reading the records reports.
pub fn check_store(
    records_dir: &Path,
    format: Format,
    reader: &dyn ReadText,
    issuers: &Issuers,
) -> Result<(), StoreError> {
    records::load_to_record_with(records_dir, format, reader, issuers).map(|_| ())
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
    /// of the project, `records/`.
    pub records_dir: &'a Path,
    /// Who is reviewing.
    pub approver: &'a str,
    /// The project's current phase, which every record carries; empty in a
    /// project of format 3 without phases, whose records v3 then name none.
    pub phase: &'a str,
    /// The policy in the file of a project of format 3, as the argument was
    /// read with it ([`crate::argument::Argument::policy_canonical`]): a record v3 on
    /// a node names its version, and a record on a part names one of its
    /// parts and stores it. `None` in a project without a policy, and in
    /// every project of format 2.
    pub policy_canonical: Option<&'a Canonical>,
    /// The front end the decision is made in, which a record names.
    pub frontend: Frontend,
    /// The issuer keys the signed records of the store are verified under.
    pub issuers: &'a Issuers,
    /// The key and the certificate every record written is signed with, or
    /// `None` to write them unsigned. A signed record is written only if it
    /// verifies under `issuers`, so `approver` must be the certificate's
    /// reviewer and the instant of the decision within its validity.
    pub device: Option<&'a Device>,
}

impl<'a, S> Reviewer<'a, S> {
    /// Who the reviewer is as a session: one that signs with its device
    /// owns the signed records of the certificate's reviewer, and one that
    /// does not the unsigned records under its name.
    #[must_use]
    pub fn reviewing(&self) -> Reviewing<'a> {
        match self.device {
            Some(device) => Reviewing::signed(device.signer()),
            None => Reviewing::unsigned(self.approver),
        }
    }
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
    RecordV2(#[from] v2::RecordError),
    /// A rule for what may be recorded refuses the operation.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// No objective reaches the target, so it is on neither side, and a v2
    /// record says which side its target is on.
    #[error("`{id}` is on neither side: no objective reaches it, so nothing can be recorded on it")]
    NoSide { id: String },
    /// A record on a part of the policy was asked for in a project that
    /// has no policy, or of format 2.
    #[error("the project has no policy: a part of the policy is recorded on in format 3 only")]
    NoPolicy,
    /// The policy in the file has no part of that name.
    #[error("the policy has no part `{part}`")]
    UnknownPart { part: String },
    /// The policy in the file has more than one part of that name — two
    /// rules under one heading, which load and which `inka check` reports —
    /// and a record names a part by its name.
    #[error(
        "the policy has more than one part `{part}`: a record names a part by its name, and \
         would not say which of them it is on; `inka check` reports the parts that share a \
         name, and the part is recorded on once the policy has one of that name"
    )]
    AmbiguousPart { part: String },
    /// A record on a part of the policy was asked for under a device that
    /// holds a certificate alone: its key signs outside the core, where no
    /// record on a part is signed, so the draft would stay in the store
    /// unsigned under a certificate, and the store would no longer load.
    #[error(
        "a record on a part of the policy is written signed with the key on this device, or \
         unsigned: this device holds a certificate alone, and a record on a part is not signed \
         where its key is kept; nothing was written"
    )]
    PartUnderCertificateAlone,
    /// The version a record on a part of the policy states as the one the
    /// policy in the file replaces is not a formal version: not stored, or
    /// lacking acceptances, or kept out by a hold.
    #[error(
        "the policy in the file cannot replace {version}: it is not a formal version of the policy"
    )]
    ReplacedVersionNotFormal { version: ViewHash },
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The policy cannot be read for what it says of holds: a rule names a
    /// phase that is not declared. `inka check` reports it.
    #[error(transparent)]
    Policy(EvalError),
    /// The record could not be signed with the key on the device.
    #[error("the record cannot be signed: {0}")]
    Sign(#[from] SignError),
    /// The record signed with the key on the device does not verify: the
    /// certificate expired since the session started, say.
    #[error(
        "the record signed with the certificate on this device does not verify: {0}; \
         `inka auth` gets a new certificate"
    )]
    Signature(#[from] SignatureError),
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
            format!("acceptances no longer count: the current phase is past until:{until}")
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
            format!("`{id}` is past until:{until}; no acceptance of it counts")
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
    let interface = match interface_hash(node, evidence).map_err(local_view_error)? {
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
/// to, the reattachment of a hold, and a defeater raised into the source.
/// It passes through [`recording::apply_to`], or [`recording::raise`] for a
/// defeater, which writes the records it stands for — one, or the two of a
/// reattachment — or refuses it with the rule that is not met. A refused
/// operation writes nothing.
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
/// a later one. A hash is given with the side: one without it is refused.
///
/// # Errors
///
/// Returns [`DecideError::Refused`] with the rule that refuses the
/// operation, [`DecideError::UnknownTarget`] when the view has no node the
/// operation names, [`DecideError::Changed`] when `expected` is not the
/// current hash, [`DecideError::SideChanged`] when it is not the node's
/// side, and otherwise whatever [`current_hash`] or [`recording::apply_to`]
/// return.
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
        .map(|written| Records::on_nodes_of(argument.view.format, written));
    }
    // An operation that records a judgement and leaves the argument as it
    // is: it is decided on the view, the evidence and what the policy says
    // of holds.
    recording::apply_to(reviewer, argument, expected.into(), operation, timestamp)
        .map(|written| Records::on_nodes_of(argument.view.format, written))
}

/// A step of what a session does when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartStep {
    /// The holds on the defeaters that are not registered.
    Registering,
    /// The holds on the places a hold does not reach.
    Covering,
}

/// How far the start of a session came when it could not finish: what was
/// written before the step that failed, which stays written, the step, and
/// why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailed<T> {
    /// What was written, which stays written.
    pub done: Vec<T>,
    /// The step that failed.
    pub step: StartStep,
    /// Why.
    pub message: String,
}

impl<T> std::fmt::Display for StartFailed<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.step {
            StartStep::Registering => f.write_str(&self.message),
            StartStep::Covering => write!(
                f,
                "the places a hold does not reach are not covered: {}",
                self.message
            ),
        }
    }
}

/// The steps of a session's start, in order, each through `step`, which
/// writes what the operation asks for and returns what it wrote: the
/// defeaters first, since a registration hold may itself name a place a
/// hold of its text stands, which is then not covered twice. What a step
/// wrote stays written, and is returned, when a later one fails.
///
/// # Errors
///
/// Returns the step that failed, why, and what the steps before it wrote.
pub fn started<T>(
    mut step: impl FnMut(Operation) -> Result<Vec<T>, String>,
) -> Result<Vec<T>, StartFailed<T>> {
    let mut done = step(Operation::Register).map_err(|message| StartFailed {
        done: Vec::new(),
        step: StartStep::Registering,
        message,
    })?;
    match step(Operation::Cover) {
        Ok(written) => {
            done.extend(written);
            Ok(done)
        }
        Err(message) => Err(StartFailed {
            done,
            step: StartStep::Covering,
            message,
        }),
    }
}

/// A record the start of a session wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRecord {
    /// Whether it covers a place a hold does not reach; a registration of a
    /// defeater otherwise.
    pub covering: bool,
    /// The record.
    pub record: v2::Record,
    /// The file it was appended to, relative to the project's directory and
    /// written with `/`.
    pub file: String,
}

/// What a session of `approver` does when it starts, on the project at
/// `project_dir` read and written through `storage`: the hold it places on
/// each defeater of the source that is not registered, and then on each
/// place a hold stands on by its text and does not reach. Nothing is written
/// when every defeater is registered and every place covered.
///
/// The terminal, `inka serve` and the core in a browser all start a session
/// through this, so a session places the same holds wherever it starts. A
/// session whose device holds its certificate alone stops after the
/// registrations that wrote something, as [`start_session_until`] says.
///
/// # Errors
///
/// Returns what is to be said when the project or its records do not read,
/// or the holds could not be written, with the records written before: the
/// registrations stay when the covering fails.
pub fn start_session<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    device: Option<&Device>,
    frontend: Frontend,
    timestamp: &Timestamp,
    issuers: &Issuers,
) -> Result<Vec<StartRecord>, StartFailed<StartRecord>> {
    start_session_until(
        storage,
        project_dir,
        approver,
        device,
        frontend,
        timestamp,
        issuers,
        false,
    )
}

/// [`start_session`], stopping after the registrations when they wrote
/// something and `pause` is set. A session whose device holds its certificate
/// alone writes records the key has yet to sign, which the store does not
/// read back: the covering, which reads the store, is then left to a second
/// start, on the records once they are signed and written. Such a session
/// always stops there, `pause` or not: its caller signs what was returned,
/// writes it, and starts again.
///
/// # Errors
///
/// As [`start_session`].
#[allow(clippy::too_many_arguments)]
pub fn start_session_until<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    device: Option<&Device>,
    frontend: Frontend,
    timestamp: &Timestamp,
    issuers: &Issuers,
    pause: bool,
) -> Result<Vec<StartRecord>, StartFailed<StartRecord>> {
    let written = |notes: Vec<StartNote>| -> Vec<StartRecord> {
        notes
            .into_iter()
            .filter_map(|note| match note {
                StartNote::Wrote(record) => Some(*record),
                StartNote::Skipped(_) => None,
            })
            .collect()
    };
    start_notes(
        storage,
        project_dir,
        approver,
        device,
        frontend,
        timestamp,
        issuers,
        pause,
        false,
        None,
    )
    .map(written)
    .map_err(|failed| StartFailed {
        done: written(failed.done),
        step: failed.step,
        message: failed.message,
    })
}

/// What the start of a session says of one defeater or one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartNote {
    /// A record the start wrote.
    Wrote(Box<StartRecord>),
    /// A defeater the session does not register, since its `hold` rules
    /// would leave the session's hold out.
    Skipped(recording::Unregistrable),
}

/// [`start_session`], saying too which defeaters the session does not
/// register ([`recording::unregistrable`]): after the registrations, and
/// before what covers a place.
///
/// With `expected`, the session is one of that format: a project that
/// loads as one of another format is refused before anything is written,
/// with [`format_changed`].
///
/// # Errors
///
/// As [`start_session`]; what was said before the step that failed is
/// returned with it.
#[allow(clippy::too_many_arguments)]
pub fn start_session_noting<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    device: Option<&Device>,
    frontend: Frontend,
    timestamp: &Timestamp,
    issuers: &Issuers,
    expected: Option<Format>,
) -> Result<Vec<StartNote>, StartFailed<StartNote>> {
    start_notes(
        storage,
        project_dir,
        approver,
        device,
        frontend,
        timestamp,
        issuers,
        false,
        true,
        expected,
    )
}

/// What a session says when it finds the project to be of another format
/// than the one it started on: both are named. The records of one session
/// are of one format.
#[must_use]
pub fn format_changed(started: Format, now: Format) -> String {
    format!(
        "the project was of format {} when the session started and is of format {} now: the \
         session ends here; start `inka review` again to review it as it is now",
        started.number(),
        now.number()
    )
}

/// The start of a session, as [`start_session_until`] makes it. With
/// `noting`, the defeaters the session does not register are said after the
/// registrations.
#[allow(clippy::too_many_arguments)]
fn start_notes<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    device: Option<&Device>,
    frontend: Frontend,
    timestamp: &Timestamp,
    issuers: &Issuers,
    pause: bool,
    noting: bool,
    expected: Option<Format>,
) -> Result<Vec<StartNote>, StartFailed<StartNote>> {
    let before = |message: String| StartFailed {
        done: Vec::new(),
        step: StartStep::Registering,
        message,
    };
    let argument = crate::argument::load_argument_with(project_dir, storage).map_err(|_| {
        before("the project does not check; run `inka check` to see why".to_owned())
    })?;
    let format = argument.view.format;
    // A session of one format writes nothing into a project of another.
    if let Some(started) = expected.filter(|started| *started != format) {
        return Err(before(format_changed(started, format)));
    }
    let store = records::store_dir(project_dir, format);
    check_store(&store, format, storage, issuers).map_err(|error| before(error.to_string()))?;
    let reviewer = Reviewer {
        storage,
        records_dir: &store,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend,
        issuers,
        device,
    };
    let file = format!(
        "{}/{}.jsonl",
        records::store_name(format),
        records::file_stem_with(&store, format, approver, storage)
    );
    // Covering would read back the drafts a certificate alone writes, which
    // do not load until signed.
    let pause = pause || device.is_some_and(|device| !device.signs());
    let mut registered = false;
    started(|operation| {
        let covering = matches!(operation, Operation::Cover);
        if covering && pause && registered {
            return Ok(Vec::new());
        }
        // What the session leaves unregistered is read before its own
        // registrations are written: a draft under a certificate alone
        // does not read back, and a defeater is left out whatever else is
        // registered.
        let skipped = if noting && !covering {
            recording::unregistrable(&reviewer, &argument, timestamp.clone())
                .map_err(|error| error.to_string())?
        } else {
            Vec::new()
        };
        let written = apply(
            &reviewer,
            project_dir,
            &argument,
            None,
            operation,
            timestamp.clone(),
        )
        .map_err(|error| error.to_string())?;
        let written = written.into_nodes();
        registered |= !covering && !written.is_empty();
        Ok(written
            .into_iter()
            .map(|record| {
                StartNote::Wrote(Box::new(StartRecord {
                    covering,
                    record,
                    file: file.clone(),
                }))
            })
            .chain(skipped.into_iter().map(StartNote::Skipped))
            .collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unsigned judge, as the records of these tests are made.
    fn unsigned(reviewer: &str) -> crate::judge::Judge {
        crate::judge::Judge {
            reviewer: reviewer.to_owned(),
            display_name: None,
            frontend: crate::record::v2::Frontend::Review,
        }
    }

    use crate::record::Target;
    use crate::record::v2::Record;

    use crate::graph::EdgeKind;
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
            format: crate::manifest::Format::V2,
            declared_at: std::collections::BTreeMap::new(),
        }
    }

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
        label: v2::Label,
        comment: Option<&str>,
    ) -> Record {
        Record::new(v2::RecordFields {
            target: Target::new(kind, id).expect("a valid target"),
            view_hash: hash,
            side: Side::Pro,
            label,
            comment: comment.map(str::to_owned),
            re: None,
            ancestors: Vec::new(),
            tags: Vec::new(),
            approver: approver.to_owned(),
            timestamp: "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            phase: "M1".to_owned(),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        })
        .expect("a valid record")
    }

    fn accept(kind: Mode, id: &str, hash: ViewHash, approver: &str) -> Record {
        record(kind, id, hash, approver, v2::Label::Accept, None)
    }

    fn hold(kind: Mode, id: &str, hash: ViewHash, approver: &str, comment: &str) -> Record {
        record(kind, id, hash, approver, v2::Label::Hold, Some(comment))
    }

    /// The queue of `view` against `records`.
    fn derive_queue(
        view: &ArgumentView,
        phases: &PhasesSection,
        records: &[Record],
        evidence: &EvidenceSet,
        reviewer: Option<&str>,
    ) -> Result<ReviewQueue, EvalError> {
        super::derive_queue(
            view,
            phases,
            None,
            &Records::V2(records.to_vec()),
            evidence,
            reviewer,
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

    fn accept_all(view: &ArgumentView) -> Vec<Record> {
        view.nodes
            .iter()
            .map(|node| accept(node.mode, &node.id, hash_of(view, &node.id), "iwata"))
            .collect()
    }

    fn queued_ids(queue: &ReviewQueue) -> Vec<&str> {
        queue.items.iter().map(|item| item.id.as_str()).collect()
    }

    #[test]
    fn a_fully_accepted_argument_has_an_empty_queue() {
        // Arrange
        let view = chain();
        let records = accept_all(&view);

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
                .all(|item| item.state == QueueState::NotAccepted)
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
        // Arrange: the middle of the chain is accepted, its neighbours not.
        let view = chain();
        let records = vec![accept(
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
    fn a_target_others_accepted_is_queued_for_a_reviewer_who_has_not() {
        // Arrange: iwata accepted everything; sato has accepted only the leaf.
        let view = chain();
        let mut records = accept_all(&view);
        records.push(accept(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "sato"));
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

        // Assert: sato is offered what only iwata accepted, and nothing they
        // accepted themselves; iwata and a queue without a reviewer see none.
        assert_eq!(queued_ids(&sato), ["branch", "root"]);
        assert!(sato.items.iter().all(|item| item.state
            == QueueState::AcceptedByOthers {
                by: vec![unsigned("iwata")],
            }));
        assert_eq!(iwata, ReviewQueue::default());
        assert_eq!(nobody, ReviewQueue::default());
    }

    #[test]
    fn an_acceptance_of_earlier_content_does_not_count_as_the_reviewer_s_own() {
        // Arrange: sato accepted an earlier wording of the leaf, iwata the
        // current one.
        let view = chain();
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        let records = vec![
            accept(Mode::Fiat, "leaf", old_hash, "sato"),
            accept(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "iwata"),
            accept(Mode::Fiat, "leaf", hash_of(&view, "leaf"), "abe"),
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
                state: QueueState::AcceptedByOthers {
                    by: vec![unsigned("abe"), unsigned("iwata")],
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
        // Arrange: acceptances bound to the original wording, then the leaf's
        // contract changes.
        let before = chain();
        let records = accept_all(&before);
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
            == QueueState::ChangedSinceAccepted {
                by: vec![unsigned("iwata")],
            }));
    }

    #[test]
    fn an_expired_target_is_blocked_not_queued() {
        // Arrange: a new acceptance would not count past the deadline, so the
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
    fn a_node_on_neither_side_is_blocked_for_that_first_and_then_for_every_other_reason() {
        // Arrange: in M2, two nodes no objective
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
        for node in &mut view.nodes {
            node.side = None;
        }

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
        let view = view(vec![calc]);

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
    fn the_queue_and_eval_agree_on_which_acceptances_are_live() {
        // Arrange: one stale acceptance, one live, one decline — the shared
        // validity function must sort them the same way eval does.
        let view = chain();
        let old_hash = LocalView::fiat("an earlier wording", None).view_hash();
        let records = vec![
            accept(Mode::Fiat, "leaf", old_hash, "iwata"),
            accept(Mode::Structure, "branch", hash_of(&view, "branch"), "iwata"),
            hold(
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
        let evaluation = crate::eval::evaluate(
            &view,
            &phases("M1"),
            None,
            &Records::V2(records.clone()),
            &EvidenceSet::default(),
        )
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

//! The data the Web UI receives: one [`Page`] per request, defined here and
//! nowhere else.
//!
//! The front end draws; it does not decide. Everything that carries meaning —
//! which nodes exist and in what order, who their parents are, whether each
//! is established and why not, what the review queue holds, what a node's
//! local view shows and which hash a decision on it would name — is computed
//! here from the same passes `inka eval` and `inka review` run, and arrives
//! ready to present. The front end's TypeScript types are generated from
//! these definitions (see the `generated` test below), so the two sides
//! cannot drift.
//!
//! A page is one consistent reading of the repository: the argument, the
//! evaluation, the queue and every local view come from a single load, so a
//! hash shown beside a description is the hash of that description.
//!
//! The shape is independent of any graph library. `inka export` keeps writing
//! cytoscape `elements` for external tools; this is not that.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::argument::{Argument, Rejected, load_argument_with};
use crate::counting::Reviewing;
use crate::eval::{BlameReason, Evaluation, LeftOutRecord};
use crate::graph::Side;
use crate::hash::{StoredEntry, StoredItem, StoredView, ViewHash};
use crate::identity::{Device, Issuers};
use crate::judge::Judge;
use crate::lines::LineDifference;
use crate::local::{FigureContent, LocalContent, Piece, Pieces};
use crate::policy::formal::{Formality, NotFormal};
use crate::policy::review::{self as policy_review, Choice, PolicyReview, Proposal, ReviewError};
use crate::queue::QueueChoice;
use crate::record::Timestamp;
use crate::record::node::{Frontend, Label, RecordId};
use crate::recording::{PartOperation, Refusal, Replaced};
use crate::records;
use crate::records::StoreError;
use crate::review::{
    self, BlockedReason, DecideError, Expected, Operation, QueueState, ReviewQueue, Reviewed,
    Reviewer, current_hash,
};
use crate::source::{DiagnosticRef, Diagnostics, Error, SourceMap, Warning};
use crate::storage::{DiskText, Pinned, ReadText, Storage, WorkingTree};
use crate::view::{ArgumentView, ItemKind, Mode};

/// What one request for a project answers with.
// One page is made for each request and serialized at once: that the answer
// with an argument is larger than the one without costs nothing worth a box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Page {
    /// The project presents: its argument, evaluated, with its review queue.
    Argument(Snapshot),
    /// The project has no presentable argument; these are the reasons.
    Rejected(Rejection),
}

/// One consistent reading of a project that passes the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Snapshot {
    /// How many nodes are established, as `inka eval` counts them.
    pub established: u32,
    /// How many nodes the argument has.
    pub total: u32,
    /// Every node, in sorted block-ID order.
    pub nodes: Vec<NodeData>,
    /// The objectives the argument hangs from, in sorted block-ID order.
    pub roots: Vec<String>,
    /// The topmost of the nodes no objective reaches — the ones `inka check`
    /// warns about — in sorted block-ID order: every node that has no parent
    /// and is not one of [`Snapshot::roots`]. Together with the roots these
    /// are where a drawing of the whole graph starts, so that it leaves no
    /// node out.
    pub unreachable_roots: Vec<String>,
    /// Every node id with parents before children; among nodes that are
    /// ready together, sorted block-ID order decides.
    pub order: Vec<String>,
    pub queue: QueueData,
    /// The defeaters of the source that are not registered: no hold names
    /// them (`spec.md`, Sides). A review session registers them when it
    /// starts; until then `inka check` fails on them.
    pub unregistered: Vec<String>,
    /// The places a hold stands on by its text and does not reach: a node
    /// that came to share its text after it was placed, under a node no
    /// record of it names (`spec.md`, Recording). A review session covers
    /// them when it starts; until then `inka check` fails on them.
    pub uncovered: Vec<UncoveredPlace>,
    /// The holds that fail the overall result though no node is theirs to
    /// fail: each is in force on no node, or a path of its climb was lost.
    /// `inka eval` fails for them, and no target in the queue shows them, so
    /// a review is told of them here.
    pub failing_holds: Vec<FailingHold>,
    /// Every term, figure and table of the project, in sorted id order,
    /// each with the nodes that refer to it: what the page that lists the
    /// items shows. One that nothing refers to is here too. Empty for a
    /// project that defines none.
    pub items: Vec<ItemData>,
    /// Every record the filters of the policy leave out, as `inka eval`
    /// lists them (`policy-language.md` → Filters): the page shows how
    /// many beside the count of the argument, and each node lists in its
    /// panel those left out on it or of a hold in force on it. Empty
    /// without a policy.
    pub left_out: Vec<LeftOutRecord>,
    /// What the version of the policy in the file lacks to be formal, as
    /// `inka eval` reports it (`policy-language.md` → Reviewing the
    /// policy): the page says that the policy is not accepted, and which
    /// parts lack acceptances. `null` when it is formal, and without a
    /// policy.
    pub policy_not_formal: Option<NotFormal>,
    /// The hash of the version of the policy in the file: the page then
    /// offers the review of its parts ([`PolicyPage`]). `None`, and left
    /// out of the JSON, without a policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub policy_version: Option<String>,
    /// Suspicions raised while loading; the argument stands despite them.
    pub warnings: Vec<Finding>,
    /// The phases the `until:` of a defeater written from a review may
    /// name, and those it may not.
    pub deadlines: Deadlines,
    /// What tells this project apart from any other the same address may
    /// serve, as [`project_id`] gives it: the page scopes everything it
    /// remembers in the browser by it. Filled in by the server that answers
    /// the page; `None`, and left out of the JSON, for a page made without
    /// one, as the pages of the fixtures are.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub project: Option<String>,
    /// How the queue on this page was narrowed and ordered, when the
    /// request chose anything (`queue::QueueChoice`): `queue` and, under a
    /// filter by tag or namespace, `order` are then arranged by it, and
    /// this says what was chosen and how large the whole queue is. `None`,
    /// and left out of the JSON, for the default choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub listing: Option<Listing>,
}

/// What a request chose for the queue of its page, and the size of the
/// whole queue, which a front end says while a filter is active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Listing {
    /// The review states chosen, as a request spells them
    /// (`not-accepted`, `changed`, `accepted-by-others`, `on-hold`,
    /// `blocked`).
    pub states: Vec<String>,
    /// The tags chosen, without `#`.
    pub tags: Vec<String>,
    /// The namespaces chosen; `""` is the root.
    pub namespaces: Vec<String>,
    /// The order chosen: `leaves-up`, `roots-down`, `file` or `id`.
    pub order: String,
    /// Whether any filter is active. The order alone is not one.
    pub filters: bool,
    /// How many targets the whole queue lists, the blocked among them.
    pub whole_targets: u32,
    /// How many targets a walk of the whole queue visits.
    pub whole_walk: u32,
}

/// The phases a new defeater's `until:` may name, as `inka review` offers
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Deadlines {
    /// The phases from the current one on, in their order, whose name an
    /// `until:` can be written with. None of them is offered too.
    pub offered: Vec<String>,
    /// The phases the project is past: a deadline there would have passed.
    pub passed: Vec<String>,
    /// The phases from the current one on whose name an `until:` cannot be
    /// written with.
    pub unnamable: Vec<String>,
    /// The phases from the current one on, in their order: those the
    /// `until` of a record, the reservation of its reviewer, may name. A
    /// record names a phase as it is, whatever its name. Empty in a project
    /// without phases, where no record takes an `until`.
    pub ahead: Vec<String>,
}

impl Deadlines {
    /// The deadlines of a project whose phases are `phases`.
    #[must_use]
    pub fn of(phases: &crate::manifest::PhasesSection) -> Self {
        let current = phases
            .order
            .iter()
            .position(|phase| *phase == phases.current)
            .unwrap_or(0);
        let (offered, unnamable) = phases.order[current..]
            .iter()
            .cloned()
            .partition(|phase| crate::format::names_a_deadline(phase));
        Self {
            offered,
            passed: phases.order[..current].to_vec(),
            unnamable,
            ahead: phases.order[current..].to_vec(),
        }
    }
}

/// A node a hold stands on by its text and does not reach, as the page
/// names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UncoveredPlace {
    /// The hold a session's hold will say it covers: the earliest
    /// unreleased hold of the text.
    pub hold: String,
    /// The node, `<kind>:<id>`.
    pub node: String,
    /// The nodes that list it and that no unreleased hold of its text
    /// names, each `<kind>:<id>`.
    pub listers: Vec<String>,
    /// No session can cover it: the holds stand on the node by its id, and
    /// the stored view of the text they hold is not in the store. Left out
    /// of the JSON when a session can.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(as = "Option<bool>", optional))]
    pub text_not_stored: bool,
}

/// A hold that has not been released and fails the overall result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FailingHold {
    /// The identifier of the hold record, which a release names it by.
    pub id: String,
    /// Who placed it, and where.
    pub by: Judge,
    /// What it was placed on when it was recorded, `<kind>:<id>`.
    pub target: String,
    /// Why it was placed.
    pub comment: String,
    /// The ids of the nodes it is in force on. Empty when it is in force on
    /// no node, which is one of the two ways a hold fails.
    pub in_force_on: Vec<String>,
    /// The ids of the recorded nodes at which a path of its climb was lost,
    /// which is the other. Each is gone from the argument.
    pub lost_at: Vec<String>,
    /// The side it was placed on: a reattachment places it on a node of
    /// that side.
    pub side: Side,
    /// The local view as it was when the hold was placed; `null` when that
    /// view is not in the store.
    pub text: Option<StoredView>,
    /// Whether the page's reviewer has abstained on it: they are not asked
    /// about it again. `false` on a page read for no reviewer.
    pub abstained: bool,
    /// Whether the page's reviewer has released it, and the releases did
    /// not end it: they are not asked about it again. `false` on a page
    /// read for no reviewer.
    pub released: bool,
    /// The `release` rules on it that the releases referring to it do not
    /// meet, by their headings in canonical form: what keeps it in force
    /// after a release. Left out when no release refers to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub unmet: Vec<String>,
    /// The tags the node it was placed on carried when it was recorded.
    pub tags: Vec<String>,
    /// Whether the node it was placed on is gone from the argument: a hold
    /// without a target, wherever it is listed.
    pub without_target: bool,
    /// The nodes it can be reattached to, by id, in the order a review
    /// visits them: the nodes of its side that take a record, the one it is
    /// still in force on among them.
    pub destinations: Vec<String>,
}

/// The judgement the page's reviewer has recorded on a node as it reads
/// now: the last one, which is the one that stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct OwnJudgement {
    /// `accept`, `resolved`, `hold` or `abstain`.
    pub label: Label,
    /// The comment it carries, when it has one.
    pub comment: Option<String>,
    /// The phase of its `until`, the reviewer's reservation, when it has
    /// one: past it the record no longer counts. Left out when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub until: Option<String>,
}

/// One term, figure or table, as the page that lists every item shows it:
/// what it is, and the nodes that refer to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ItemData {
    pub id: String,
    pub kind: ItemKind,
    /// The display name: what a reference to the item reads as.
    pub name: String,
    /// Tags without their leading `#`, in declaration order.
    pub tags: Vec<String>,
    /// The body, with its values and references already replaced.
    pub body: String,
    /// `body` cut where its references stand: joined, the pieces are `body`.
    pub pieces: Vec<Piece>,
    /// The comment on the item itself.
    pub comment: Option<String>,
    /// Present on a figure: its image.
    pub figure: Option<FigureContent>,
    /// The nodes whose description refers to the item, in sorted id order.
    pub referred_by: Vec<String>,
    /// The nodes that reach the item only through the bodies of other
    /// items, in sorted id order: it is contract content of theirs too.
    pub reached_by: Vec<String>,
}

/// One node with everything any surface shows of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NodeData {
    pub id: String,
    pub mode: Mode,
    /// The namespace of the node (`power::eps`), or empty at the root.
    pub namespace: String,
    /// The node's argument file, relative to `argument/` (`power/eps/wheels.inka`).
    pub file: String,
    /// Tags without their leading `#`, in declaration order.
    pub tags: Vec<String>,
    /// Whether the node is one of [`Snapshot::roots`].
    pub root: bool,
    /// Direct parents — the nodes that list this one, under either list — in
    /// sorted block-ID order.
    pub parents: Vec<String>,
    /// Direct children: the nodes this one lists, its supporters and then
    /// its defeaters, each in the order the block declares them. Which list
    /// a child is in is in [`NodeData::local`].
    pub children: Vec<String>,
    /// How many distinct nodes lie below this one.
    pub below: u32,
    /// How many of those are blamed.
    pub blamed_below: u32,
    pub status: Status,
    /// The node's place in the review queue; `None` when it needs no review.
    pub review: Option<ReviewState>,
    /// The hash a decision on this node recorded now would name; `None` when
    /// there is none to name (see [`ReviewState::Blocked`]).
    #[cfg_attr(test, ts(as = "Option<String>"))]
    pub view_hash: Option<ViewHash>,
    /// The node's local view: its description and everything else an
    /// acceptance of it binds to.
    pub local: LocalContent,
    /// The side of the argument the node is on: `pro`, `con`, or `null` for
    /// a node no objective reaches.
    pub side: Option<Side>,
    /// Which judgements the node takes, as its side and what it lists
    /// decide: present exactly when a record can be made on the node as the
    /// argument stands. Left out of the JSON for a node that takes no record
    /// — blocked, or on neither side.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub situation: Option<Situation>,
    /// Why the evidence of a bind is not there:
    /// its evidence is not imported, or is on veriq, which is not evaluated
    /// yet. Such a bind is hashed with its reference, takes a hold, an
    /// abstain and, on the con side, a dismissal, and no accept or
    /// resolved. Left out of the JSON for every other node.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub without_evidence: Option<BlockedReason>,
    /// The holds in force on the node, in the order they were recorded:
    /// those placed on it, and those that came to it from a node that is
    /// gone.
    pub holds: Vec<HoldData>,
    /// Who holds the node, as judges are listed
    /// ([`crate::judge::judges_of`]): one entry for each approver and front
    /// end of `holds`, told apart as records are, never by display name.
    /// Empty when no hold is in force on it.
    pub holders: Vec<Judge>,
    /// The judgement the page's reviewer has recorded on the node as it
    /// reads now. Left out when they have recorded none, and on a page read
    /// for no reviewer.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub own: Option<OwnJudgement>,
    /// The local view of the node as the page's reviewer last accepted it,
    /// when the node reads differently now and they have not judged it as
    /// it reads: what a review shows the difference from. Left out
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub accepted_before: Option<StoredView>,
    /// What differs between `accepted_before` and the local view the node
    /// has now, item by item. Left out when `accepted_before` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub changed_since_accepted: Option<ViewDifference>,
}

/// What a node takes as a judgement: the situation the words of a review
/// follow (`web-ui.md`, Words).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Situation {
    /// A node of the pro side: Accept, Place hold, Abstain.
    Pro,
    /// A node of the con side that lists nothing and is not a bind: there
    /// is no shape to agree to. Place hold, Abstain.
    ConWithoutShape,
    /// A node of the con side that lists a supporter or a defeater, or is a
    /// bind: Mark resolved, Not resolved, Abstain.
    ConWithShape,
    /// A bind of the pro side whose evidence is not there: Place hold,
    /// Abstain. No accept, until the evidence is.
    ProWithoutEvidence,
    /// A bind of the con side whose evidence is not there: Not resolved,
    /// Abstain, Dismiss. No resolved, until the evidence is.
    ConWithoutEvidence,
}

/// What differs between a local view a reviewer accepted and the one the
/// node has now: every item the view hash covers, each `null` or empty when
/// it did not change. The kind is not among them: an acceptance of a node of
/// another kind is not one of this node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ViewDifference {
    /// The node's own description.
    pub description: Option<TextChange>,
    /// The deadline annotations: `until:` and `promote:`.
    pub deadline: Option<DeadlineChange>,
    /// The comments on the node and on its properties, by anchor, in the
    /// order of the anchors.
    pub comments: Vec<CommentChange>,
    /// The entries of `supporters:`.
    pub supporters: ListChange,
    /// The entries of `defeaters:`.
    pub defeaters: ListChange,
    /// A bind's evidence interface hash.
    pub interface_hash: Option<HashChange>,
    /// The items the node reaches and the places its description refers to
    /// them at.
    pub items: Option<ItemsChange>,
}

/// The item table of a node and the positions its description refers to,
/// as they were and as they are: what the view hash holds of the terms, the
/// figures and the tables the node reaches. An item is its kind, its display
/// name, its body, its comment and, for a figure, the digest of its image;
/// its id is not kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ItemsChange {
    pub before: Vec<StoredItem>,
    pub before_references: Vec<u32>,
    pub now: Vec<StoredItem>,
    pub now_references: Vec<u32>,
    /// The items that are no longer in the table as they were: an item
    /// being what the hash holds of it but the positions its body refers
    /// to, counted as often as it is there.
    pub removed: Vec<StoredItem>,
    /// The items that are new or read differently. With `removed` empty
    /// too, only the places of the references changed.
    pub added: Vec<StoredItem>,
}

impl ItemsChange {
    /// What differs between the table `before` with the positions
    /// `before_references` and the table `now` with `now_references`;
    /// `None` when nothing does.
    #[must_use]
    pub fn between(
        before: &[StoredItem],
        before_references: &[u32],
        now: &[StoredItem],
        now_references: &[u32],
    ) -> Option<Self> {
        if before == now && before_references == now_references {
            return None;
        }
        let same = |a: &StoredItem, b: &StoredItem| {
            (a.kind, &a.name, &a.body, &a.comment, &a.image_hash)
                == (b.kind, &b.name, &b.body, &b.comment, &b.image_hash)
        };
        let mut removed: Vec<StoredItem> = before.to_vec();
        let mut added = Vec::new();
        for item in now {
            match removed.iter().position(|old| same(old, item)) {
                Some(found) => {
                    removed.remove(found);
                }
                None => added.push(item.clone()),
            }
        }
        Some(Self {
            before: before.to_vec(),
            before_references: before_references.to_vec(),
            now: now.to_vec(),
            now_references: now_references.to_vec(),
            removed,
            added,
        })
    }
}

/// A text as it was and as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TextChange {
    pub before: String,
    pub now: String,
    /// The two compared line by line, as every front end shows them.
    pub lines: LineDifference,
}

/// The deadline annotations as they were and as they are; `null` for none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DeadlineChange {
    pub before: Option<crate::view::Deadline>,
    pub now: Option<crate::view::Deadline>,
}

/// An interface hash as it was and as it is; `null` for none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct HashChange {
    pub before: Option<String>,
    pub now: Option<String>,
}

/// The comment at one anchor — `block`, or the name of a property — as it
/// was and as it is; `null` where there was or is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CommentChange {
    pub anchor: String,
    pub before: Option<String>,
    pub now: Option<String>,
    /// The two compared line by line, a comment that is not there being
    /// an empty text.
    pub lines: LineDifference,
}

/// The entries of a list that are no longer there and those that are new.
/// An entry is the description of the listed node and the comment on the
/// entry: one whose text or comment was edited is a removed entry and an
/// added one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ListChange {
    /// As the stored view has them: the text, and no kind or id, which the
    /// view hash does not cover and the store does not keep.
    pub removed: Vec<StoredEntry>,
    pub added: Vec<ListedNow>,
}

impl ListChange {
    /// Whether the list is as it was.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }
}

/// An entry a list has now, with the node it lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ListedNow {
    pub kind: Mode,
    pub id: String,
    /// The listed node's description, normalized.
    pub description: String,
    /// The comment on the entry; `null` when it has none.
    pub comment: Option<String>,
}

/// One hold in force on a node.
// Each flag is a fact of its own the page reads apart from the others; no
// two of them are states of one thing.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct HoldData {
    /// The identifier of the hold record, which a release names it by.
    pub id: String,
    /// Who placed it, and where.
    pub by: Judge,
    /// Why it was placed.
    pub comment: String,
    /// What it was placed on when it was recorded, `<kind>:<id>`: another
    /// node than the one it is listed under when it came to this one from a
    /// node that is gone.
    pub target: String,
    /// The local view as it was when the hold was placed: the view stored
    /// beside the record. `null` when that view is not in the store.
    pub text: Option<StoredView>,
    /// Whether the page's reviewer has abstained on it: they are not asked
    /// about it again. `false` on a page read for no reviewer.
    pub abstained: bool,
    /// Whether the page's reviewer has released it, and the releases did
    /// not end it: they are not asked about it again. `false` on a page
    /// read for no reviewer.
    pub released: bool,
    /// The `release` rules on it that the releases referring to it do not
    /// meet, by their headings in canonical form: what keeps it in force
    /// after a release. Left out when no release refers to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub unmet: Vec<String>,
    /// The `hold` rules on the node it is listed under that leave it out,
    /// by their headings in canonical form: it is in force there and stops
    /// nothing. Left out when it stops the node.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(test, ts(as = "Option<Vec<String>>", optional))]
    pub left_out_by: Vec<String>,
    /// The tags the node it was placed on carried when it was recorded:
    /// what holds are found by. They decide nothing about where it is in
    /// force.
    pub tags: Vec<String>,
    /// Whether the node it was placed on is gone from the argument: a hold
    /// without a target, wherever it is listed.
    pub without_target: bool,
    /// Whether it was placed on the local view the node has now: its text
    /// is then the node's own, and need not be read twice.
    pub same_as_now: bool,
    /// Who would still hold the node it is listed under were it released,
    /// as judges are listed ([`crate::judge::judges_of`]): what a release of
    /// it is said to leave. Empty when no other hold is in force there.
    pub remaining_holders: Vec<Judge>,
    /// Why its comment cannot be the text of a defeater written from it
    /// (Turn into defeater), which then starts empty. Left out when it can.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub comment_not_text: Option<String>,
}

/// The verdict `inka eval` gives a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Established,
    /// Not established through a cause of its own.
    Blamed {
        reasons: Vec<BlameReason>,
    },
    /// Not established only because something below it is not.
    Unestablished,
    /// A node of the con side that no longer stops the node it hangs from:
    /// the documents' "Defeater resolved".
    DefeaterResolved,
    /// A node of the con side that still stops the node it hangs from: the
    /// documents' "Defeater standing". `reasons` are the causes of its own
    /// that keep it from being resolved, and is empty when it stands only
    /// because nothing it lists defeats it yet.
    DefeaterStanding {
        reasons: Vec<BlameReason>,
    },
}

/// Why a node is in the review queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ReviewState {
    /// No record targets the node.
    NotAccepted,
    /// Acceptances exist, but only for earlier content: `by` accepted an
    /// earlier version.
    ChangedSinceAccepted { by: Vec<Judge> },
    /// Acceptances cover the current content, by `by`, but none is the
    /// reviewer's own. Only a page read for a reviewer carries it.
    AcceptedByOthers { by: Vec<Judge> },
    /// A hold is in force on the node. A release ends it;
    /// neither an acceptance nor an edit does, and no acceptance is offered
    /// while it is in force. `undecided` says whether the page's reviewer
    /// has yet to deal with a hold on the node; otherwise the state is
    /// shown for information.
    OnHold { by: Vec<Judge>, undecided: bool },
    /// No decision can be recorded until something else changes, for every
    /// reason in `reasons`, in the order of the queue (see
    /// [`crate::review::BlockedItem::reasons`]). `held_by` names who holds
    /// the node all the same, and is empty when no one does.
    Blocked {
        reasons: Vec<BlockedReason>,
        held_by: Vec<Judge>,
    },
}

/// The states the queue is grouped by, in the order it lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ReviewGroup {
    NotAccepted,
    ChangedSinceAccepted,
    AcceptedByOthers,
    OnHold,
    Blocked,
}

impl ReviewState {
    /// The group the state is listed under.
    #[must_use]
    pub const fn group(&self) -> ReviewGroup {
        match self {
            ReviewState::NotAccepted => ReviewGroup::NotAccepted,
            ReviewState::ChangedSinceAccepted { .. } => ReviewGroup::ChangedSinceAccepted,
            ReviewState::AcceptedByOthers { .. } => ReviewGroup::AcceptedByOthers,
            ReviewState::OnHold { .. } => ReviewGroup::OnHold,
            ReviewState::Blocked { .. } => ReviewGroup::Blocked,
        }
    }
}

/// The review queue as `inka review` presents it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct QueueData {
    /// The targets a session walks — not accepted, stale, accepted only by
    /// others, and held ones the reviewer has yet to deal with — from the
    /// leaves up, as the interactive `inka review` visits them.
    pub walk: Vec<String>,
    /// What `inka review --list` prints: one section per state that has
    /// targets, each from the leaves up.
    pub groups: Vec<QueueGroup>,
}

/// One section of the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct QueueGroup {
    pub state: ReviewGroup,
    pub targets: Vec<String>,
}

/// Why a project has no presentable argument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Rejection {
    /// Every finding of the run, in source order; at least one is an error.
    pub findings: Vec<Finding>,
}

/// One finding about the project's sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Finding {
    pub severity: Severity,
    pub message: String,
    /// Where the finding points; `None` for a judgement on the project as a
    /// whole.
    pub location: Option<Location>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// The start of the source range a finding is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Location {
    /// The file, as the command line names it.
    pub path: String,
    /// One-based line.
    pub line: u32,
    /// One-based column, counted in bytes.
    pub column: u32,
}

/// Who the server records decisions as, if it records at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Session {
    /// `None` when the server was started without an approver: it then offers
    /// no way to record, and the Web UI is read-only throughout.
    pub reviewer: Option<ReviewerSession>,
    /// The version of the inka that serves, as [`crate::version`] gives it.
    /// A recording server writes only what a page computing with the core
    /// of this version decided, so a page whose core is of another version
    /// says at once that it records nothing. `None`, and left out of the
    /// JSON, where no `inka serve` answers: the application opened directly
    /// in a browser, which writes through no server.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub inka_version: Option<String>,
}

/// The identity a recording server was started with. The page shows it and
/// cannot choose or change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ReviewerSession {
    pub approver: String,
    /// The display name of the certificate the server signs with; `null`
    /// when it records unsigned. The page shows the reviewer as every front
    /// end shows a person ([`crate::judge::person`]).
    pub display_name: Option<String>,
    /// Proof that a request comes from a page this server served for this
    /// run; sent back with every decision.
    pub token: String,
    /// The certificate the server signs under, as one OpenSSH line: a page
    /// that computes presents the session that signs under it, and writes
    /// its records for the server's key to sign. `null` when it records
    /// unsigned.
    pub certificate: Option<String>,
}

/// One decision, as a page asks for it to be recorded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DecisionRequest {
    /// The id of the node the decision is on: the node judged, or, for a
    /// reattachment, the node the hold is placed on. `null` for a decision
    /// that is about a hold and names no node: a release, and an abstain on
    /// a hold.
    pub target: Option<String>,
    /// The view hash of the local view of `target` that was on screen. The
    /// decision is recorded only if this is still the target's current
    /// hash. `null` exactly when `target` is.
    pub view_hash: Option<String>,
    /// The side `target` was shown on: `pro` or `con`. The decision is
    /// recorded only if the target is still on it: the view hash does not
    /// cover the side, and the side decides whether an acceptance is an
    /// accept or a resolved. A decision on a node states it, and is refused
    /// without it. A decision about a hold never carries it.
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub side: Option<Side>,
    pub decision: DecisionData,
}

/// The judgement itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "label", rename_all = "snake_case")]
pub enum DecisionData {
    /// An accept, with an optional note: on a node of the pro side.
    /// `until` is the reviewer's reservation, when they make one: the phase
    /// past which the record no longer counts.
    Accept {
        comment: Option<String>,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        until: Option<String>,
    },
    /// A resolved, with an optional note: on a node of the con side.
    /// `until` is as on an accept.
    Resolved {
        comment: Option<String>,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        until: Option<String>,
    },
    /// A hold placed on the node; it must say why.
    Hold { comment: String },
    /// No judgement: on the target, or, with `hold`, on whether the hold
    /// with that record identifier should be released.
    Abstain {
        comment: Option<String>,
        #[serde(default)]
        hold: Option<String>,
    },
    /// Ends the hold with the record identifier `hold`; it must say why.
    Release { hold: String, comment: String },
    /// Sets aside the target, a bind of the con side whose evidence is not
    /// imported, because the evidence cannot be gathered; it must say why.
    /// `until` is as on an accept.
    Dismiss {
        comment: String,
        #[serde(default)]
        #[cfg_attr(test, ts(optional))]
        until: Option<String>,
    },
    /// Places the hold with the record identifier `hold`, which fails the
    /// overall result, on the target: a new hold there, and a release of
    /// the old one.
    Reattach {
        hold: String,
        comment: Option<String>,
    },
    /// Writes a defeater with the id `id` and the text `description` on the
    /// target, directly after its block and in its `defeaters:`, with the
    /// reviewer's hold on it: Raise defeater on a node of the pro side,
    /// Answer defeater on one of the con side. With `from_hold`, the hold
    /// with that record identifier is released in the same step: Turn into
    /// defeater. `until` is the phase of its `until:`, when it has one.
    Raise {
        id: String,
        description: String,
        #[serde(default)]
        until: Option<String>,
        #[serde(default)]
        from_hold: Option<String>,
    },
}

/// A text a page is writing for a new block, to be shown as the block
/// would read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PreviewRequest {
    /// The text as typed, `{$name}`, `{@id}` and all.
    pub text: String,
    /// The namespace the new block is written in — that of the node it is
    /// written on (`power::eps`), which an `{@id}` without `::` is read in.
    /// Left out, it is the root.
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub namespace: Option<String>,
}

/// A text written for a new block, as the block would read: what the form
/// of a defeater previews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Preview {
    /// The text with every `{$name}` replaced by the value of the project
    /// and every `{@id}` by the display name of its item, in the form a
    /// local view shows.
    Rendered { text: String },
    /// The text names values or items the project does not define, each
    /// said as `inka check` says it.
    Undefined { messages: Vec<String> },
    /// The project's values could not be read, and why.
    Failed { message: String },
}

/// `request`'s text as a block of the project at `project_dir` would read
/// (see [`crate::project::render_text`]). Reads the manifest and the values
/// files, and the argument files for a text that refers to an item, and
/// writes nothing.
#[must_use]
pub fn preview(project_dir: &Path, request: &PreviewRequest) -> Preview {
    preview_with(&DiskText, project_dir, request)
}

/// [`preview`], with the project read through `reader`.
#[must_use]
pub fn preview_with(
    reader: &dyn ReadText,
    project_dir: &Path,
    request: &PreviewRequest,
) -> Preview {
    let namespace = request.namespace.as_deref().unwrap_or("");
    match crate::project::render_text(project_dir, reader, &request.text, namespace) {
        Ok(text) => Preview::Rendered { text },
        Err(crate::project::RenderTextError::Undefined(messages)) => {
            Preview::Undefined { messages }
        }
        Err(crate::project::RenderTextError::Values(error)) => Preview::Failed {
            message: error.to_string(),
        },
    }
}

/// What became of a decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DecisionResponse {
    /// The records of the decision were appended.
    Recorded {
        /// The identifiers of the records written, in the order they were
        /// written: a hold placed now can be told from one that was there
        /// before.
        records: Vec<String>,
        /// The defeaters written into the argument, `<kind>:<id>`: the one a
        /// Raise wrote. Left out for every other decision.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        defeaters: Option<Vec<String>>,
    },
    /// The project is no longer what was on screen: the target's content
    /// has another hash than the request names, or a file the decision was
    /// computed from — another approver's records among them — changed
    /// before the record could be written. Nothing was written; the page
    /// should show the project as it is now.
    Changed,
    /// The decision cannot be recorded as asked — an unknown target, a target
    /// with no hash to name, a hold without a reason. Nothing was written.
    Refused {
        message: String,
        /// `true` when the decision was refused only for want of a reason:
        /// the reviewer already has a record on the target as it reads now,
        /// and a further one must say why. The same decision with a comment
        /// can be asked for, as `inka review` asks for one. Left out
        /// otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        comment_required: Option<bool>,
    },
    /// The decision was sound but the record could not be stored.
    Failed {
        message: String,
        /// What a write of a defeater that failed part-way has left behind
        /// and what to do, as `inka review` says it, when not all of the
        /// write was put back. Left out otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        note: Option<String>,
    },
}

/// Records the decision a page asked for, as `inka review` would: through the
/// same [`review::decide`], into the same file.
///
/// Two things are checked. The project is read afresh, and the decision is
/// recorded only if the view hash the request names — the one the page
/// showed — is the target's hash in that reading. And the write is
/// conditional on everything read for this decision (see [`decide_with`]).
///
/// What the page showed beyond that hash is not compared: a record another
/// approver added after the page was loaded and before the request arrived
/// does not stop the decision. Carrying the state a page was computed from
/// to the request is ut-issl/inka#446.
///
/// `approver` and `timestamp` are the caller's: a request cannot name them.
/// The signed records of the store are verified under `issuers`. The record
/// is signed with `device` when one is given, whose reviewer is then
/// `approver`, and is unsigned otherwise.
#[must_use]
pub fn decide(
    project_dir: &Path,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
) -> DecisionResponse {
    let storage = WorkingTree::new(project_dir);
    decide_with(
        &storage,
        project_dir,
        approver,
        request,
        timestamp,
        issuers,
        device,
    )
}

/// [`decide`] on a project kept in `storage` instead of the working tree.
///
/// The project and every record in its store are read through `storage`
/// and the record is written through it, so the write happens only if that
/// reading still holds: the manifest, the values and evidence files it
/// names, the argument files and the list of them, and the record files and
/// the list of them. An edit, or a record of another approver, that lands
/// after this reading and before the write stops it. Such a write answers
/// [`DecisionResponse::Changed`], as a request that names an outdated hash
/// does, so the page reads the project again.
///
/// A store that does not read — a malformed line in anyone's file — refuses
/// the decision, as `inka review` does: what the decision would be computed
/// from is not known.
#[must_use]
pub fn decide_with<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
) -> DecisionResponse {
    decide_in(
        storage,
        project_dir,
        approver,
        request,
        timestamp,
        issuers,
        device,
        Frontend::Serve,
    )
}

/// [`decide_with`], for a decision made in `frontend`: the Web UI opened
/// directly in a browser records through the same function as `inka serve`,
/// and its records name the browser.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of decide_with, and the front end the decision is made in"
)]
pub fn decide_in<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    request: DecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
    frontend: Frontend,
) -> DecisionResponse {
    let refused = |message: String| DecisionResponse::Refused {
        message,
        comment_required: None,
    };
    // What is asked, before anything is read: a decision on a node names
    // the node and the hash that was on screen; one about a hold names
    // neither.
    let (operation, expected) = match operation_of(request) {
        Ok(asked) => asked,
        Err(message) => return refused(message),
    };
    // A defeater a decision writes is named in the answer, and so is what
    // its write left behind when it failed part-way.
    let raising = match &operation {
        Operation::Raise(raise) => Some(raise.clone()),
        _ => None,
    };
    let raised = raising.as_ref().map(crate::recording::Raise::raised_id);
    let Ok(argument) = load_argument_with(project_dir, storage) else {
        return refused("the project does not check; nothing can be decided on it".to_owned());
    };
    let records_dir = records::store_dir(project_dir);
    // Read for the state: a decision is conditional on the records it was
    // made beside, whoever wrote them.
    if let Err(error) = review::check_store(&records_dir, storage, issuers) {
        return refused(error.to_string());
    }
    // The write is conditional on the state as these reads left it. A
    // storage shared with another operation takes in what that operation
    // writes; held here, the state does not, so a record written through it
    // from now on stops this write as one written by anyone else does.
    let storage = &Pinned::new(storage);
    let reviewer = Reviewer {
        storage,
        records_dir: &records_dir,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: argument.policy_canonical.as_ref(),
        frontend,
        issuers,
        device,
    };
    match review::apply(
        &reviewer,
        project_dir,
        &argument,
        expected,
        operation,
        timestamp,
    ) {
        Ok(written) => DecisionResponse::Recorded {
            defeaters: raised.map(|id| vec![format!("{}:{id}", Mode::Fiat.name())]),
            records: written
                .on_nodes()
                .iter()
                .map(|record| record.id().to_string())
                .collect(),
        },
        Err(
            DecideError::Changed { .. }
            | DecideError::SideChanged { .. }
            | DecideError::Store(StoreError::Changed { .. }),
        ) => DecisionResponse::Changed,
        Err(error @ DecideError::Store(_)) => DecisionResponse::Failed {
            note: raising.as_ref().and_then(|raise| {
                crate::defeater_notes::left_by(&error, raise, &records_dir, project_dir, approver)
            }),
            message: match error {
                DecideError::Store(error) => error.to_string(),
                other => other.to_string(),
            },
        },
        Err(error @ DecideError::Refused(Refusal::CommentRequiredAgain { .. })) => {
            DecisionResponse::Refused {
                message: error.to_string(),
                comment_required: Some(true),
            }
        }
        Err(error) => refused(error.to_string()),
    }
}

/// What a request for the review of the parts of the policy answers with:
/// the page of its own the Web UI reviews them on (`policy-language.md` →
/// Reviewing the policy, Where). It is what `inka review --policy` shows,
/// computed by the same functions.
// As for `Page`: one is made for each request and serialized at once.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PolicyPage {
    /// The project has a policy: what its version replaces, and its parts.
    Policy(PolicyData),
    /// There is no policy to review, or the project or its records do not
    /// read: `message` says which.
    Unavailable { message: String },
}

/// The review of the parts of the policy in the file, as a page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PolicyData {
    /// What the store says of the version the policy in the file replaces.
    pub proposal: Proposal,
    /// The review of the parts against the version the request states as
    /// replaced, or, when it states none, against the one the store puts
    /// forward. `null` when none is stated and none is put forward — the
    /// reviewer chooses first — and when the version stated is refused.
    pub review: Option<PolicyReview>,
    /// Why there is no review against the version the request states: it is
    /// not a formal version of the store, in the words of `inka review
    /// --policy`. `null` otherwise.
    pub refused: Option<String>,
    /// Why the page this is handed to records nothing on a part of the
    /// policy, when it does not; the page then says so and offers no
    /// operation. The core says none, and this is `null` as it computes it:
    /// under every session it records on a part, or drafts the record for
    /// the key to sign ([`crate::recording::apply_on_part`]). A page that
    /// holds its work in the browser until it is sent keeps no record on a
    /// part, and says so here (`web-ui.md`, The policy page).
    pub records_nothing: Option<String>,
    /// The roles of the policy in the file that name a member by name, in
    /// the order of the file: those the conversion of names to accounts has
    /// something to convert in
    /// ([`crate::policy::accounts::roles_with_names`]).
    pub named_roles: Vec<String>,
}

/// One decision on a part of the policy, as a page asks for it to be
/// recorded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PartDecisionRequest {
    /// The hash of the version of the policy in the file that was on
    /// screen. The decision is recorded only if the policy in the file is
    /// still that version.
    pub version: String,
    /// The version the policy in the file replaces, as the reviewer stated
    /// it: the record names it. Not read once the version in the file is
    /// formal, where a record names that version itself.
    pub replaced: Choice,
    pub decision: PartDecisionData,
}

/// The judgement on a part, or about a hold on one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "label", rename_all = "snake_case")]
pub enum PartDecisionData {
    /// An accept of the part `part`, named as a record names it, with an
    /// optional note.
    Accept {
        part: String,
        comment: Option<String>,
    },
    /// A hold placed on the part `part`; it must say why.
    Hold { part: String, comment: String },
    /// No judgement: on the part `part`, or, with `hold`, on whether the
    /// hold on a part with that record identifier should be released. One
    /// of the two is named, and not both.
    Abstain {
        #[serde(default)]
        part: Option<String>,
        #[serde(default)]
        hold: Option<String>,
        comment: Option<String>,
    },
    /// Ends the hold on a part with the record identifier `hold`; it must
    /// say why.
    Release { hold: String, comment: String },
}

/// The review of the parts of the policy of the project rooted at
/// `project_dir`, read through `reader`, for `reviewer` when one is given:
/// against the version `replaced` states, or the one the store puts forward
/// when it states none.
///
/// Never fails: a project that does not check, has no policy, or whose
/// records do not read is a [`PolicyPage::Unavailable`] that says so.
#[must_use]
pub fn policy_page_with(
    reader: &dyn ReadText,
    project_dir: &Path,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    replaced: Option<&Choice>,
) -> PolicyPage {
    let unavailable = |message: String| PolicyPage::Unavailable { message };
    let Ok(argument) = load_argument_with(project_dir, reader) else {
        return unavailable(
            "the project does not check; the parts of its policy cannot be reviewed".to_owned(),
        );
    };
    if argument.policy_canonical.is_none() {
        return unavailable(ReviewError::NoPolicy.to_string());
    }
    let store = records::store_dir(project_dir);
    let loaded = match records::load_with(&store, reader, issuers) {
        Ok(loaded) => loaded,
        Err(error) => return unavailable(error.to_string()),
    };
    let proposal = match policy_review::proposal(&argument, &loaded) {
        Ok(proposal) => proposal,
        Err(error) => return unavailable(error.to_string()),
    };
    // Once the version in the file is formal nothing is replaced, whatever
    // is stated: the review lists no part, and the holds in force.
    let choice = if proposal.formal {
        Some(Choice::NoVersion)
    } else {
        replaced.cloned().or_else(|| proposal.proposed.clone())
    };
    let (review, refused) = match &choice {
        None => (None, None),
        Some(choice) => match choice.replaced() {
            None => (None, Some(not_a_version(choice))),
            Some(replaced) => match policy_review::review(&argument, &loaded, replaced, reviewer) {
                Ok(review) => (Some(review), None),
                Err(error) => (None, Some(error.to_string())),
            },
        },
    };
    PolicyPage::Policy(PolicyData {
        proposal,
        review,
        refused,
        records_nothing: None,
        named_roles: argument
            .policy
            .as_ref()
            .map(crate::policy::accounts::roles_with_names)
            .unwrap_or_default(),
    })
}

/// What is said of a choice whose version does not read as a hash.
fn not_a_version(choice: &Choice) -> String {
    match choice {
        Choice::Version(version) => format!("`{version}` is not the hash of a version"),
        Choice::NoVersion => "no version".to_owned(),
    }
}

/// Records the decision on a part of the policy a page asked for, as `inka
/// review --policy` would: through the same
/// [`crate::recording::apply_on_part`], into the same file, with the version
/// of the policy stored beside the records in the same conditional write.
///
/// The project is read through `storage`, and the decision is recorded only
/// if the policy in the file is still the version the request names — the
/// one the page showed — and the write only if everything read for it still
/// holds, as [`decide_with`] has it for a node. `approver`, `timestamp` and
/// `frontend` are the caller's: a request cannot name them. The record is
/// signed with `device` when one is given, drafted for its key when the
/// device holds its certificate alone, and unsigned otherwise, as
/// [`decide`] has it for a node.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of decide_in, for a decision on a part"
)]
pub fn decide_on_part_in<S: Storage>(
    storage: &S,
    project_dir: &Path,
    approver: &str,
    request: PartDecisionRequest,
    timestamp: Timestamp,
    issuers: &Issuers,
    device: Option<&Device>,
    frontend: Frontend,
) -> DecisionResponse {
    let refused = |message: String| DecisionResponse::Refused {
        message,
        comment_required: None,
    };
    let PartDecisionRequest {
        version,
        replaced,
        decision,
    } = request;
    // What is asked, before anything is read.
    let operation = match part_operation_of(decision) {
        Ok(operation) => operation,
        Err(message) => return refused(message),
    };
    let Ok(argument) = load_argument_with(project_dir, storage) else {
        return refused("the project does not check; nothing can be decided on it".to_owned());
    };
    let Some(policy) = argument.policy_canonical.as_ref() else {
        return refused(DecideError::NoPolicy.to_string());
    };
    // The policy on screen is the one decided on: a part is named by its
    // name, and the same name in another version is another text.
    if policy.version.to_string() != version {
        return DecisionResponse::Changed;
    }
    let records_dir = records::store_dir(project_dir);
    if let Err(error) = review::check_store(&records_dir, storage, issuers) {
        return refused(error.to_string());
    }
    // As in `decide_in`: the write is conditional on the state as these
    // reads left it.
    let storage = &Pinned::new(storage);
    // Once the version in the file is formal nothing is replaced, and what
    // the request states is not read: a release of a hold on a formal
    // version is not refused for a choice nothing reads. Whether it is
    // formal is read from the store as the decision reads it.
    let formal = match records::load_to_record_with(&records_dir, storage, issuers) {
        Ok(loaded) => Formality::of_canonical(policy, &loaded).is_formal(policy.version),
        Err(error) => return refused(error.to_string()),
    };
    let replaced = if formal {
        Replaced::None
    } else {
        match replaced.replaced() {
            Some(replaced) => replaced,
            None => return refused(not_a_version(&replaced)),
        }
    };
    let reviewer = Reviewer {
        storage,
        records_dir: &records_dir,
        approver,
        phase: &argument.manifest.phases.current,
        policy_canonical: Some(policy),
        frontend,
        issuers,
        device,
    };
    match crate::recording::apply_on_part(&reviewer, operation, replaced, timestamp) {
        Ok(record) => DecisionResponse::Recorded {
            records: vec![record.id().to_string()],
            defeaters: None,
        },
        Err(DecideError::Store(StoreError::Changed { .. })) => DecisionResponse::Changed,
        Err(DecideError::Store(error)) => DecisionResponse::Failed {
            message: error.to_string(),
            note: None,
        },
        Err(error @ DecideError::Refused(Refusal::CommentRequiredAgain { .. })) => {
            DecisionResponse::Refused {
                message: error.to_string(),
                comment_required: Some(true),
            }
        }
        Err(error) => refused(error.to_string()),
    }
}

/// The operation on a part a request asks for, or what is wrong with the
/// request. A comment of nothing but whitespace is no comment.
fn part_operation_of(decision: PartDecisionData) -> Result<PartOperation, String> {
    let hold_named = |hold: &str| {
        hold.parse::<RecordId>()
            .map_err(|_| format!("`{hold}` is not the identifier of a record"))
    };
    let said = |comment: Option<String>| comment.filter(|comment| !comment.trim().is_empty());
    Ok(match decision {
        PartDecisionData::Accept { part, comment } => PartOperation::Accept {
            part,
            comment: said(comment),
        },
        PartDecisionData::Hold { part, comment } => PartOperation::Hold {
            part,
            comment: said(Some(comment)),
        },
        PartDecisionData::Abstain {
            part: Some(part),
            hold: None,
            comment,
        } => PartOperation::Abstain {
            part,
            comment: said(comment),
        },
        PartDecisionData::Abstain {
            part: None,
            hold: Some(hold),
            comment,
        } => PartOperation::AbstainOnHold {
            hold: hold_named(&hold)?,
            comment: said(comment),
        },
        PartDecisionData::Abstain { .. } => {
            return Err(
                "an abstain names the part it is on, or the hold it is about, and not both"
                    .to_owned(),
            );
        }
        PartDecisionData::Release { hold, comment } => PartOperation::Release {
            hold: hold_named(&hold)?,
            comment: said(Some(comment)),
        },
    })
}

/// The acceptance `label` asks for on `target`: an accept is for the pro
/// side and a resolved for the con side, so a label that does not name the
/// side the node was shown on is refused before anything is read.
fn acceptance(
    target: String,
    side: Option<Side>,
    label: Label,
    comment: Option<String>,
    until: Option<String>,
) -> Result<Operation, String> {
    match side {
        Some(shown) if Label::acceptance_on(shown) != label => Err(format!(
            "`{target}` was shown on the {} side, which takes {}, not {}",
            shown.name(),
            Label::acceptance_on(shown).name(),
            label.name()
        )),
        _ => Ok(Operation::Accept {
            target,
            comment,
            until,
        }),
    }
}

/// The operation a request asks for, and the hash its write is to be
/// conditional on, or what is wrong with the request.
fn operation_of(request: DecisionRequest) -> Result<(Operation, Expected), String> {
    let hold_named = |hold: &str| {
        hold.parse::<RecordId>()
            .map_err(|_| format!("`{hold}` is not the identifier of a record"))
    };
    let DecisionRequest {
        target,
        view_hash,
        side,
        decision,
    } = request;
    // A decision about a hold names no node: a node or a hash sent with
    // it would be read by nothing, so it is not taken as if it had been.
    let about_a_hold = || -> Result<(), String> {
        let stray = match (&target, &view_hash, &side) {
            (Some(_), _, _) => "target",
            (None, Some(_), _) => "view_hash",
            (None, None, Some(_)) => "side",
            (None, None, None) => return Ok(()),
        };
        Err(format!(
            "a decision about a hold names no node: `{stray}` does not belong in it"
        ))
    };
    match decision {
        DecisionData::Release { hold, comment } => {
            about_a_hold()?;
            return Ok((
                Operation::Release {
                    hold: hold_named(&hold)?,
                    comment: Some(comment),
                },
                Expected::default(),
            ));
        }
        DecisionData::Abstain {
            comment,
            hold: Some(hold),
        } => {
            about_a_hold()?;
            return Ok((
                Operation::AbstainOnHold {
                    hold: hold_named(&hold)?,
                    comment,
                },
                Expected::default(),
            ));
        }
        _ => {}
    }
    let (Some(target), Some(view_hash)) = (target, view_hash) else {
        return Err(
            "a decision on a node names the node and the view hash that was shown".to_owned(),
        );
    };
    let expected = view_hash
        .parse::<ViewHash>()
        .map_err(|_| format!("`{view_hash}` is not a view hash"))?;
    let operation = match decision {
        DecisionData::Accept { comment, until } => {
            acceptance(target, side, Label::Accept, comment, until)?
        }
        DecisionData::Resolved { comment, until } => {
            acceptance(target, side, Label::Resolved, comment, until)?
        }
        DecisionData::Hold { comment } => Operation::Hold {
            target,
            comment: Some(comment),
        },
        DecisionData::Abstain { comment, .. } => Operation::Abstain { target, comment },
        DecisionData::Dismiss { comment, until } => Operation::Dismiss {
            target,
            comment: Some(comment),
            until,
        },
        DecisionData::Reattach { hold, comment } => Operation::Reattach {
            hold: hold_named(&hold)?,
            to: target,
            comment,
        },
        DecisionData::Raise {
            id,
            description,
            until,
            from_hold,
        } => Operation::Raise(review::Raise {
            on: target,
            id,
            description,
            until,
            from_hold: from_hold.as_deref().map(hold_named).transpose()?,
        }),
        DecisionData::Release { .. } => unreachable!("a release was answered above"),
    };
    Ok((
        operation,
        Expected {
            view_hash: Some(expected),
            side,
        },
    ))
}

/// Reads the project rooted at `project_dir` and answers with its page: the
/// snapshot [`review::page`] generates, or the reasons there is none.
///
/// `reviewer` is whose review queue the page carries: a reviewer is also
/// offered the targets only others have accepted. `None` reads the queue
/// that is the same for everyone.
///
/// Signed records are verified under `issuers`.
///
/// Never fails: whatever keeps the argument from being presented — a source
/// that does not check, an unreadable record store, a phase the manifest
/// does not order — is the content of a [`Page::Rejected`].
#[must_use]
pub fn page(project_dir: &Path, reviewer: Option<&str>, issuers: &Issuers) -> Page {
    page_for(project_dir, reviewer.map(Reviewing::unsigned), issuers)
}

/// [`page`] for a session told apart as [`Reviewing`] says: one that signs
/// what it records sees its own signed judgements as its own.
#[must_use]
pub fn page_for(project_dir: &Path, reviewer: Option<Reviewing<'_>>, issuers: &Issuers) -> Page {
    page_chosen(project_dir, reviewer, issuers, &QueueChoice::default())
}

/// [`page_for`] with the queue narrowed and ordered as `choice` says: the
/// page of a request that chose filters or an order. The verdict, the
/// statuses and every count but the queue's are those of the whole
/// argument, whatever the choice.
#[must_use]
pub fn page_chosen(
    project_dir: &Path,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    choice: &QueueChoice,
) -> Page {
    page_with(&DiskText, project_dir, reviewer, issuers, choice)
}

/// [`page_chosen`] on a project read through `reader` instead of the disk:
/// the manifest, the values and evidence files, the argument files and the
/// record store are all read through it, and nothing else is. A project
/// held in memory — the files a browser hands over — is presented by the
/// same code as one on the disk.
#[must_use]
pub fn page_with(
    reader: &dyn ReadText,
    project_dir: &Path,
    reviewer: Option<Reviewing<'_>>,
    issuers: &Issuers,
    choice: &QueueChoice,
) -> Page {
    let argument = match load_argument_with(project_dir, reader) {
        Ok(argument) => argument,
        Err(Rejected {
            source_map,
            diagnostics,
            ..
        }) => {
            return Page::Rejected(Rejection {
                findings: findings(&source_map, &diagnostics),
            });
        }
    };
    let store = records::store_dir(project_dir);
    match review::page_for(&argument, &store, reader, reviewer, issuers) {
        Ok(mut page) => {
            if *choice != QueueChoice::default() {
                arrange(&mut page.snapshot, &argument.view, &page.queue, choice);
            }
            Page::Argument(page.snapshot)
        }
        Err(error) => rejected(&argument, &error.to_string()),
    }
}

/// Narrows and orders the queue of `snapshot` as `choice` says, from the
/// whole `queue` of `view`, and says so in [`Snapshot::listing`]. A filter by
/// tag or namespace narrows the list of every node too; one by state does
/// not, since a node that is not queued has no state of the queue.
pub fn arrange(
    snapshot: &mut Snapshot,
    view: &ArgumentView,
    queue: &ReviewQueue,
    choice: &QueueChoice,
) {
    let whole_walk = queue
        .items
        .iter()
        .filter(|item| item.state.takes_decision())
        .count();
    snapshot.queue = queue_data(&choice.arrange(view, queue));
    if !(choice.tags.is_empty() && choice.namespaces.is_empty()) {
        snapshot
            .order
            .retain(|id| view.node(id).is_some_and(|node| choice.admits_node(node)));
    }
    snapshot.listing = Some(Listing {
        states: choice
            .states
            .iter()
            .map(|state| state.name().to_owned())
            .collect(),
        tags: choice.tags.clone(),
        namespaces: choice.namespaces.clone(),
        order: choice.order.name().to_owned(),
        filters: choice.filters(),
        whole_targets: count(queue.items.len() + queue.blocked.len()),
        whole_walk: count(whole_walk),
    });
}

/// The rejection of a project that loaded but cannot be evaluated: the one
/// error that stopped it, after every warning the load had already raised —
/// a rejection lists every finding of the run, not only the last.
fn rejected(argument: &Argument, message: &str) -> Page {
    let diagnostics = Diagnostics {
        errors: vec![Error::unanchored(message)],
        warnings: argument.warnings.clone(),
    };
    Page::Rejected(Rejection {
        findings: findings(&argument.source_map, &diagnostics),
    })
}

/// The identifier of the project in `project_dir`, for [`Snapshot::project`]:
/// the first 16 hex digits of the SHA-256 of its canonical path. It is the
/// same for the same directory across runs of the server, and differs
/// between directories. It names the place, not the content: an edit keeps
/// it, and so does a copy only if it is the same directory. It is not a
/// secret and identifies nothing outside the machine.
#[must_use]
pub fn project_id(project_dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let path = std::fs::canonicalize(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    digest[..8]
        .iter()
        .fold(String::with_capacity(16), |mut hex, byte| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Arranges `argument`, its `evaluation` and its review `queue` for
/// presentation. It computes none of them: [`review::page`] does, and is the
/// only caller.
pub(crate) fn snapshot(
    argument: &Argument,
    evaluation: &Evaluation,
    queue: &ReviewQueue,
    reviewed: &Reviewed,
    targets: &[String],
) -> Snapshot {
    let Argument {
        evidence,
        view,
        source_map,
        warnings,
        ..
    } = argument;

    let blame: HashMap<&str, &[BlameReason]> = evaluation
        .blame
        .iter()
        .map(|blame| (blame.node.as_str(), blame.reasons.as_slice()))
        .collect();
    let review = review_states(queue);
    let takes_record: HashSet<&str> = targets.iter().map(String::as_str).collect();
    let relations = Relations::of(view);
    let roots: HashSet<&str> = view.roots.iter().map(String::as_str).collect();

    let nodes = view
        .nodes
        .iter()
        .zip(&evaluation.nodes)
        .enumerate()
        .map(|(index, (node, verdict))| {
            let status = status_of(
                node.side,
                verdict.established,
                blame.get(node.id.as_str()).copied().unwrap_or_default(),
            );
            let below = relations.below(index);
            let view_hash = current_hash(view, node, evidence).ok();
            let without = review::without_evidence(node, evidence);
            let blamed_below = below
                .iter()
                .filter(|&&below| blame.contains_key(view.nodes[below].id.as_str()))
                .count();
            NodeData {
                id: node.id.clone(),
                mode: node.mode,
                namespace: node.namespace.clone(),
                file: node.file.clone(),
                tags: node.tags.clone(),
                root: roots.contains(node.id.as_str()),
                parents: relations.parents[index]
                    .iter()
                    .map(|&parent| view.nodes[parent].id.clone())
                    .collect(),
                children: relations.children[index]
                    .iter()
                    .map(|&child| view.nodes[child].id.clone())
                    .collect(),
                below: count(below.len()),
                blamed_below: count(blamed_below),
                status,
                review: review.get(node.id.as_str()).cloned(),
                local: LocalContent::with_pieces(view, evidence, node, &argument.pieces),
                side: node.side,
                situation: takes_record
                    .contains(node.id.as_str())
                    .then(|| situation_of(node, without.is_some()))
                    .flatten(),
                without_evidence: without,
                holds: holds_on(&node.id, view_hash, evaluation, reviewed),
                holders: reviewed.holders.get(&node.id).cloned().unwrap_or_default(),
                view_hash,
                own: reviewed.own.get(&node.id).cloned(),
                accepted_before: reviewed.accepted_before.get(&node.id).cloned(),
                changed_since_accepted: reviewed.differences.get(&node.id).cloned(),
            }
        })
        .collect();

    let order = relations.topological_order();
    Snapshot {
        established: count(evaluation.established_count()),
        total: count(evaluation.total()),
        nodes,
        roots: view.roots.clone(),
        unreachable_roots: unreachable_roots(view, &relations, &roots),
        order: order
            .iter()
            .map(|&index| view.nodes[index].id.clone())
            .collect(),
        queue: queue_data(queue),
        unregistered: reviewed.unregistered.clone(),
        uncovered: uncovered_places(reviewed),
        failing_holds: failing_holds(view, evaluation, reviewed, targets),
        items: items_data(view, &argument.pieces),
        left_out: evaluation.left_out.clone(),
        policy_not_formal: evaluation.policy_not_formal.clone(),
        policy_version: (argument.policy_canonical.as_ref())
            .map(|policy| policy.version.to_string()),
        warnings: warning_findings(source_map, warnings),
        deadlines: Deadlines::of(&argument.manifest.phases),
        project: None,
        listing: None,
    }
}

/// Every item of `view` with the nodes that refer to it, as the page lists
/// them.
fn items_data(view: &ArgumentView, pieces: &Pieces) -> Vec<ItemData> {
    let mut referred: HashMap<&str, Vec<String>> = HashMap::new();
    let mut reached: HashMap<&str, Vec<String>> = HashMap::new();
    // The nodes are in sorted id order, and so is each list.
    for node in &view.nodes {
        for item in view.reached(&node.references) {
            let through = if node.references.contains(&item.id) {
                &mut referred
            } else {
                &mut reached
            };
            through
                .entry(item.id.as_str())
                .or_default()
                .push(node.id.clone());
        }
    }
    view.items
        .iter()
        .map(|item| ItemData {
            id: item.id.clone(),
            kind: item.kind,
            name: item.name.clone(),
            tags: item.tags.clone(),
            body: item.body.clone(),
            pieces: pieces.of(&item.id, &item.body),
            comment: item.comment.clone(),
            figure: item.figure.as_ref().map(|figure| FigureContent {
                path: figure.path.clone(),
                media_type: figure.media_type.clone(),
                digest: figure.digest.to_string(),
            }),
            referred_by: referred.remove(item.id.as_str()).unwrap_or_default(),
            reached_by: reached.remove(item.id.as_str()).unwrap_or_default(),
        })
        .collect()
}

/// The places a hold does not reach, as the page lists them.
fn uncovered_places(reviewed: &Reviewed) -> Vec<UncoveredPlace> {
    reviewed
        .uncovered
        .iter()
        .zip(&reviewed.not_stored)
        .map(|(gap, &text_not_stored)| UncoveredPlace {
            hold: gap.hold.to_string(),
            node: format!("{}:{}", gap.kind.name(), gap.node),
            listers: gap.listers.clone(),
            text_not_stored,
        })
        .collect()
}

/// A count as the page carries it. An argument is nowhere near `u32::MAX`
/// nodes; one that were would saturate rather than wrap.
fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The nodes nothing lists that are no root of the argument, by id.
fn unreachable_roots(
    view: &ArgumentView,
    relations: &Relations,
    roots: &HashSet<&str>,
) -> Vec<String> {
    view.nodes
        .iter()
        .enumerate()
        .filter(|(index, node)| {
            relations.parents[*index].is_empty() && !roots.contains(node.id.as_str())
        })
        .map(|(_, node)| node.id.clone())
        .collect()
}

/// The holds of `evaluation` that fail the overall result, as a page lists
/// them.
fn failing_holds(
    view: &ArgumentView,
    evaluation: &Evaluation,
    reviewed: &Reviewed,
    targets: &[String],
) -> Vec<FailingHold> {
    evaluation
        .holds
        .iter()
        .filter(|hold| hold.fails)
        .map(|hold| {
            // Every hold of the evaluation is one the store has.
            let side = reviewed.sides.get(&hold.id).copied().unwrap_or(Side::Pro);
            (hold, side)
        })
        .map(|(hold, side)| FailingHold {
            id: hold.id.clone(),
            by: hold.by.clone(),
            target: hold.target.clone(),
            comment: hold.comment.clone(),
            in_force_on: hold.in_force_on.clone(),
            lost_at: hold.lost_at.clone(),
            side,
            text: reviewed.texts.get(&hold.id).cloned(),
            abstained: reviewed.abstained.contains(&hold.id),
            released: reviewed.released.contains(&hold.id),
            unmet: hold.unmet.clone(),
            tags: hold.tags.clone(),
            without_target: !reviewed.targets.contains(&hold.target),
            destinations: targets
                .iter()
                .filter(|id| view.node(id).is_some_and(|node| node.side == Some(side)))
                .cloned()
                .collect(),
        })
        .collect()
}

/// The judgements `node`, one a record can be made on, takes; `None` for a
/// node on neither side, which takes none.
fn situation_of(node: &crate::view::ViewNode, without_evidence: bool) -> Option<Situation> {
    Some(match node.side? {
        Side::Pro if without_evidence => Situation::ProWithoutEvidence,
        Side::Pro => Situation::Pro,
        Side::Con if without_evidence => Situation::ConWithoutEvidence,
        Side::Con if review::takes_resolved(node) => Situation::ConWithShape,
        Side::Con => Situation::ConWithoutShape,
    })
}

/// The status of a node on `side` that is or is not in a good state, with
/// the causes of its own. A node of the con side is resolved or standing;
/// every other node is established or not.
fn status_of(side: Option<Side>, good: bool, reasons: &[BlameReason]) -> Status {
    match (side == Some(Side::Con), good) {
        (true, true) => Status::DefeaterResolved,
        (true, false) => Status::DefeaterStanding {
            reasons: reasons.to_vec(),
        },
        (false, true) => Status::Established,
        // Blamed with its causes, or failing through what it lists.
        (false, false) if reasons.is_empty() => Status::Unestablished,
        (false, false) => Status::Blamed {
            reasons: reasons.to_vec(),
        },
    }
}

/// The holds in force on the node `id`, in the order they were recorded,
/// each with the text it was placed on when that is stored.
fn holds_on(
    id: &String,
    now: Option<ViewHash>,
    evaluation: &Evaluation,
    reviewed: &Reviewed,
) -> Vec<HoldData> {
    evaluation
        .holds
        .iter()
        .filter(|hold| hold.in_force_on.contains(id))
        .map(|hold| HoldData {
            id: hold.id.clone(),
            by: hold.by.clone(),
            comment: hold.comment.clone(),
            target: hold.target.clone(),
            text: reviewed.texts.get(&hold.id).cloned(),
            abstained: reviewed.abstained.contains(&hold.id),
            released: reviewed.released.contains(&hold.id),
            unmet: hold.unmet.clone(),
            left_out_by: hold
                .left_out_on
                .iter()
                .find(|left| &left.node == id)
                .map(|left| left.rules.clone())
                .unwrap_or_default(),
            tags: hold.tags.clone(),
            without_target: !reviewed.targets.contains(&hold.target),
            same_as_now: now.is_some() && reviewed.hashes.get(&hold.id).copied() == now,
            remaining_holders: reviewed
                .remaining_holders
                .get(&(id.clone(), hold.id.clone()))
                .cloned()
                .unwrap_or_default(),
            comment_not_text: crate::defeater_notes::comment_not_text(&hold.comment)
                .map(str::to_owned),
        })
        .collect()
}

/// Each queued node's state, by id.
fn review_states(queue: &ReviewQueue) -> HashMap<&str, ReviewState> {
    let items = queue.items.iter().map(|item| {
        let state = match &item.state {
            QueueState::NotAccepted => ReviewState::NotAccepted,
            QueueState::ChangedSinceAccepted { by: approvers } => {
                ReviewState::ChangedSinceAccepted {
                    by: approvers.clone(),
                }
            }
            QueueState::AcceptedByOthers { by: approvers } => ReviewState::AcceptedByOthers {
                by: approvers.clone(),
            },
            QueueState::OnHold { by, undecided } => ReviewState::OnHold {
                by: by.clone(),
                undecided: *undecided,
            },
        };
        (item.id.as_str(), state)
    });
    let blocked = queue.blocked.iter().map(|item| {
        (
            item.id.as_str(),
            ReviewState::Blocked {
                reasons: item.reasons.clone(),
                held_by: item.held_by.clone(),
            },
        )
    });
    items.chain(blocked).collect()
}

fn queue_data(queue: &ReviewQueue) -> QueueData {
    let of = |group: ReviewGroup| -> Vec<String> {
        queue
            .items
            .iter()
            .filter(|item| {
                group
                    == match item.state {
                        QueueState::NotAccepted => ReviewGroup::NotAccepted,
                        QueueState::ChangedSinceAccepted { .. } => {
                            ReviewGroup::ChangedSinceAccepted
                        }
                        QueueState::AcceptedByOthers { .. } => ReviewGroup::AcceptedByOthers,
                        QueueState::OnHold { .. } => ReviewGroup::OnHold,
                    }
            })
            .map(|item| item.id.clone())
            .collect()
    };
    let groups = [
        (ReviewGroup::NotAccepted, of(ReviewGroup::NotAccepted)),
        (
            ReviewGroup::ChangedSinceAccepted,
            of(ReviewGroup::ChangedSinceAccepted),
        ),
        (
            ReviewGroup::AcceptedByOthers,
            of(ReviewGroup::AcceptedByOthers),
        ),
        (ReviewGroup::OnHold, of(ReviewGroup::OnHold)),
        (
            ReviewGroup::Blocked,
            queue.blocked.iter().map(|item| item.id.clone()).collect(),
        ),
    ]
    .into_iter()
    .filter(|(_, targets)| !targets.is_empty())
    .map(|(state, targets)| QueueGroup { state, targets })
    .collect();
    let walk = queue
        .items
        .iter()
        .filter(|item| item.state.takes_decision())
        .map(|item| item.id.clone())
        .collect();
    QueueData { walk, groups }
}

/// The edges of a view by node index — a node's index being its position in
/// sorted block-ID order.
///
/// They are the view's typed edges, of both lists: what a node lists as a
/// defeater is below it as what it lists as a supporter is, so that the page
/// reaches every node `inka check` reaches. A node's own `children` are its
/// supporters alone, and are not what is read here.
struct Relations {
    /// Each node's direct parents, ascending.
    parents: Vec<Vec<usize>>,
    /// Each node's direct children: its supporters, then its defeaters, in
    /// declaration order, each once.
    children: Vec<Vec<usize>>,
}

impl Relations {
    /// A child the view does not define is left out, as every pass over a
    /// hand-built view leaves it out; a checked project has none.
    fn of(view: &ArgumentView) -> Self {
        let index_of: HashMap<&str, usize> = view
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id.as_str(), index))
            .collect();
        // The view enumerates its edges parent by parent in node order, and
        // within a parent its supporters before its defeaters, so pushing in
        // that order gives both lists the order they are documented in.
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); view.nodes.len()];
        let mut parents: Vec<Vec<usize>> = vec![Vec::new(); view.nodes.len()];
        for edge in &view.edges {
            let (Some(&parent), Some(&child)) = (
                index_of.get(edge.parent.as_str()),
                index_of.get(edge.child.as_str()),
            ) else {
                continue;
            };
            // A block may name one block in both lists: one child, once.
            if !children[parent].contains(&child) {
                children[parent].push(child);
                parents[child].push(parent);
            }
        }
        for parents in &mut parents {
            parents.sort_unstable();
        }
        Self { parents, children }
    }

    /// Every node below `start`, each once.
    fn below(&self, start: usize) -> HashSet<usize> {
        let mut seen = HashSet::new();
        let mut pending = self.children[start].clone();
        while let Some(node) = pending.pop() {
            if seen.insert(node) {
                pending.extend(&self.children[node]);
            }
        }
        seen.remove(&start);
        seen
    }

    /// Parents before children; among the nodes ready at once, the lowest
    /// index first. Nodes on a cycle — which a checked project cannot have —
    /// never become ready and are left out.
    fn topological_order(&self) -> Vec<usize> {
        let mut waiting: Vec<usize> = self.parents.iter().map(Vec::len).collect();
        let mut ready: BinaryHeap<Reverse<usize>> = waiting
            .iter()
            .enumerate()
            .filter(|&(_, &parents)| parents == 0)
            .map(|(index, _)| Reverse(index))
            .collect();
        let mut order = Vec::with_capacity(waiting.len());
        while let Some(Reverse(node)) = ready.pop() {
            order.push(node);
            for &child in &self.children[node] {
                waiting[child] -= 1;
                if waiting[child] == 0 {
                    ready.push(Reverse(child));
                }
            }
        }
        order
    }
}

fn warning_findings(source_map: &SourceMap, warnings: &[Warning]) -> Vec<Finding> {
    let diagnostics = Diagnostics {
        errors: Vec::new(),
        warnings: warnings.to_vec(),
    };
    findings(source_map, &diagnostics)
}

/// Every finding in source order, each with where it points.
fn findings(source_map: &SourceMap, diagnostics: &Diagnostics) -> Vec<Finding> {
    diagnostics
        .in_source_order()
        .into_iter()
        .map(|diagnostic| Finding {
            severity: match diagnostic {
                DiagnosticRef::Error(_) => Severity::Error,
                DiagnosticRef::Warning(_) => Severity::Warning,
            },
            message: diagnostic.message().to_owned(),
            location: diagnostic.span().and_then(|span| {
                let file = source_map.file(span.file_id)?;
                let (line, column) = file.line_col(span.start);
                Some(Location {
                    path: file.path.display().to_string(),
                    line: count(line + 1),
                    column: count(column + 1),
                })
            }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::argument::load_argument;

    /// An unsigned judge, as the records of these tests are made.
    fn unsigned(reviewer: &str) -> crate::judge::Judge {
        crate::judge::Judge {
            reviewer: reviewer.to_owned(),
            display_name: None,
            frontend: crate::record::node::Frontend::Serve,
        }
    }

    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    use ts_rs::TS;

    /// Records an accept of `target`, or with `hold` a hold that says so, as
    /// the walk of a review would, on nothing that was shown.
    fn record<S: crate::storage::Storage>(
        reviewer: &Reviewer<'_, S>,
        view: &ArgumentView,
        evidence: &crate::evidence::EvidenceSet,
        target: &str,
        hold: Option<&str>,
        timestamp: Timestamp,
    ) -> Result<(), DecideError> {
        let target = target.to_owned();
        let operation = match hold {
            None => Operation::Accept {
                target,
                comment: None,
                until: None,
            },
            Some(comment) => Operation::Hold {
                target,
                comment: Some(comment.to_owned()),
            },
        };
        crate::recording::apply(
            reviewer,
            view,
            evidence,
            Expected::default(),
            operation,
            timestamp,
        )
        .map(|_| ())
    }

    const MANIFEST: &str = "[project]\nname = \"t\"\n\n[values]\nfiles = []\n";

    fn block(keyword: &str, id: &str, children: &[&str]) -> String {
        let children = if children.is_empty() {
            String::new()
        } else {
            format!(
                "    supporters:\n        {}\n",
                children.join(",\n        ")
            )
        };
        format!("{keyword} {id} {{\n    ```\n    {id} holds\n    ```\n{children}}}\n\n")
    }

    /// A diamond with a spare leaf, split over two files:
    ///
    /// ```text
    /// root ─┬─ left ──┐
    ///       └─ right ─┴─ shared
    ///            └─ lonely
    /// ```
    fn diamond() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest is written");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
        fs::write(
            dir.path().join("argument/a.inka"),
            block("objective", "root", &["left", "right"])
                + &block("structure", "left", &["shared"]),
        )
        .expect("the first file is written");
        fs::write(
            dir.path().join("argument/b.inka"),
            block("structure", "right", &["shared", "lonely"])
                + &block("fiat", "shared", &[])
                + &block("fiat", "lonely", &[]),
        )
        .expect("the second file is written");
        dir
    }

    fn accept(dir: &Path, targets: &[&str]) {
        let argument = load_argument(dir).expect("the project loads");
        let records_dir = dir.join(crate::records::RECORDS_DIR);
        let reviewer = Reviewer {
            storage: &WorkingTree::new(dir),
            records_dir: &records_dir,
            approver: "iwata",
            phase: "",
            policy_canonical: None,
            frontend: crate::record::node::Frontend::Serve,
            issuers: crate::identity::Issuers::shipped(),
            device: None,
        };
        for target in targets {
            record(
                &reviewer,
                &argument.view,
                &argument.evidence,
                target,
                None,
                "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
            )
            .expect("the approval records");
        }
    }

    fn snapshot_of(dir: &Path) -> Snapshot {
        match page(dir, None, crate::identity::Issuers::shipped()) {
            Page::Argument(snapshot) => snapshot,
            Page::Rejected(rejection) => panic!("the project should present: {rejection:?}"),
        }
    }

    fn node<'s>(snapshot: &'s Snapshot, id: &str) -> &'s NodeData {
        snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .expect("the snapshot has the node")
    }

    #[test]
    fn a_project_id_names_the_directory_and_not_a_path_to_it() {
        // Arrange
        let dir = diamond();
        let other = diamond();
        let roundabout = dir.path().join("argument").join("..");

        // Act
        let id = project_id(dir.path());

        // Assert
        assert_eq!(id.len(), 16);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id}");
        assert_eq!(project_id(&roundabout), id);
        assert_ne!(project_id(other.path()), id);
        assert_eq!(
            snapshot_of(dir.path()).project,
            None,
            "the core leaves it to the server"
        );
    }

    #[test]
    fn nodes_come_in_sorted_id_order_with_their_relations() {
        // Arrange
        let dir = diamond();

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        let ids: Vec<&str> = snapshot.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["left", "lonely", "right", "root", "shared"]);
        assert_eq!(snapshot.roots, ["root"]);
        assert!(node(&snapshot, "root").root);
        assert!(!node(&snapshot, "left").root);
        assert_eq!(node(&snapshot, "shared").parents, ["left", "right"]);
        assert_eq!(node(&snapshot, "right").children, ["shared", "lonely"]);
    }

    #[test]
    fn the_order_puts_parents_first_and_breaks_ties_by_id() {
        // Arrange
        let dir = diamond();

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert: `shared` waits for both parents, so `lonely` overtakes it.
        assert_eq!(
            snapshot.order,
            ["root", "left", "right", "lonely", "shared"]
        );
    }

    #[test]
    fn a_node_shared_by_two_parents_is_counted_below_once() {
        // Arrange
        let dir = diamond();

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        assert_eq!(node(&snapshot, "root").below, 4);
        assert_eq!(node(&snapshot, "right").below, 2);
        assert_eq!(node(&snapshot, "shared").below, 0);
    }

    #[test]
    fn status_tells_blamed_from_unestablished_only_through_children() {
        // Arrange: everything accepted but `left`.
        let dir = diamond();
        accept(dir.path(), &["root", "right", "shared", "lonely"]);

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        assert_eq!((snapshot.established, snapshot.total), (3, 5));
        assert_eq!(node(&snapshot, "right").status, Status::Established);
        assert_eq!(
            node(&snapshot, "left").status,
            Status::Blamed {
                reasons: vec![BlameReason::MissingAcceptance],
            }
        );
        assert_eq!(node(&snapshot, "root").status, Status::Unestablished);
        assert_eq!(node(&snapshot, "root").blamed_below, 1);
        assert_eq!(node(&snapshot, "right").blamed_below, 0);
    }

    #[test]
    fn the_queue_groups_by_state_and_walks_what_can_take_a_decision() {
        // Arrange: `shared` is held, the leaves-first rest is not accepted.
        let dir = diamond();
        let argument = load_argument(dir.path()).expect("the project loads");
        let records_dir = dir.path().join(crate::records::RECORDS_DIR);
        record(
            &Reviewer {
                storage: &WorkingTree::new(dir.path()),
                records_dir: &records_dir,
                approver: "iwata",
                phase: "",
                policy_canonical: None,
                frontend: crate::record::node::Frontend::Serve,
                issuers: crate::identity::Issuers::shipped(),
                device: None,
            },
            &argument.view,
            &argument.evidence,
            "shared",
            Some("not yet"),
            "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
        )
        .expect("the hold records");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        assert_eq!(snapshot.queue.walk, ["left", "lonely", "right", "root"]);
        assert_eq!(
            snapshot.queue.groups,
            [
                QueueGroup {
                    state: ReviewGroup::NotAccepted,
                    targets: vec![
                        "left".to_owned(),
                        "lonely".to_owned(),
                        "right".to_owned(),
                        "root".to_owned(),
                    ],
                },
                QueueGroup {
                    state: ReviewGroup::OnHold,
                    targets: vec!["shared".to_owned()],
                },
            ]
        );
        assert_eq!(
            node(&snapshot, "shared").review,
            Some(ReviewState::OnHold {
                by: vec![unsigned("iwata")],
                undecided: false,
            })
        );
        assert_eq!(
            node(&snapshot, "left").review,
            Some(ReviewState::NotAccepted)
        );
    }

    #[test]
    fn a_node_carries_its_local_view_and_the_hash_a_decision_would_name() {
        // Arrange
        let dir = diamond();
        let argument = load_argument(dir.path()).expect("the project loads");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        let right = node(&snapshot, "right");
        let view_node = argument.view.node("right").expect("the view has the node");
        assert_eq!(
            right.local,
            LocalContent::of(&argument.view, &argument.evidence, view_node)
        );
        assert_eq!(
            right.view_hash,
            current_hash(&argument.view, view_node, &argument.evidence).ok()
        );
        assert!(right.view_hash.is_some());
    }

    #[test]
    fn an_accepted_node_leaves_the_queue_and_keeps_its_hash() {
        // Arrange
        let dir = diamond();
        accept(dir.path(), &["lonely"]);

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        let lonely = node(&snapshot, "lonely");
        assert_eq!(lonely.review, None);
        assert!(lonely.view_hash.is_some());
        assert!(!snapshot.queue.walk.contains(&"lonely".to_owned()));
    }

    #[test]
    fn a_node_others_accepted_stays_in_the_queue_of_a_reviewer_who_has_not() {
        // Arrange: iwata accepted `lonely`.
        let dir = diamond();
        accept(dir.path(), &["lonely"]);
        let snapshot_for = |reviewer: &str| match page(
            dir.path(),
            Some(reviewer),
            crate::identity::Issuers::shipped(),
        ) {
            Page::Argument(snapshot) => snapshot,
            Page::Rejected(rejection) => panic!("the fixture presents: {rejection:?}"),
        };

        // Act
        let sato = snapshot_for("sato");
        let iwata = snapshot_for("iwata");

        // Assert: sato can still take a decision on it; iwata is done with it.
        assert_eq!(
            node(&sato, "lonely").review,
            Some(ReviewState::AcceptedByOthers {
                by: vec![unsigned("iwata")],
            })
        );
        assert!(sato.queue.walk.contains(&"lonely".to_owned()));
        assert!(sato.queue.groups.contains(&QueueGroup {
            state: ReviewGroup::AcceptedByOthers,
            targets: vec!["lonely".to_owned()],
        }));
        assert_eq!(node(&sato, "lonely").status, Status::Established);
        assert_eq!(node(&iwata, "lonely").review, None);
        assert!(!iwata.queue.walk.contains(&"lonely".to_owned()));
    }

    #[test]
    fn a_node_others_hold_is_walked_by_a_reviewer_who_has_not_judged_it() {
        // Arrange: iwata holds `lonely`.
        let dir = diamond();
        let argument = load_argument(dir.path()).expect("the project loads");
        let records_dir = dir.path().join(crate::records::RECORDS_DIR);
        record(
            &Reviewer {
                storage: &WorkingTree::new(dir.path()),
                records_dir: &records_dir,
                approver: "iwata",
                phase: "",
                policy_canonical: None,
                frontend: crate::record::node::Frontend::Serve,
                issuers: crate::identity::Issuers::shipped(),
                device: None,
            },
            &argument.view,
            &argument.evidence,
            "lonely",
            Some("not yet"),
            "2026-09-10T08:30:00Z".parse().expect("a valid timestamp"),
        )
        .expect("the hold records");
        let snapshot_for = |reviewer: Option<&str>| match page(
            dir.path(),
            reviewer,
            crate::identity::Issuers::shipped(),
        ) {
            Page::Argument(snapshot) => snapshot,
            Page::Rejected(rejection) => panic!("the fixture presents: {rejection:?}"),
        };
        let held = |undecided: bool| {
            Some(ReviewState::OnHold {
                by: vec![unsigned("iwata")],
                undecided,
            })
        };

        // Act
        let sato = snapshot_for(Some("sato"));
        let iwata = snapshot_for(Some("iwata"));
        let nobody = snapshot_for(None);

        // Assert: listed as on hold for everyone, and walked by each who has
        // neither released the hold nor abstained on it — iwata, who placed
        // it, among them; a page with no reviewer walks nothing.
        for snapshot in [&sato, &iwata] {
            assert_eq!(node(snapshot, "lonely").review, held(true));
            assert!(snapshot.queue.walk.contains(&"lonely".to_owned()));
        }
        assert_eq!(node(&nobody, "lonely").review, held(false));
        assert!(!nobody.queue.walk.contains(&"lonely".to_owned()));
    }

    #[test]
    fn a_source_that_does_not_parse_is_rejected_with_where_it_points() {
        // Arrange
        let dir = diamond();
        fs::write(dir.path().join("argument/b.inka"), "fiat broken {\n")
            .expect("the file is written");

        // Act
        let page = page(dir.path(), None, crate::identity::Issuers::shipped());

        // Assert
        let Page::Rejected(rejection) = page else {
            panic!("a broken source presents nothing");
        };
        let finding = rejection.findings.first().expect("a finding");
        assert_eq!(finding.severity, Severity::Error);
        let location = finding
            .location
            .as_ref()
            .expect("a syntax error is anchored");
        assert!(location.path.ends_with("b.inka"));
        assert!(location.line >= 1 && location.column >= 1);
    }

    #[test]
    fn a_missing_project_and_a_broken_acceptances_store_are_rejected_unanchored() {
        // Arrange
        let empty = tempfile::tempdir().expect("a temporary directory");
        let broken = diamond();
        fs::create_dir(broken.path().join(crate::records::RECORDS_DIR))
            .expect("the store is created");
        fs::write(
            broken
                .path()
                .join(crate::records::RECORDS_DIR)
                .join("iwata.jsonl"),
            "not json\n",
        )
        .expect("the record file is written");

        for dir in [empty.path(), broken.path()] {
            // Act
            let page = page(dir, None, crate::identity::Issuers::shipped());

            // Assert
            let Page::Rejected(rejection) = page else {
                panic!("nothing presents");
            };
            assert_eq!(rejection.findings.len(), 1);
            assert_eq!(rejection.findings[0].severity, Severity::Error);
            assert_eq!(rejection.findings[0].location, None);
        }
    }

    #[test]
    fn a_rejection_after_loading_keeps_the_warnings_the_load_raised() {
        // Arrange: a node no objective reaches, which only warns, and an
        // record store that cannot be read, which stops the page.
        let dir = diamond();
        let stray = dir.path().join("argument/c.inka");
        fs::write(&stray, block("fiat", "stray", &[])).expect("the stray node is written");
        fs::create_dir(dir.path().join(crate::records::RECORDS_DIR)).expect("the store is created");
        fs::write(
            dir.path()
                .join(crate::records::RECORDS_DIR)
                .join("iwata.jsonl"),
            "not json\n",
        )
        .expect("the record file is written");

        // Act
        let page = page(dir.path(), None, crate::identity::Issuers::shipped());

        // Assert: the anchored warning first, then the unanchored error.
        let Page::Rejected(rejection) = page else {
            panic!("an unreadable store presents nothing");
        };
        let severities: Vec<Severity> = rejection
            .findings
            .iter()
            .map(|finding| finding.severity)
            .collect();
        assert_eq!(severities, [Severity::Warning, Severity::Error]);
        assert!(rejection.findings[0].message.contains("stray"));
        let location = rejection.findings[0]
            .location
            .as_ref()
            .expect("the warning points at the node");
        assert!(location.path.ends_with("c.inka"));
        assert_eq!(rejection.findings[1].location, None);
    }

    #[test]
    fn a_warning_does_not_keep_the_argument_from_presenting() {
        // Arrange
        let dir = diamond();
        fs::write(
            dir.path().join("argument/c.inka"),
            block("fiat", "stray", &[]),
        )
        .expect("the stray node is written");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        assert_eq!(snapshot.warnings.len(), 1);
        assert_eq!(snapshot.warnings[0].severity, Severity::Warning);
        assert!(snapshot.nodes.iter().any(|node| node.id == "stray"));
    }

    #[test]
    fn the_topmost_nodes_no_objective_reaches_are_roots_of_their_own() {
        // Arrange: an unreachable pair; only its top has no parent.
        let dir = diamond();
        fs::write(
            dir.path().join("argument/c.inka"),
            block("structure", "stray", &["under"]) + &block("fiat", "under", &[]),
        )
        .expect("the stray nodes are written");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        assert_eq!(snapshot.roots, ["root"]);
        assert_eq!(snapshot.unreachable_roots, ["stray"]);
        assert_eq!(node(&snapshot, "under").parents, ["stray"]);
    }

    #[test]
    fn a_node_only_a_defeaters_list_names_is_below_the_node_that_lists_it() {
        // Arrange: a project whose root is argued against by
        // `doubt`, which is answered by `answer`; nothing supports either.
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest is written");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
        fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    root holds\n    ```\n    supporters: leaf\n    \
             defeaters: doubt\n}\n\n\
             fiat leaf {\n    ```\n    leaf holds\n    ```\n}\n\n\
             fiat doubt {\n    ```\n    doubt holds\n    ```\n    defeaters: answer\n}\n\n\
             fiat answer {\n    ```\n    answer holds\n    ```\n}\n",
        )
        .expect("the argument is written");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert: `inka check` reaches both, and so does the page — neither
        // is a root of its own, each has the node that lists it as a parent,
        // and both count among what lies below the root.
        assert_eq!(snapshot.roots, ["root"]);
        assert_eq!(snapshot.unreachable_roots, Vec::<String>::new());
        assert_eq!(node(&snapshot, "doubt").parents, ["root"]);
        assert_eq!(node(&snapshot, "answer").parents, ["doubt"]);
        assert_eq!(node(&snapshot, "root").children, ["leaf", "doubt"]);
        assert_eq!(node(&snapshot, "doubt").children, ["answer"]);
        assert_eq!(node(&snapshot, "root").below, 3);
        // Parents before children over the edges of both lists; among the
        // nodes ready together, block-ID order: `answer` follows `doubt`.
        assert_eq!(snapshot.order, ["root", "doubt", "answer", "leaf"]);
    }

    #[test]
    fn a_node_named_in_both_lists_of_one_block_is_its_child_once() {
        // Arrange: no objective reaches `orphan`, so it may name `x` in both
        // of its lists and the project still checks, with the warning.
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(dir.path().join("inka.toml"), MANIFEST).expect("the manifest is written");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
        fs::write(
            dir.path().join("argument/a.inka"),
            "objective root {\n    ```\n    root holds\n    ```\n    supporters: leaf\n}\n\n\
             fiat leaf {\n    ```\n    leaf holds\n    ```\n}\n\n\
             structure orphan {\n    ```\n    orphan holds\n    ```\n    supporters: x\n    \
             defeaters: x\n}\n\n\
             fiat x {\n    ```\n    x holds\n    ```\n}\n",
        )
        .expect("the argument is written");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert: two edges of the view, one relation of the page — the
        // parent lists the child once, the child has the parent once, one
        // node lies below, and each node is in the order once.
        assert_eq!(node(&snapshot, "orphan").children, ["x"]);
        assert_eq!(node(&snapshot, "x").parents, ["orphan"]);
        assert_eq!(node(&snapshot, "orphan").below, 1);
        assert_eq!(snapshot.unreachable_roots, ["orphan"]);
        assert_eq!(snapshot.order, ["orphan", "root", "leaf", "x"]);
    }

    #[test]
    fn an_argument_every_objective_reaches_has_no_unreachable_root() {
        // Arrange & Act
        let snapshot = snapshot_of(diamond().path());

        // Assert
        assert_eq!(snapshot.unreachable_roots, Vec::<String>::new());
    }

    #[test]
    fn an_acceptance_of_earlier_content_reads_as_stale_and_stays_in_the_walk() {
        // Arrange: accept the leaf, then reword it.
        let dir = diamond();
        accept(dir.path(), &["lonely"]);
        let file = dir.path().join("argument/b.inka");
        let reworded = fs::read_to_string(&file)
            .expect("the file reads")
            .replace("lonely holds", "lonely holds, reworded");
        fs::write(&file, reworded).expect("the file is rewritten");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        let lonely = node(&snapshot, "lonely");
        assert_eq!(
            lonely.review,
            Some(ReviewState::ChangedSinceAccepted {
                by: vec![unsigned("iwata")],
            })
        );
        assert_eq!(
            lonely.status,
            Status::Blamed {
                reasons: vec![BlameReason::ChangedSinceAccepted {
                    by: vec![unsigned("iwata")],
                }],
            }
        );
        assert!(snapshot.queue.walk.contains(&"lonely".to_owned()));
        assert!(snapshot.queue.groups.contains(&QueueGroup {
            state: ReviewGroup::ChangedSinceAccepted,
            targets: vec!["lonely".to_owned()],
        }));
    }

    #[test]
    fn a_node_past_its_deadline_is_blocked_out_of_the_walk_and_keeps_its_hash() {
        // Arrange: the current phase is past the leaf's `until:`.
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(
            dir.path().join("inka.toml"),
            format!("{MANIFEST}\n[policy]\nfile = \"project.inkapolicy\"\n"),
        )
        .expect("the manifest is written");
        fs::write(
            dir.path().join("project.inkapolicy"),
            "phases { M1, M2 }\ncurrent M2\n",
        )
        .expect("the policy is written");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
        fs::write(
            dir.path().join("argument/a.inka"),
            block("objective", "root", &["debt"])
                + "fiat debt {\n    ```\n    debt holds\n    ```\n    until: M1\n}\n",
        )
        .expect("the argument is written");

        // Act
        let snapshot = snapshot_of(dir.path());

        // Assert
        let debt = node(&snapshot, "debt");
        assert_eq!(
            debt.review,
            Some(ReviewState::Blocked {
                reasons: vec![BlockedReason::UntilExpired {
                    until: "M1".to_owned(),
                }],
                held_by: Vec::new(),
            })
        );
        assert!(debt.view_hash.is_some());
        assert_eq!(snapshot.queue.walk, ["root"]);
        assert!(snapshot.queue.groups.contains(&QueueGroup {
            state: ReviewGroup::Blocked,
            targets: vec!["debt".to_owned()],
        }));
    }

    #[test]
    fn a_page_serializes_under_its_kind() {
        // Arrange
        let empty = tempfile::tempdir().expect("a temporary directory");

        // Act
        let json = serde_json::to_value(page(
            empty.path(),
            None,
            crate::identity::Issuers::shipped(),
        ))
        .expect("a page serializes");

        // Assert
        assert_eq!(json["kind"], "rejected");
        assert_eq!(json["findings"][0]["severity"], "error");
    }

    fn request(target: &str, view_hash: &str, decision: DecisionData) -> DecisionRequest {
        DecisionRequest {
            target: Some(target.to_owned()),
            view_hash: Some(view_hash.to_owned()),
            side: Some(Side::Pro),
            decision,
        }
    }

    fn stamp() -> Timestamp {
        "2026-09-10T08:30:00Z".parse().expect("a valid timestamp")
    }

    fn hash_on_screen(dir: &Path, id: &str) -> String {
        let hash = node(&snapshot_of(dir), id)
            .view_hash
            .expect("the node can be decided on");
        serde_json::to_value(hash)
            .expect("a hash serializes")
            .as_str()
            .expect("a hash is a string")
            .to_owned()
    }

    #[test]
    fn a_decision_naming_the_hash_on_screen_is_recorded_as_the_server_s_reviewer() {
        // Arrange
        let dir = diamond();
        let shown = hash_on_screen(dir.path(), "lonely");

        // Act
        let response = decide(
            dir.path(),
            "iwata",
            request(
                "lonely",
                &shown,
                DecisionData::Accept {
                    comment: None,
                    until: None,
                },
            ),
            stamp(),
            crate::identity::Issuers::shipped(),
            None,
        );

        // Assert: the answer names the one record written.
        let answer = serde_json::to_value(&response).expect("JSON");
        assert_eq!(answer["outcome"], "recorded");
        assert_eq!(
            answer["records"].as_array().map(Vec::len),
            Some(1),
            "{answer}"
        );
        let records = crate::records::load(
            &dir.path().join(crate::records::RECORDS_DIR),
            crate::identity::Issuers::shipped(),
        )
        .expect("the store reads")
        .into_nodes();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].reviewer(), "iwata");
        assert_eq!(records[0].label(), crate::record::node::Label::Accept);
        assert_eq!(node(&snapshot_of(dir.path()), "lonely").review, None);
    }

    /// A project with one leaf under its objective, whose
    /// policy is `policy`.
    fn project_with_policy(policy: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary directory");
        fs::write(
            dir.path().join("inka.toml"),
            "[project]\nname = \"t\"\n\n[values]\nfiles = []\n\n[policy]\n\
             file = \"project.inkapolicy\"\n",
        )
        .expect("the manifest is written");
        fs::write(dir.path().join("project.inkapolicy"), policy).expect("the policy is written");
        fs::create_dir(dir.path().join("argument")).expect("the argument directory is created");
        fs::write(
            dir.path().join("argument/a.inka"),
            block("objective", "root", &["leaf"]) + &block("fiat", "leaf", &[]),
        )
        .expect("the argument is written");
        dir
    }

    #[test]
    fn a_decision_is_a_record_that_names_the_policy() {
        const RULES: &str = "accept fiat * {\n    require: any(1)\n}\n";
        let with_phases = format!("phases {{ pdr, cdr }}\ncurrent pdr\n\n{RULES}");
        for (policy, phase) in [(with_phases.as_str(), Some("pdr")), (RULES, None)] {
            // Arrange
            let dir = project_with_policy(policy);
            let version = crate::argument::load_argument(dir.path())
                .unwrap_or_else(|rejected| panic!("it loads: {:?}", rejected.diagnostics))
                .policy_canonical
                .expect("the project has a policy")
                .version;
            let shown = hash_on_screen(dir.path(), "leaf");

            // Act
            let response = decide_with(
                &crate::storage::WorkingTree::new(dir.path()),
                dir.path(),
                "iwata",
                request(
                    "leaf",
                    &shown,
                    DecisionData::Hold {
                        comment: "not shown yet".to_owned(),
                    },
                ),
                stamp(),
                crate::identity::Issuers::shipped(),
                None,
            );

            // Assert: the one record written is a record on the node,
            // with the version of the policy in the file and its current
            // phase, or none where the policy declares no phases.
            let DecisionResponse::Recorded { records, defeaters } = &response else {
                panic!("the hold is recorded: {response:?}");
            };
            assert_eq!(*defeaters, None);
            let stored = crate::records::load(
                &dir.path().join(crate::records::RECORDS_DIR),
                crate::identity::Issuers::shipped(),
            )
            .expect("the store reads");
            let [record] = stored.on_nodes() else {
                panic!("one record on a node: {stored:?}");
            };
            assert_eq!(*records, [record.id().to_string()]);
            assert_eq!(record.policy_hash(), Some(version.to_string().as_str()));
            assert_eq!(record.phase(), phase);
            let line = fs::read_to_string(dir.path().join("records/iwata.jsonl"))
                .expect("the record file reads");
            let phase_written = phase.map_or("null".to_owned(), |phase| format!("\"{phase}\""));
            assert!(
                line.contains(&format!("\"phase\":{phase_written},")),
                "{line}"
            );
            // The page reads the record back as the hold on the node.
            let page = snapshot_of(dir.path());
            let holds = &node(&page, "leaf").holds;
            assert_eq!(holds.len(), 1, "{holds:?}");
            assert_eq!(holds[0].id, records[0]);
            assert_eq!(holds[0].by.reviewer, "iwata");
            assert_eq!(holds[0].comment, "not shown yet");
        }
    }

    #[test]
    fn a_decision_on_content_edited_since_it_was_shown_writes_nothing() {
        // Arrange: the page showed the leaf, then the leaf was reworded.
        let dir = diamond();
        let shown = hash_on_screen(dir.path(), "lonely");
        let file = dir.path().join("argument/b.inka");
        let reworded = fs::read_to_string(&file)
            .expect("the file reads")
            .replace("lonely holds", "lonely holds, reworded");
        fs::write(&file, reworded).expect("the file is rewritten");

        // Act
        let response = decide(
            dir.path(),
            "iwata",
            request(
                "lonely",
                &shown,
                DecisionData::Accept {
                    comment: None,
                    until: None,
                },
            ),
            stamp(),
            crate::identity::Issuers::shipped(),
            None,
        );

        // Assert
        assert_eq!(response, DecisionResponse::Changed);
        assert!(!dir.path().join(crate::records::RECORDS_DIR).exists());
    }

    #[test]
    fn a_decision_that_cannot_be_recorded_as_asked_is_refused_with_the_reason() {
        // Arrange
        let dir = diamond();
        let shown = hash_on_screen(dir.path(), "lonely");
        let accept = || DecisionData::Accept {
            comment: None,
            until: None,
        };
        let refusal = |request: DecisionRequest| match decide(
            dir.path(),
            "iwata",
            request,
            stamp(),
            crate::identity::Issuers::shipped(),
            None,
        ) {
            DecisionResponse::Refused { message, .. } => message,
            other => panic!("expected a refusal, got {other:?}"),
        };

        // Act & Assert
        assert_eq!(
            refusal(request("absent", &shown, accept())),
            "no block named `absent` in the argument"
        );
        assert!(refusal(request("lonely", "sha256:nope", accept())).contains("not a view hash"));
        assert!(
            refusal(request(
                "lonely",
                &shown,
                DecisionData::Hold {
                    comment: "  ".to_owned()
                }
            ))
            .contains("comment")
        );
        assert!(!dir.path().join(crate::records::RECORDS_DIR).exists());
    }

    #[test]
    fn a_request_is_read_from_the_json_a_page_sends() {
        // Arrange
        let json = r#"{"target":"leaf","view_hash":"sha256:00","side":"pro","decision":{"label":"hold","comment":"not yet"}}"#;

        // Act
        let parsed: DecisionRequest = serde_json::from_str(json).expect("the request parses");

        // Assert
        assert_eq!(
            parsed,
            request(
                "leaf",
                "sha256:00",
                DecisionData::Hold {
                    comment: "not yet".to_owned()
                }
            )
        );
    }

    /// Where the front end keeps the types generated from this module.
    fn generated_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/generated")
    }

    fn typescript_files(dir: &Path) -> BTreeMap<String, String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return BTreeMap::new();
        };
        entries
            .map(|entry| entry.expect("a directory entry").path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ts"))
            .map(|path| {
                let name = path
                    .file_name()
                    .expect("a file has a name")
                    .to_string_lossy()
                    .into_owned();
                (
                    name,
                    fs::read_to_string(&path).expect("a generated file reads"),
                )
            })
            .collect()
    }

    /// The TypeScript the front end compiles against is what these Rust types
    /// generate. Regenerate with `INKA_UPDATE_GENERATED=1 cargo test -p
    /// inka-core`.
    #[test]
    fn generated() {
        // Arrange
        let fresh_dir = tempfile::tempdir().expect("a temporary directory");
        let config = ts_rs::Config::new()
            .with_out_dir(fresh_dir.path())
            .with_large_int("number");

        // Act
        Page::export_all(&config).expect("the page types export");
        Session::export_all(&config).expect("the session types export");
        DecisionRequest::export_all(&config).expect("the request types export");
        DecisionResponse::export_all(&config).expect("the response types export");
        PreviewRequest::export_all(&config).expect("the preview request types export");
        PolicyPage::export_all(&config).expect("the policy page types export");
        PartDecisionRequest::export_all(&config).expect("the part request types export");
        Preview::export_all(&config).expect("the preview types export");
        crate::policy::accounts::ConversionReport::export_all(&config)
            .expect("the conversion report types export");
        // The generator leaves spaces at line ends; the repository's hooks
        // would strip them and put the files out of date.
        let fresh: BTreeMap<String, String> = typescript_files(fresh_dir.path())
            .into_iter()
            .map(|(name, text)| {
                let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
                (name, lines.join("\n") + "\n")
            })
            .collect();

        // The one list that is not a type: the characters drawn as a
        // stand-in, which the page splits a text by.
        let mut fresh = fresh;
        fresh.insert("standIns.ts".to_owned(), crate::stand_in::typescript());

        // Assert
        if std::env::var_os("INKA_UPDATE_GENERATED").is_some() {
            let dir = generated_dir();
            for stale in typescript_files(&dir).keys() {
                fs::remove_file(dir.join(stale)).expect("a stale file is removed");
            }
            fs::create_dir_all(&dir).expect("the directory is created");
            for (name, text) in &fresh {
                fs::write(dir.join(name), text).expect("a generated file is written");
            }
        }
        assert!(
            fresh == typescript_files(&generated_dir()),
            "web/src/generated is out of date; run `INKA_UPDATE_GENERATED=1 cargo test -p inka-core`"
        );
    }
}

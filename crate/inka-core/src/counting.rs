//! Which records count, and for which nodes: the counting rule of a
//! project.
//!
//! Two things are decided here, and nowhere else.
//!
//! **Which acceptances count for a node.** An acceptance is matched by content,
//! not by name: it counts for a node when its kind and view hash are the
//! node's, so a rename loses nothing and two nodes with the same local view
//! share their acceptances. Its label must fit the node's side — `accept` on
//! the pro side, `resolved` on the con side — and it must be its
//! approver's last judgement on that target. A judgement is an accept, a
//! resolved, a hold, or an abstain that refers to no hold; a release and an
//! abstain on a hold are about the hold, and neither replace a judgement nor
//! are one.
//!
//! **Where a hold is in force.** A hold is in force from its record until the
//! releases that refer to it end it, and nothing else does: any one release
//! does, unless the `release` rules of a policy on the hold ask for more
//! ([`HoldRuling`]). The nodes it is in force on are worked out by [`place`]
//! from the current argument and what the record says of the argument it
//! was written in, so that unlisting, removing or renaming nodes does not
//! shake it off. Of those, it stops each whose `hold` rules it passes.
//!
//! Whether the acceptances that count are enough is asked of the policy, in
//! a project that has one ([`crate::policy::count`]): they must
//! meet every rule that applies to the node. Without a policy, or with no
//! rule applying, one acceptance from anyone is.
//!
//! What a node needs of the nodes it lists is not decided here: that is
//! evaluation's one rule for the good state of a node.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::argument::Argument;
use crate::eval::{
    BlameReason, EvalError, HoldStanding, LeftOutOn, LeftOutRecord, PastUntil, PhaseOrder,
    Standing, expired_deadline,
};
use crate::evidence::EvidenceSet;
use crate::graph::Side;
use crate::hash::{LocalView, ViewHash};
use crate::identity::Signer;
use crate::judge::{Judge, judges_of};
use crate::manifest::PhasesSection;
use crate::policy::ast::Policy;
use crate::policy::count::{HoldRules, NodeRules, Roles};
pub use crate::policy::count::{LeftOut, NeverCounts, NotCounted};
use crate::policy::formal::Formality;
use crate::record::node::{Label, Record, RecordId, same_name};
use crate::records::Records;
use crate::view::{ArgumentView, EvidenceKind, Mode, ViewNode};

/// The current argument as a hold is placed in it: which ids exist, what
/// each node lists, and which nodes have which text.
#[derive(Debug, Clone, Default)]
pub struct Current {
    /// Every node id, in the view's order.
    ids: Vec<String>,
    /// What each node lists, under either list.
    lists: HashMap<String, Vec<String>>,
    /// The nodes of each kind and view hash. A node without a hash — a bind
    /// whose evidence has not been delivered — is in none.
    by_text: HashMap<(Mode, ViewHash), Vec<String>>,
}

impl Current {
    /// Reads the argument `view` projects, hashing every node that can be.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::LocalView`] when a hand-built view cannot be
    /// hashed.
    pub fn of(view: &ArgumentView, evidence: &EvidenceSet) -> Result<Self, EvalError> {
        let mut current = Self::default();
        for node in &view.nodes {
            current.ids.push(node.id.clone());
            let listed = node
                .children
                .iter()
                .cloned()
                .chain(node.defeaters.iter().map(|entry| entry.id.clone()))
                .collect();
            current.lists.insert(node.id.clone(), listed);
            if let Some(hash) = hash_of(view, node, evidence)? {
                current
                    .by_text
                    .entry((node.mode, hash))
                    .or_default()
                    .push(node.id.clone());
            }
        }
        Ok(current)
    }

    fn exists(&self, id: &str) -> bool {
        self.lists.contains_key(id)
    }
}

/// The current view hash of `node`. A bind whose evidence is not delivered,
/// or is not evaluated, is hashed with its reference.
fn hash_of(
    view: &ArgumentView,
    node: &ViewNode,
    evidence: &EvidenceSet,
) -> Result<Option<ViewHash>, EvalError> {
    let interface = if node.mode == Mode::Bind {
        let delivered = node
            .evidence
            .as_ref()
            .filter(|reference| reference.kind == EvidenceKind::Test)
            .and_then(|reference| evidence.get(&reference.target));
        delivered.map(|test| test.interface_hash)
    } else {
        None
    };
    Ok(Some(LocalView::of_node(view, node, interface)?.view_hash()))
}

/// Where one hold is in force in the current argument.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    /// The ids of the nodes the hold is in force on.
    pub in_force_on: BTreeSet<String>,
    /// The ids of the recorded nodes at which a branch of the climb was
    /// lost: each is gone, and the record names no lister of it.
    pub lost_at: Vec<String>,
}

impl Placement {
    /// Whether the hold fails the overall result: it is in force on no node
    /// at all, or a branch of the climb was lost — also when the hold is in
    /// force elsewhere.
    #[must_use]
    pub fn fails(&self) -> bool {
        self.in_force_on.is_empty() || !self.lost_at.is_empty()
    }
}

/// The nodes a hold record is *for*: the node it is addressed to, and every
/// node its `ancestors` name as listed and never as listing. A record inka
/// writes names its addressed node alone in this way — the ancestry of a
/// node is the edges above it — except a hold that covers a place another
/// hold does not reach, which records the ancestry of every node of its
/// text and so is for each of them ([`crate::recording::Operation::Cover`]).
#[must_use]
pub fn held_nodes(hold: &Record) -> BTreeSet<&str> {
    let listers: HashSet<&str> = hold
        .ancestors()
        .iter()
        .map(|[lister, _]| lister.as_str())
        .collect();
    let mut nodes: BTreeSet<&str> = hold
        .ancestors()
        .iter()
        .map(|[_, listed]| listed.as_str())
        .filter(|listed| !listers.contains(listed))
        .collect();
    nodes.insert(hold.target().id());
    nodes
}

/// Works out where `hold` is in force in `current`. The nodes are the
/// following, taken together.
///
/// 1. The *successors* of the held nodes ([`held_nodes`]): each of them
///    that exists, whatever its text has become, and every node whose kind
///    and hash are those of the held text.
/// 2. The nodes found by climbing the recorded `ancestors`. Starting at each
///    held node, for each node recorded as listing it: a lister that still
///    exists and lists none of the successors takes the hold, and the climb
///    ends there; one that still exists and lists a successor ends it with
///    nothing added; one that is gone is climbed from in the same way, with
///    the listers recorded for it.
///
/// A path is *lost* when it comes to a node that is gone and has no
/// recorded lister: the climb ran out without reaching a surviving node.
///
/// What is found at a node that is gone does not depend on the way the
/// climb came to it, so each is climbed from once, however many recorded
/// paths reach it: the work is in the number of recorded edges, not in the
/// number of paths, which doubles with every layer that has two listers.
///
/// The `ancestors` inka writes are those of an argument, which has no cycle.
/// A record that was edited by hand or merged may have one all the same,
/// and a hold must not lapse quietly because of it. Such a record is read in
/// favour of failure, by a rule that does not depend on the way the climb
/// takes: every node that is gone, is reached by the climb, and lies on a
/// cycle of the recorded edges among the nodes the climb climbs from — the
/// held node and those that are gone — is where a path is lost, whether or
/// not something else is recorded above it. A node that is recorded as
/// listing itself is on a cycle. What the climb reaches is not changed by a
/// cycle: a lister that still exists takes the hold or ends the climb as it
/// does anywhere.
///
/// Climbing path by path, never to a node the path has passed, loses a path
/// at a node only when every lister recorded for it is on the path to it,
/// and such a node lies on a cycle; so this rule fails a hold whenever that
/// one does, and where there is no cycle the two are the same. The cycles
/// are found in the same single pass, in time linear in the recorded edges.
#[must_use]
pub fn place(hold: &Record, current: &Current) -> Placement {
    Climb::new(hold, current).run().0
}

/// How many nodes [`place`] climbs from for `hold`: the held node, and each
/// recorded node that is gone and reached, once. For tests of the cost.
#[doc(hidden)]
#[must_use]
pub fn climbed(hold: &Record, current: &Current) -> usize {
    Climb::new(hold, current).run().1
}

/// The climb of one hold through its recorded `ancestors`.
struct Climb<'a> {
    current: &'a Current,
    /// The nodes the hold is for, where the climb starts.
    held: BTreeSet<&'a str>,
    successors: BTreeSet<&'a str>,
    /// The recorded listers of each recorded node, sorted, each once.
    listers: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Climb<'a> {
    fn new(hold: &'a Record, current: &'a Current) -> Self {
        let starts = held_nodes(hold);
        let mut successors: BTreeSet<&str> = current
            .by_text
            .get(&(hold.target().kind(), hold.view_hash()))
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        successors.extend(starts.iter().copied().filter(|id| current.exists(id)));
        let mut listers: HashMap<&str, Vec<&str>> = HashMap::new();
        for [lister, listed] in hold.ancestors() {
            listers
                .entry(listed.as_str())
                .or_default()
                .push(lister.as_str());
        }
        for of_one in listers.values_mut() {
            of_one.sort_unstable();
            of_one.dedup();
        }
        Self {
            current,
            held: starts,
            successors,
            listers,
        }
    }

    /// The placement, and how many nodes were climbed from.
    ///
    /// One depth-first pass without recursion over the nodes that are
    /// climbed from, which also finds the cycles among them: it is Tarjan's
    /// search for strongly connected components, and a node is on a cycle
    /// when its component has more than one node or it lists itself.
    fn run(&self) -> (Placement, usize) {
        let mut placement = Placement {
            in_force_on: self.successors.iter().map(|&id| id.to_owned()).collect(),
            lost_at: Vec::new(),
        };
        // The order each node was first climbed from, and for each the
        // earliest such node its climb comes back to.
        let mut entered: HashMap<&str, usize> = HashMap::new();
        let mut earliest: HashMap<&str, usize> = HashMap::new();
        // The nodes whose component is not complete yet, in the order they
        // were entered.
        let mut open: Vec<&str> = Vec::new();
        let mut is_open: HashSet<&str> = HashSet::new();
        let mut lists_itself: HashSet<&str> = HashSet::new();
        // Each frame is a node being climbed from and how many of its
        // listers have been taken. The climb starts at each held node in
        // turn; one already reached from another is not started again.
        let mut frames: Vec<(&str, usize)> = Vec::new();
        for &start in &self.held {
            if entered.contains_key(start) {
                continue;
            }
            let order = entered.len();
            entered.insert(start, order);
            earliest.insert(start, order);
            open.push(start);
            is_open.insert(start);
            frames.push((start, 0));
            while let Some(frame) = frames.last_mut() {
                let (from, taken) = *frame;
                let listers = self.listers.get(from).map_or(&[][..], Vec::as_slice);
                if taken == 0 && !self.held.contains(from) && listers.is_empty() {
                    // Nothing is recorded above this node: a path runs out
                    // here. For a held node itself that is no path at all.
                    placement.lost_at.push(from.to_owned());
                }
                if let Some(&lister) = listers.get(taken) {
                    frame.1 += 1;
                    if lister == from {
                        lists_itself.insert(from);
                    } else if let Some(&seen) = entered.get(lister) {
                        // Climbed from already. When its component is still
                        // open the climb has come back to it: a cycle.
                        if is_open.contains(lister) {
                            let low = earliest.get_mut(from).expect("entered");
                            *low = (*low).min(seen);
                        }
                    } else if self.current.exists(lister) {
                        let lists_a_successor = self.current.lists[lister]
                            .iter()
                            .any(|listed| self.successors.contains(listed.as_str()));
                        if !lists_a_successor {
                            placement.in_force_on.insert(lister.to_owned());
                        }
                    } else {
                        let order = entered.len();
                        entered.insert(lister, order);
                        earliest.insert(lister, order);
                        open.push(lister);
                        is_open.insert(lister);
                        frames.push((lister, 0));
                    }
                    continue;
                }
                // Every lister of `from` is taken.
                frames.pop();
                let low = earliest[from];
                if let Some(&(below, _)) = frames.last() {
                    let of_below = earliest.get_mut(below).expect("entered");
                    *of_below = (*of_below).min(low);
                }
                if low == entered[from] {
                    // `from` closes a component: itself and whatever was
                    // entered after it and is still open.
                    let start = open
                        .iter()
                        .rposition(|&node| node == from)
                        .expect("an open node");
                    let component = open.split_off(start);
                    let on_a_cycle = component.len() > 1 || lists_itself.contains(from);
                    for node in component {
                        is_open.remove(node);
                        if on_a_cycle && !self.held.contains(node) {
                            placement.lost_at.push(node.to_owned());
                        }
                    }
                }
            }
        }
        placement.lost_at.sort_unstable();
        placement.lost_at.dedup();
        (placement, entered.len())
    }
}

/// Which holds the releases that refer to them end, and which nodes a hold
/// stops, as the `release` and `hold` rules of a policy say
/// (`policy-language.md` → Holds).
///
/// This is the one place both are decided: the evaluation, the review, the
/// recording of a release or a reattachment, the registration of defeaters
/// and the signing again of holds all ask here. Without a policy, any one
/// release ends a hold, and every hold stops every node it is in force on.
pub struct HoldRuling<'a> {
    view: &'a ArgumentView,
    evidence: &'a EvidenceSet,
    current: Current,
    rules: Option<HoldRules<'a>>,
}

impl<'a> HoldRuling<'a> {
    /// The ruling on the holds of the argument of `view` under `policy`, in
    /// the phases `phases`; with no policy, the built-in one. `records` are
    /// the records of the project: the roles of the reviewers are read from
    /// the versions of the policy they make formal.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::LocalView`] when a hand-built view cannot be
    /// hashed, and an error of the phases when `phases` or a rule of the
    /// policy names a phase that is not declared.
    pub fn new(
        view: &'a ArgumentView,
        evidence: &'a EvidenceSet,
        phases: &PhasesSection,
        policy: Option<&'a Policy>,
        records: &Records,
    ) -> Result<Self, EvalError> {
        let order = match policy {
            Some(_) => PhaseOrder::new(phases)?,
            None => PhaseOrder::new(&PhasesSection::default())?,
        };
        let roles = Formality::of(policy, records).roles();
        Self::with_order(view, evidence, &order, policy, roles)
    }

    /// The ruling on the holds of `argument`, under its policy, `records`
    /// being the records of its project.
    ///
    /// # Errors
    ///
    /// As [`HoldRuling::new`].
    pub fn of(argument: &'a Argument, records: &Records) -> Result<Self, EvalError> {
        Self::new(
            &argument.view,
            &argument.evidence,
            &argument.manifest.phases,
            argument.policy.as_ref(),
            records,
        )
    }

    /// [`HoldRuling::new`] for phases already put in order and the roles
    /// the reviewers held, `held`, already read.
    pub(crate) fn with_order(
        view: &'a ArgumentView,
        evidence: &'a EvidenceSet,
        phases: &PhaseOrder,
        policy: Option<&'a Policy>,
        held: Arc<Roles>,
    ) -> Result<Self, EvalError> {
        let rules = policy
            .map(|policy| HoldRules::new(policy, phases.clone(), held))
            .transpose()?;
        Ok(Self {
            view,
            evidence,
            current: Current::of(view, evidence)?,
            rules,
        })
    }

    /// The argument the holds are placed in.
    pub(crate) fn view(&self) -> &'a ArgumentView {
        self.view
    }

    /// The evidence the argument is hashed with.
    pub(crate) fn evidence(&self) -> &'a EvidenceSet {
        self.evidence
    }

    /// The current argument as a hold is placed in it.
    #[must_use]
    pub fn current(&self) -> &Current {
        &self.current
    }

    /// Where `hold` is in force in the current argument ([`place`]).
    #[must_use]
    pub fn place(&self, hold: &Record) -> Placement {
        place(hold, &self.current)
    }

    /// Whether the releases of `records` that refer to `hold` end it.
    #[must_use]
    pub fn ended(&self, hold: &Record, records: &[Record]) -> bool {
        let releases: Vec<&Record> = records
            .iter()
            .filter(|record| record.label() == Label::Release && record.re() == Some(hold.id()))
            .collect();
        self.ends(hold, &releases)
    }

    /// Whether `releases`, releases that refer to `hold`, end it.
    #[must_use]
    pub fn ends(&self, hold: &Record, releases: &[&Record]) -> bool {
        self.unmet(hold, &self.place(hold), releases).is_none()
    }

    /// What keeps `hold`, placed at `placement`, in force after `releases`,
    /// the releases that refer to it: `None` when they end it, and
    /// otherwise the headings of the `release` rules on it they do not
    /// meet, in the order of the file — none when no release refers to it.
    ///
    /// No release, no end. With one or more, the hold ends when they meet
    /// every `release` rule on it; with none on it, any one ends it.
    fn unmet(
        &self,
        hold: &Record,
        placement: &Placement,
        releases: &[&Record],
    ) -> Option<Vec<String>> {
        if releases.is_empty() {
            return Some(Vec::new());
        }
        let rules = self.rules.as_ref()?;
        let nodes = self.nodes(placement);
        let unmet = rules.release(hold, &nodes, releases);
        (!unmet.is_empty()).then_some(unmet)
    }

    /// The releases of `releases`, which refer to `hold`, placed at
    /// `placement`, that the filters of a `release` rule on it leave out,
    /// each with every such rule. Without a policy, none.
    fn releases_left_out<'r>(
        &self,
        hold: &Record,
        placement: &Placement,
        releases: &[&'r Record],
    ) -> Vec<(&'r Record, Vec<LeftOut>)> {
        self.rules
            .as_ref()
            .map(|rules| rules.releases_left_out(hold, &self.nodes(placement), releases))
            .unwrap_or_default()
    }

    /// The `release` rules on `hold` that never count `release`, a release
    /// of it, each with why: its filters leave the release out, or no
    /// predicate of its requirement counts its reviewer. None when every
    /// rule on the hold counts it, as when there is none, or no policy.
    #[must_use]
    pub fn never_counting(&self, hold: &Record, release: &Record) -> Vec<NotCounted> {
        self.rules
            .as_ref()
            .map(|rules| rules.never_counting(hold, &self.nodes(&self.place(hold)), release))
            .unwrap_or_default()
    }

    /// The nodes of the view `placement` puts a hold on.
    fn nodes(&self, placement: &Placement) -> Vec<&'a ViewNode> {
        placement
            .in_force_on
            .iter()
            .filter_map(|id| self.view.node(id))
            .collect()
    }

    /// Whether `hold` stops `node`, a node it is in force on: it passes
    /// every `hold` rule on the node. With none, or no policy, it does.
    #[must_use]
    pub fn stops(&self, hold: &Record, node: &ViewNode) -> bool {
        self.left_out_by(hold, node).is_empty()
    }

    /// The `hold` rules on `node` that leave `hold` out, in the order of
    /// the file: none when it stops the node.
    #[must_use]
    pub fn left_out_by(&self, hold: &Record, node: &ViewNode) -> Vec<LeftOut> {
        self.rules
            .as_ref()
            .map(|rules| rules.left_out_by(hold, node))
            .unwrap_or_default()
    }

    /// [`HoldRuling::left_out_by`] for the node `id`; a node the view does
    /// not have leaves out no hold.
    fn left_out_by_id(&self, hold: &Record, id: &str) -> Vec<LeftOut> {
        self.view
            .node(id)
            .map(|node| self.left_out_by(hold, node))
            .unwrap_or_default()
    }
}

/// Whether two records are from the same approver.
///
/// The one place approvers are compared: the last judgement on a target, and
/// whose acceptance is counted, both ask here. Two unsigned records are, when
/// their approver names are the same name: equal, the case of letters apart
/// (see [`same_name`]). A signed record and an unsigned one never are,
/// whatever the names, so a name that is merely given cannot replace a
/// judgement of the account that holds it.
///
/// Two signed records are, when the reviewer name, the provider and the
/// account number in their verified certificates are all equal
/// ([`crate::identity::Signer::same_reviewer`]): a name that was freed and
/// taken by another account is another approver. They are compared as read
/// when the records were verified, which every record loaded from a store
/// has been; nothing is copied to compare them. A signed record that has not
/// been verified is of no approver another record is of, which errs toward
/// two approvers, so no judgement is replaced that should have stood.
#[must_use]
pub fn same_reviewer(one: &Record, other: &Record) -> bool {
    match (one.signature(), other.signature()) {
        (None, None) => same_name(one.reviewer(), other.reviewer()),
        (Some(_), None) | (None, Some(_)) => false,
        (Some(_), Some(_)) => match (one.signer(), other.signer()) {
            (Some(a), Some(b)) => a.same_reviewer(b),
            _ => false,
        },
    }
}

/// Who a review session is: the name it records under, and, when it signs
/// what it records, who signs.
///
/// A record is the session's own by the rule of [`same_reviewer`]: an
/// unsigned session owns the unsigned records under its name, and a signed
/// one the signed records whose certificate names the same reviewer, the
/// same provider and the same account. A signed record is never an unsigned
/// session's, nor an unsigned one a signed session's, whatever the names.
#[derive(Debug, Clone, Copy)]
pub struct Reviewing<'a> {
    name: &'a str,
    signer: Option<&'a Signer>,
}

impl<'a> Reviewing<'a> {
    /// A session that records unsigned under `name`.
    #[must_use]
    pub fn unsigned(name: &'a str) -> Self {
        Self { name, signer: None }
    }

    /// A session that signs what it records, as `signer`, under its
    /// reviewer name.
    #[must_use]
    pub fn signed(signer: &'a Signer) -> Self {
        Self {
            name: signer.reviewer(),
            signer: Some(signer),
        }
    }

    /// The name the session records under.
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// Whether `record` is the session's own.
    #[must_use]
    pub fn owns(&self, record: &Record) -> bool {
        self.is(
            record.reviewer(),
            record.signature().is_some(),
            record.signer(),
        )
    }

    /// Whether the record on a part of the policy `record` is the
    /// session's own, by the same rule as [`Reviewing::owns`].
    #[must_use]
    pub fn owns_part(&self, record: &crate::record::part::PartRecord) -> bool {
        self.is(
            record.reviewer(),
            record.signature().is_some(),
            record.signer(),
        )
    }

    /// Whether the approver `name`, signed or not, and when signed by
    /// `verified` as its certificate was verified, is this session. A signed record that has not
    /// been verified is no session's.
    fn is(&self, name: &str, signed: bool, verified: Option<&Signer>) -> bool {
        match self.signer {
            None => !signed && same_name(name, self.name),
            Some(own) => signed && verified.is_some_and(|other| other.same_reviewer(own)),
        }
    }
}

/// Who gave an acceptance that counts, as a session is told apart by
/// ([`Reviewing`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Acceptor {
    name: String,
    signed: bool,
    signer: Option<Signer>,
}

impl Acceptor {
    /// Whether the session `reviewer` gave this acceptance.
    pub(crate) fn is(&self, reviewer: Reviewing<'_>) -> bool {
        reviewer.is(&self.name, self.signed, self.signer.as_ref())
    }
}

/// Whether the session `reviewer` has abstained on the hold `hold`: said
/// that it does not judge whether the hold should be released. The review
/// does not ask it about that hold again.
#[must_use]
pub fn abstained_on(records: &[Record], hold: RecordId, reviewer: Reviewing<'_>) -> bool {
    records.iter().any(|record| {
        record.label() == Label::Abstain && record.re() == Some(hold) && reviewer.owns(record)
    })
}

/// Whether the session `reviewer` has released the hold `hold`. A release
/// the `release` rules on the hold do not let end it leaves it in force,
/// and the review does not ask the reviewer about it again.
#[must_use]
pub fn released_by(records: &[Record], hold: RecordId, reviewer: Reviewing<'_>) -> bool {
    records.iter().any(|record| {
        record.label() == Label::Release && record.re() == Some(hold) && reviewer.owns(record)
    })
}

/// The judgement the session `reviewer` has on the text of
/// `kind` that hashes to `hash`, on a node that is on `side`: the last one
/// it recorded on that text, in the order of `records`.
///
/// An acceptance is one for a side — an accept on the pro side, a resolved on
/// the con side — and the last judgement is none when it is an acceptance for
/// the other side: the node has changed side under the same text, and that
/// acceptance does not count for it ([`Counting::standing`]). A dismissal is for
/// the con side in the same way. An earlier judgement is not brought back
/// in its place: the later record superseded it. A hold or an abstain is a
/// judgement on either side.
#[must_use]
pub fn own_judgement<'r>(
    records: &'r [Record],
    kind: Mode,
    hash: ViewHash,
    side: Option<Side>,
    reviewer: Reviewing<'_>,
) -> Option<&'r Record> {
    let last = records.iter().rev().find(|record| {
        is_judgement(record)
            && reviewer.owns(record)
            && record.target().kind() == kind
            && record.view_hash() == hash
    })?;
    let fits = match last.label() {
        Label::Accept | Label::Resolved => Some(last.label()) == side.map(Label::acceptance_on),
        Label::Dismiss => side == Some(Side::Con),
        Label::Hold | Label::Abstain | Label::Release => true,
    };
    fits.then_some(last)
}

/// The last acceptance — an accept or a resolved — the session `reviewer`
/// has recorded on the node `id` of `kind` when its text was not
/// the one that hashes to `hash`: what they agreed to before it changed.
#[must_use]
pub fn accepted_before<'r>(
    records: &'r [Record],
    kind: Mode,
    id: &str,
    hash: ViewHash,
    reviewer: Reviewing<'_>,
) -> Option<&'r Record> {
    records.iter().rev().find(|record| {
        matches!(record.label(), Label::Accept | Label::Resolved)
            && reviewer.owns(record)
            && record.target().kind() == kind
            && record.target().id() == id
            && record.view_hash() != hash
    })
}

/// Whether a record is a judgement on a node: an accept, a resolved, a hold,
/// or an abstain that refers to no hold.
fn is_judgement(record: &Record) -> bool {
    match record.label() {
        Label::Accept | Label::Resolved | Label::Hold | Label::Dismiss => true,
        Label::Abstain => record.re().is_none(),
        Label::Release => false,
    }
}

/// A hold that the releases that refer to it do not end, placed in the
/// current argument.
struct InForce<'a> {
    record: &'a Record,
    placement: Placement,
    /// The `release` rules on it that the releases that refer to it do not
    /// meet: none when no release does.
    unmet: Vec<String>,
    /// The nodes it is in force on and stops nothing on, each with the
    /// `hold` rules that leave it out there, in the order of `in_force_on`.
    left_out: Vec<(String, Vec<LeftOut>)>,
    /// The releases that refer to it and that the filters of a `release`
    /// rule on it leave out, each with every such rule, in record order.
    releases_left_out: Vec<(&'a Record, Vec<LeftOut>)>,
}

/// The counting rule over one argument and one set of records.
pub(crate) struct Counting<'a> {
    records: &'a [Record],
    phases: &'a PhaseOrder,
    /// The ids of the view, in its order, for a stable report.
    order: Vec<String>,
    /// Every hold the releases that refer to it do not end, in record
    /// order.
    holds: Vec<InForce<'a>>,
    /// The holds that stop each node, as indices into `holds`: those in
    /// force on it that pass its `hold` rules.
    on: HashMap<String, Vec<usize>>,
    /// The binds of a project whose evidence is not imported:
    /// hashed with their reference, they take no accept and no resolved,
    /// and only a dismissal agrees to one of them, on the con side.
    without_evidence: HashSet<String>,
    /// The rules of the policy that ask for acceptances of nodes, when the
    /// project has a policy; `None` asks for one acceptance from anyone.
    rules: Option<NodeRules<'a>>,
}

impl<'a> Counting<'a> {
    /// Places every hold of `records` that is not ended in the argument of
    /// `view`, and reads the rules of `policy` that ask for acceptances and
    /// that say which holds end and stop, the reviewers holding the roles
    /// `held` gives them.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError::LocalView`] when a hand-built view cannot be
    /// hashed, and [`EvalError::UnknownPolicyPhase`] when a rule of the
    /// policy names a phase that is not declared.
    pub(crate) fn new(
        view: &ArgumentView,
        records: &'a [Record],
        evidence: &EvidenceSet,
        phases: &'a PhaseOrder,
        policy: Option<&'a Policy>,
        held: &Arc<Roles>,
    ) -> Result<Self, EvalError> {
        let rules = policy
            .map(|policy| NodeRules::new(policy, phases, Arc::clone(held)))
            .transpose()?;
        let ruling = HoldRuling::with_order(view, evidence, phases, policy, Arc::clone(held))?;
        let mut releases: HashMap<RecordId, Vec<&Record>> = HashMap::new();
        for record in records
            .iter()
            .filter(|record| record.label() == Label::Release)
        {
            if let Some(hold) = record.re() {
                releases.entry(hold).or_default().push(record);
            }
        }
        // A hold stays in force until the releases that refer to it end it.
        let holds: Vec<InForce<'a>> = records
            .iter()
            .filter(|record| record.label() == Label::Hold)
            .filter_map(|record| {
                let placement = ruling.place(record);
                let of_it = releases.get(&record.id()).map_or(&[][..], Vec::as_slice);
                let unmet = ruling.unmet(record, &placement, of_it)?;
                let left_out = placement
                    .in_force_on
                    .iter()
                    .map(|id| (id.clone(), ruling.left_out_by_id(record, id)))
                    .filter(|(_, rules)| !rules.is_empty())
                    .collect();
                let releases_left_out = ruling.releases_left_out(record, &placement, of_it);
                Some(InForce {
                    record,
                    placement,
                    unmet,
                    left_out,
                    releases_left_out,
                })
            })
            .collect();
        // It stops each node it is in force on whose `hold` rules it passes.
        let mut on: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, hold) in holds.iter().enumerate() {
            for id in &hold.placement.in_force_on {
                if !hold.left_out.iter().any(|(node, _)| node == id) {
                    on.entry(id.clone()).or_default().push(index);
                }
            }
        }
        Ok(Self {
            records,
            phases,
            order: ruling.current.ids.clone(),
            holds,
            on,
            without_evidence: view
                .nodes
                .iter()
                .filter(|node| crate::review::without_evidence(node, evidence).is_some())
                .map(|node| node.id.clone())
                .collect(),
            rules,
        })
    }

    /// The holds that stop `node`, in record order.
    fn holds_on(&self, node: &ViewNode) -> impl Iterator<Item = &Record> {
        self.stopping(node).map(|hold| hold.record)
    }

    /// The holds that stop `node`, in record order, with what keeps each
    /// in force.
    fn stopping(&self, node: &ViewNode) -> impl Iterator<Item = &InForce<'a>> {
        self.on
            .get(&node.id)
            .into_iter()
            .flatten()
            .map(|&index| &self.holds[index])
    }

    /// Each approver's last judgement on the target `node` is at `hash`: of
    /// the judgements whose kind and hash are the node's, the last in the
    /// file for each approver.
    fn last_judgements(&self, node: &ViewNode, hash: ViewHash) -> Vec<&'a Record> {
        let mut last: Vec<&Record> = Vec::new();
        let on_target = self.records.iter().filter(|record| {
            is_judgement(record)
                && record.target().kind() == node.mode
                && record.view_hash() == hash
        });
        for record in on_target {
            match last
                .iter_mut()
                .find(|earlier| same_reviewer(earlier, record))
            {
                Some(earlier) => *earlier = record,
                None => last.push(record),
            }
        }
        last
    }
}

/// Who gave each of `acceptances`, as a session is told apart.
fn acceptors(acceptances: &[&Record]) -> Vec<Acceptor> {
    acceptances
        .iter()
        .map(|record| Acceptor {
            name: record.reviewer().to_owned(),
            signed: record.signature().is_some(),
            signer: record.signer().cloned(),
        })
        .collect()
}

/// `record`, left out on the node `node` or of the hold `hold` by `rules`.
fn left_out_record(
    record: &Record,
    node: Option<&str>,
    hold: Option<&str>,
    rules: Vec<LeftOut>,
) -> LeftOutRecord {
    LeftOutRecord {
        id: record.id().to_string(),
        label: record.label(),
        by: Judge::of(record),
        target: record.target().to_string(),
        node: node.map(str::to_owned),
        hold: hold.map(str::to_owned),
        rules,
        until: None,
    }
}

fn on_hold(hold: &InForce<'_>) -> BlameReason {
    BlameReason::OnHold {
        by: Judge::of(hold.record),
        comment: hold
            .record
            .comment()
            .expect("a hold record carries a comment")
            .to_owned(),
        target: hold.record.target().to_string(),
        unmet: hold.unmet.clone(),
    }
}

impl<'a> Counting<'a> {
    /// How `node` stands, its current view hash being `hash`.
    pub(crate) fn standing(&self, node: &ViewNode, hash: ViewHash) -> Result<Standing, EvalError> {
        // A hold makes the judgement on its node fail, whatever else is
        // recorded on it: no acceptance lifts it.
        let holds: Vec<&InForce<'_>> = self.stopping(node).collect();
        if !holds.is_empty() {
            return Ok(Standing::Stopped {
                by: judges_of(holds.iter().map(|hold| hold.record)),
                reasons: holds.into_iter().map(on_hold).collect(),
                expired: expired_deadline(node, self.phases)?,
            });
        }
        if let Some(until) = expired_deadline(node, self.phases)? {
            return Ok(Standing::Expired { until });
        }

        let acceptances = self.acceptances(node, hash);
        if !acceptances.is_empty() {
            let approvers = judges_of(acceptances.iter().copied());
            // Under a policy the acceptances must meet every rule that
            // applies to the node; with none applying, one is enough.
            let verdict = self
                .rules
                .as_ref()
                .map(|rules| rules.judge(node, &acceptances))
                .filter(|verdict| verdict.applies);
            let Some(verdict) = verdict else {
                return Ok(Standing::Satisfied {
                    approvers,
                    acceptors: acceptors(&acceptances),
                });
            };
            return Ok(if verdict.unmet.is_empty() {
                Standing::Satisfied {
                    approvers,
                    acceptors: acceptors(&verdict.kept),
                }
            } else {
                Standing::Unmet {
                    approvers,
                    acceptors: acceptors(&verdict.kept),
                    rules: verdict.unmet,
                }
            });
        }

        // What was accepted under this node's name before its text changed:
        // nothing that counts, and worth saying when asking for an acceptance.
        let earlier = self.records.iter().filter(|record| {
            matches!(record.label(), Label::Accept | Label::Resolved)
                && record.target().kind() == node.mode
                && record.target().id() == node.id
                && record.view_hash() != hash
        });
        let approvers = judges_of(earlier);
        Ok(if approvers.is_empty() {
            Standing::Missing
        } else {
            Standing::Stale { approvers }
        })
    }

    /// The acceptances of `node`, its current view hash being `hash`: the
    /// last judgements on it whose label is an acceptance on its side, and
    /// that are not past their own `until`.
    fn acceptances(&self, node: &ViewNode, hash: ViewHash) -> Vec<&'a Record> {
        self.fitting(node, hash)
            .into_iter()
            .filter(|record| self.past_until(record).is_none())
            .collect()
    }

    /// Why the own `until` of the acceptance `record` leaves it out, or
    /// `None` when it has none or is not past it. The reservation is its
    /// reviewer's: past the phase it names the acceptance no longer counts,
    /// as none counts for a node past the `until:` of the node. It stays
    /// the reviewer's last judgement all the same, so an earlier acceptance
    /// of theirs does not count in its place: going on takes a new record.
    fn past_until(&self, record: &Record) -> Option<PastUntil> {
        self.phases.past_own_until(record.until()?)
    }

    /// The acceptances of `node` that are past their own `until`, each
    /// with why: they are found whatever else stands on the node, and in a
    /// project without a policy too.
    fn acceptances_past_until(&self, node: &ViewNode, hash: ViewHash) -> Vec<LeftOutRecord> {
        self.fitting(node, hash)
            .into_iter()
            .filter_map(|record| {
                let until = self.past_until(record)?;
                let mut left_out = left_out_record(record, Some(&node.id), None, Vec::new());
                left_out.until = Some(until);
                Some(left_out)
            })
            .collect()
    }

    /// The last judgements on `node`, its current view hash being `hash`,
    /// whose label is an acceptance on its side.
    fn fitting(&self, node: &ViewNode, hash: ViewHash) -> Vec<&'a Record> {
        // The label that is an acceptance on this node's side. A node no
        // objective reaches is on neither, and nothing accepts it. A bind
        // whose evidence is not imported takes none: only a dismissal, on
        // the con side, counts for it, as a resolved does for any other
        // counterclaim. Its text is another once the evidence is. A record
        // the front ends would have refused — one written by hand or by
        // another tool — counts for nothing either way.
        let fitting = if self.without_evidence.contains(&node.id) {
            (node.side == Some(Side::Con)).then_some(Label::Dismiss)
        } else {
            node.side.map(Label::acceptance_on)
        };
        self.last_judgements(node, hash)
            .into_iter()
            .filter(|record| Some(record.label()) == fitting)
            .collect()
    }

    /// The acceptances of `node`, its current view hash being `hash`, that
    /// are left out of what counts: those past their own `until`, and then
    /// those the filters of a rule that applies to it leave out, each with
    /// every such rule. They are found whatever else stands on the node — a
    /// hold in force, a deadline passed — since what leaves a record out
    /// does not hang on those. Without a policy, only those their own
    /// `until` leaves out.
    pub(crate) fn acceptances_left_out(
        &self,
        node: &ViewNode,
        hash: ViewHash,
    ) -> Vec<LeftOutRecord> {
        let mut left_out = self.acceptances_past_until(node, hash);
        let Some(rules) = &self.rules else {
            return left_out;
        };
        let acceptances = self.acceptances(node, hash);
        if acceptances.is_empty() {
            return left_out;
        }
        left_out.extend(
            rules
                .judge(node, &acceptances)
                .left_out
                .into_iter()
                .map(|(record, rules)| left_out_record(record, Some(&node.id), None, rules)),
        );
        left_out
    }

    /// The holds on `node` that the `hold` rules there leave out, in record
    /// order.
    pub(crate) fn holds_left_out(&self, node: &ViewNode) -> Vec<LeftOutRecord> {
        self.holds
            .iter()
            .filter_map(|hold| {
                let (_, rules) = hold.left_out.iter().find(|(id, _)| *id == node.id)?;
                Some(left_out_record(
                    hold.record,
                    Some(&node.id),
                    None,
                    rules.clone(),
                ))
            })
            .collect()
    }

    /// The releases of the holds in force that the filters of a `release`
    /// rule on their hold leave out, in the record order of the holds and
    /// then of the releases.
    pub(crate) fn releases_left_out(&self) -> Vec<LeftOutRecord> {
        self.holds
            .iter()
            .flat_map(|hold| {
                let id = hold.record.id().to_string();
                hold.releases_left_out
                    .iter()
                    .map(move |(record, rules)| {
                        left_out_record(record, None, Some(&id), rules.clone())
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// What stops `node` whatever its hash is, for a node that has none: a
    /// bind without its evidence cannot be hashed, and can still be on hold.
    pub(crate) fn without_hash(&self, node: &ViewNode) -> Vec<BlameReason> {
        self.stopping(node).map(on_hold).collect()
    }

    /// Who holds `node`, as judges are listed ([`judges_of`]), whether or
    /// not it has a hash. Empty when nobody does.
    pub(crate) fn held_by(&self, node: &ViewNode) -> Vec<Judge> {
        judges_of(self.holds_on(node))
    }

    /// Whether a hold stops `node` that `reviewer` has yet to deal with: one
    /// they have neither released nor abstained on. A hold that is ended is
    /// in force nowhere; one whose releases do not meet its `release` rules
    /// waits for others than a reviewer who released it.
    pub(crate) fn holds_to_deal_with(&self, node: &ViewNode, reviewer: Reviewing<'_>) -> bool {
        self.holds_on(node).any(|hold| {
            !abstained_on(self.records, hold.id(), reviewer)
                && !released_by(self.records, hold.id(), reviewer)
        })
    }

    /// Every hold that is not ended, with where it is in force.
    pub(crate) fn holds(&self) -> Vec<HoldStanding> {
        self.holds
            .iter()
            .map(|hold| HoldStanding {
                id: hold.record.id().to_string(),
                target: hold.record.target().to_string(),
                view_hash: hold.record.view_hash(),
                by: Judge::of(hold.record),
                comment: hold.record.comment().unwrap_or_default().to_owned(),
                tags: hold.record.tags().to_vec(),
                in_force_on: self
                    .order
                    .iter()
                    .filter(|id| hold.placement.in_force_on.contains(*id))
                    .cloned()
                    .collect(),
                lost_at: hold.placement.lost_at.clone(),
                fails: hold.placement.fails(),
                left_out_on: self
                    .order
                    .iter()
                    .filter_map(|id| {
                        let (_, rules) = hold.left_out.iter().find(|(node, _)| node == id)?;
                        Some(LeftOutOn {
                            node: id.clone(),
                            rules: rules.iter().map(|left| left.rule.clone()).collect(),
                        })
                    })
                    .collect(),
                unmet: hold.unmet.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::graph::Side;
    use crate::record::Target;
    use crate::record::node::{Frontend, NodeFields};

    const HELD_HASH: &str =
        "sha256:59481b66866b8ca5f21be852caa2f692a757841d5f58221fa189b2e12a6b42a5";

    /// A hold on the fiat `n0` with `ancestors` recorded above it.
    fn hold(ancestors: Vec<[String; 2]>) -> Record {
        Record::new(NodeFields {
            target: Target::new(Mode::Fiat, "n0").expect("a valid target"),
            view_hash: HELD_HASH.parse().expect("a valid digest"),
            side: Side::Pro,
            label: Label::Hold,
            comment: Some("not shown".to_owned()),
            re: None,
            ancestors,
            tags: Vec::new(),
            reviewer: "bob".to_owned(),
            timestamp: "2026-12-07T08:30:00Z".parse().expect("a valid timestamp"),
            phase: Some("M1".to_owned()),
            until: None,
            policy_hash: None,
            frontend: Frontend::Review,
            signature: None,
        })
        .expect("a valid record")
    }

    /// The climb as it was first written: path by path, each path carrying
    /// the nodes it has passed. Its cost grows with the number of paths; it
    /// is kept here as what [`place`] must agree with.
    fn place_path_by_path(hold: &Record, current: &Current) -> Placement {
        let starts = held_nodes(hold);
        let mut successors: BTreeSet<&str> = current
            .by_text
            .get(&(hold.target().kind(), hold.view_hash()))
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        successors.extend(starts.iter().copied().filter(|id| current.exists(id)));
        let mut placement = Placement {
            in_force_on: successors.iter().map(|&id| id.to_owned()).collect(),
            lost_at: Vec::new(),
        };
        let mut pending: Vec<(&str, Vec<&str>)> =
            starts.iter().map(|&start| (start, vec![start])).collect();
        while let Some((from, passed)) = pending.pop() {
            let mut listers: Vec<&str> = hold
                .ancestors()
                .iter()
                .filter(|[_, listed]| listed == from)
                .map(|[lister, _]| lister.as_str())
                .filter(|lister| !passed.contains(lister))
                .collect();
            listers.sort_unstable();
            listers.dedup();
            if listers.is_empty() {
                if !starts.contains(from) {
                    placement.lost_at.push(from.to_owned());
                }
                continue;
            }
            for lister in listers {
                if current.exists(lister) {
                    let lists_a_successor = current.lists[lister]
                        .iter()
                        .any(|listed| successors.contains(listed.as_str()));
                    if !lists_a_successor {
                        placement.in_force_on.insert(lister.to_owned());
                    }
                } else {
                    let mut passed = passed.clone();
                    passed.push(lister);
                    pending.push((lister, passed));
                }
            }
        }
        placement.lost_at.sort_unstable();
        placement.lost_at.dedup();
        placement
    }

    /// A sequence of numbers that is the same on every run.
    struct Sequence(u64);

    impl Sequence {
        fn next(&mut self) -> u64 {
            // The constants of Knuth's MMIX generator.
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn one_in(&mut self, n: u64) -> bool {
            self.next().is_multiple_of(n)
        }
    }

    /// The argument now, drawn from `sequence`: each of `nodes` recorded
    /// nodes is there or gone; those there list some of the others, and
    /// some have the held text.
    fn drawn(sequence: &mut Sequence, nodes: usize, hold: &Record) -> Current {
        let id = |index: usize| format!("n{index}");
        let mut current = Current::default();
        for index in 0..nodes {
            if sequence.one_in(2) {
                continue;
            }
            let listed = (0..nodes)
                .filter(|&other| other != index && sequence.one_in(4))
                .map(id)
                .collect();
            current.ids.push(id(index));
            current.lists.insert(id(index), listed);
            if sequence.one_in(5) {
                current
                    .by_text
                    .entry((Mode::Fiat, hold.view_hash()))
                    .or_default()
                    .push(id(index));
            }
        }
        current
    }

    #[test]
    fn the_climb_agrees_with_climbing_path_by_path_on_every_history_without_a_cycle() {
        let mut sequence = Sequence(412);
        let mut with_a_lost_path = 0;
        let mut with_a_climbed_lister = 0;
        for case in 0..4000 {
            // Arrange: up to nine recorded nodes, `n0` held. A node is only
            // recorded as listing nodes of a lower number, so there is no
            // cycle; shared listers and several paths are common.
            let nodes = 2 + usize::try_from(sequence.next() % 8).expect("small");
            let id = |index: usize| format!("n{index}");
            let mut ancestors = Vec::new();
            for lister in 1..nodes {
                for listed in 0..lister {
                    if sequence.one_in(3) {
                        ancestors.push([id(lister), id(listed)]);
                    }
                }
            }
            let hold = hold(ancestors);
            let current = drawn(&mut sequence, nodes, &hold);

            // Act
            let expected = place_path_by_path(&hold, &current);
            let (found, climbed) = Climb::new(&hold, &current).run();

            // Assert
            assert_eq!(found, expected, "case {case}: {:?}", hold.ancestors());
            assert!(climbed <= nodes, "case {case}: each node at most once");
            with_a_lost_path += usize::from(!found.lost_at.is_empty());
            with_a_climbed_lister += usize::from(climbed > 1);
        }
        // The cases are not all of one kind.
        assert!(with_a_lost_path > 400, "{with_a_lost_path}");
        assert!(with_a_climbed_lister > 400, "{with_a_climbed_lister}");
    }

    #[test]
    fn on_a_history_with_a_cycle_the_climb_fails_a_hold_whenever_path_by_path_does() {
        let mut sequence = Sequence(509);
        let mut stricter = 0;
        let mut failing = 0;
        let mut the_same = 0;
        for case in 0..6000 {
            // Arrange: up to seven recorded nodes, any of which may be
            // recorded as listing any other, or itself: cycles are common,
            // entered by one way or by several.
            let nodes = 2 + usize::try_from(sequence.next() % 6).expect("small");
            let id = |index: usize| format!("n{index}");
            let mut ancestors = Vec::new();
            for lister in 0..nodes {
                for listed in 0..nodes {
                    if sequence.one_in(if lister == listed { 12 } else { 4 }) {
                        ancestors.push([id(lister), id(listed)]);
                    }
                }
            }
            let hold = hold(ancestors);
            let current = drawn(&mut sequence, nodes, &hold);

            // Act
            let expected = place_path_by_path(&hold, &current);
            let (found, climbed) = Climb::new(&hold, &current).run();

            // Assert: the hold is in force on the same nodes; every place
            // the path-by-path rule loses a path is one this rule does; and
            // so the hold fails whenever it failed.
            let shown = format!("case {case}: {:?}", hold.ancestors());
            assert_eq!(found.in_force_on, expected.in_force_on, "{shown}");
            for lost in &expected.lost_at {
                assert!(found.lost_at.contains(lost), "{shown}: `{lost}`");
            }
            assert!(!expected.fails() || found.fails(), "{shown}");
            assert!(climbed <= nodes, "{shown}: each node at most once");
            // The same every time, and in order.
            assert_eq!(Climb::new(&hold, &current).run().0, found, "{shown}");
            assert!(found.lost_at.is_sorted(), "{shown}");
            stricter += usize::from(found.lost_at.len() > expected.lost_at.len());
            failing += usize::from(expected.fails());
            the_same += usize::from(found == expected);
        }
        // The cases are not all of one kind.
        assert!(stricter > 300, "{stricter}");
        assert!(failing > 1000, "{failing}");
        assert!(the_same > 1000, "{the_same}");
    }
}

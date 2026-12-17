//! How a reviewer narrows the review queue and chooses its order.
//!
//! The queue a review derives ([`crate::review::derive_queue`]) is one: every
//! target, from the leaves up. A reviewer who is responsible for one file,
//! who wants only the stale targets, or who reads an argument from the
//! objective down, chooses a [`QueueChoice`]: filters by review state, tag
//! and namespace, and an order. This module defines each filter and each
//! order, once; the command line and the Web UI pass the choice and read the
//! result, and neither filters nor orders on its own.
//!
//! A choice narrows what is listed and walked. It changes nothing that is
//! counted: the verdict, the count of established nodes and the exit code
//! are those of the whole argument, and a front end says that a filter is
//! active while one is ([`QueueChoice::filters`]).
//!
//! Filters of one kind are joined by "or", and filters of different kinds by
//! "and" — except tags, which are joined by "and" as `--tag` has always
//! joined them: a node must carry every tag named.

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use crate::review::{QueueState, ReviewQueue, leaves_first};
use crate::view::{ArgumentView, ViewNode};

/// The review states a target can be listed under, as the sections of
/// `inka review --list` name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StateFilter {
    NotAccepted,
    ChangedSinceAccepted,
    AcceptedByOthers,
    OnHold,
    Blocked,
}

impl StateFilter {
    /// Every state, in the order the sections are listed.
    pub const ALL: [StateFilter; 5] = [
        StateFilter::NotAccepted,
        StateFilter::ChangedSinceAccepted,
        StateFilter::AcceptedByOthers,
        StateFilter::OnHold,
        StateFilter::Blocked,
    ];

    /// The state a queued target is listed under.
    #[must_use]
    pub const fn of(state: &QueueState) -> Self {
        match state {
            QueueState::NotAccepted => StateFilter::NotAccepted,
            QueueState::ChangedSinceAccepted { .. } => StateFilter::ChangedSinceAccepted,
            QueueState::AcceptedByOthers { .. } => StateFilter::AcceptedByOthers,
            QueueState::OnHold { .. } => StateFilter::OnHold,
        }
    }

    /// The name a choice spells the state with, on the command line and in
    /// a request: `not-accepted`, `changed`, `accepted-by-others`, `on-hold`,
    /// `blocked`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            StateFilter::NotAccepted => "not-accepted",
            StateFilter::ChangedSinceAccepted => "changed",
            StateFilter::AcceptedByOthers => "accepted-by-others",
            StateFilter::OnHold => "on-hold",
            StateFilter::Blocked => "blocked",
        }
    }
}

impl fmt::Display for StateFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for StateFilter {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        StateFilter::ALL
            .into_iter()
            .find(|state| state.name() == name)
            .ok_or_else(|| {
                let names: Vec<&str> = StateFilter::ALL.iter().map(|state| state.name()).collect();
                format!(
                    "no review state is named `{name}`: one of {}",
                    names.join(", ")
                )
            })
    }
}

/// The orders the queue can be listed and walked in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum QueueOrder {
    /// From the leaves up, one subtree at a time: the order of
    /// [`crate::review::derive_queue`], and the default.
    #[default]
    LeavesUp,
    /// From the roots down: every node comes before everything below it.
    /// The leaves-up order read backwards.
    RootsDown,
    /// The targets of one argument file together, the files in the order of
    /// their paths, and within a file in the order it declares its blocks.
    ByFile,
    /// By id.
    ById,
}

impl QueueOrder {
    /// Every order, the default first.
    pub const ALL: [QueueOrder; 4] = [
        QueueOrder::LeavesUp,
        QueueOrder::RootsDown,
        QueueOrder::ByFile,
        QueueOrder::ById,
    ];

    /// The name a choice spells the order with: `leaves-up`, `roots-down`,
    /// `file`, `id`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            QueueOrder::LeavesUp => "leaves-up",
            QueueOrder::RootsDown => "roots-down",
            QueueOrder::ByFile => "file",
            QueueOrder::ById => "id",
        }
    }
}

impl fmt::Display for QueueOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for QueueOrder {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        QueueOrder::ALL
            .into_iter()
            .find(|order| order.name() == name)
            .ok_or_else(|| {
                let names: Vec<&str> = QueueOrder::ALL.iter().map(|order| order.name()).collect();
                format!("no order is named `{name}`: one of {}", names.join(", "))
            })
    }
}

/// What a reviewer chose: the filters, and the order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueueChoice {
    /// The states a target must be listed under, any of them; none admits
    /// every state.
    pub states: Vec<StateFilter>,
    /// The tags a node must carry, every one of them, without a leading `#`;
    /// none admits every node.
    pub tags: Vec<String>,
    /// The namespaces a node must be in, any of them, each with every
    /// namespace under it; `""` is the root, and admits only the nodes at the
    /// root. None admits every node.
    pub namespaces: Vec<String>,
    pub order: QueueOrder,
}

impl QueueChoice {
    /// A choice with the given filters and order: tags lose a leading `#`,
    /// and a namespace loses the `::` it may be written with at either end,
    /// so that `::` names the root.
    #[must_use]
    pub fn new(
        states: Vec<StateFilter>,
        tags: &[String],
        namespaces: &[String],
        order: QueueOrder,
    ) -> Self {
        Self {
            states,
            tags: tags
                .iter()
                .map(|tag| tag.strip_prefix('#').unwrap_or(tag).to_owned())
                .collect(),
            namespaces: namespaces
                .iter()
                .map(|namespace| namespace.trim_matches(':').to_owned())
                .collect(),
            order,
        }
    }

    /// Whether any filter is active: a front end says so, and the size of
    /// the whole queue, while one is. The order alone is not a filter.
    #[must_use]
    pub fn filters(&self) -> bool {
        !(self.states.is_empty() && self.tags.is_empty() && self.namespaces.is_empty())
    }

    /// Whether `node` passes the filters by tag and by namespace. These are
    /// the filters that also narrow a list of every node.
    #[must_use]
    pub fn admits_node(&self, node: &ViewNode) -> bool {
        self.carries(&node.tags) && self.in_namespaces(&node.namespace)
    }

    /// Whether `tags` carry every tag of the choice.
    #[must_use]
    pub fn carries(&self, tags: &[String]) -> bool {
        self.tags
            .iter()
            .all(|wanted| tags.iter().any(|tag| tag == wanted))
    }

    /// Whether `namespace` is one of the chosen namespaces, or under one.
    #[must_use]
    pub fn in_namespaces(&self, namespace: &str) -> bool {
        self.namespaces.is_empty()
            || self.namespaces.iter().any(|wanted| {
                if wanted.is_empty() {
                    namespace.is_empty()
                } else {
                    namespace == wanted
                        || namespace
                            .strip_prefix(wanted.as_str())
                            .is_some_and(|rest| rest.starts_with("::"))
                }
            })
    }

    /// Whether a target listed under `state` passes the filter by state.
    #[must_use]
    pub fn in_states(&self, state: StateFilter) -> bool {
        self.states.is_empty() || self.states.contains(&state)
    }

    /// Whether a hold is listed: one recorded on a node that carried `tags`
    /// (the tags a hold keeps from when it was placed), and, while a filter
    /// by state or by namespace is active, only one that is in force on a
    /// node. A hold whose node is gone has neither a state nor a namespace,
    /// so those filters do not list it.
    #[must_use]
    pub fn admits_hold(&self, tags: &[String], without_target: bool) -> bool {
        self.carries(tags)
            && !(without_target && !(self.states.is_empty() && self.namespaces.is_empty()))
    }

    /// `queue` narrowed and ordered: the targets and the blocked nodes that
    /// pass every filter, each list in the chosen order. With no filter and
    /// the default order it is `queue` as it is.
    #[must_use]
    pub fn arrange(&self, view: &ArgumentView, queue: &ReviewQueue) -> ReviewQueue {
        let node = |id: &str| view.node(id);
        let mut arranged = queue.clone();
        arranged.items.retain(|item| {
            self.in_states(StateFilter::of(&item.state))
                && node(&item.id).is_some_and(|node| self.admits_node(node))
        });
        arranged.blocked.retain(|item| {
            self.in_states(StateFilter::Blocked)
                && node(&item.id).is_some_and(|node| self.admits_node(node))
        });
        let rank = self.ranks(view);
        let at = |id: &str| rank.get(id).copied().unwrap_or(usize::MAX);
        arranged.items.sort_by_key(|item| at(&item.id));
        arranged.blocked.sort_by_key(|item| at(&item.id));
        arranged
    }

    /// The nodes of `ids` that pass the filters by tag and by namespace, in
    /// the chosen order: the targets a walk of every node visits
    /// (`inka review --all`), which have no single queue state to filter by.
    #[must_use]
    pub fn arrange_ids(&self, view: &ArgumentView, ids: &[String]) -> Vec<String> {
        let rank = self.ranks(view);
        let mut kept: Vec<String> = ids
            .iter()
            .filter(|id| view.node(id).is_some_and(|node| self.admits_node(node)))
            .cloned()
            .collect();
        kept.sort_by_key(|id| rank.get(id.as_str()).copied().unwrap_or(usize::MAX));
        kept
    }

    /// The place of every node in the chosen order, by id. A stable sort by
    /// it keeps the order the queue already has wherever two places tie,
    /// which they never do.
    fn ranks<'v>(&self, view: &'v ArgumentView) -> HashMap<&'v str, usize> {
        let ids: Vec<&'v str> = match self.order {
            QueueOrder::LeavesUp => leaves_first(view)
                .into_iter()
                .map(|node| node.id.as_str())
                .collect(),
            QueueOrder::RootsDown => leaves_first(view)
                .into_iter()
                .rev()
                .map(|node| node.id.as_str())
                .collect(),
            QueueOrder::ById => {
                let mut ids: Vec<&str> = view.nodes.iter().map(|node| node.id.as_str()).collect();
                ids.sort_unstable();
                ids
            }
            QueueOrder::ByFile => {
                let mut nodes: Vec<&ViewNode> = view.nodes.iter().collect();
                nodes.sort_by(|a, b| {
                    (a.file.as_str(), view.declared_at.get(&a.id), a.id.as_str()).cmp(&(
                        b.file.as_str(),
                        view.declared_at.get(&b.id),
                        b.id.as_str(),
                    ))
                });
                nodes.into_iter().map(|node| node.id.as_str()).collect()
            }
        };
        ids.into_iter()
            .enumerate()
            .map(|(rank, id)| (id, rank))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_and_orders_are_spelled_and_read_back() {
        for state in StateFilter::ALL {
            assert_eq!(state.name().parse::<StateFilter>(), Ok(state));
        }
        for order in QueueOrder::ALL {
            assert_eq!(order.name().parse::<QueueOrder>(), Ok(order));
        }
        assert!(
            "stale"
                .parse::<StateFilter>()
                .unwrap_err()
                .contains("not-accepted")
        );
        assert!(
            "top-down"
                .parse::<QueueOrder>()
                .unwrap_err()
                .contains("roots-down")
        );
    }

    #[test]
    fn a_namespace_admits_itself_and_what_is_under_it_and_the_root_only_itself() {
        let choice = QueueChoice::new(
            Vec::new(),
            &[],
            &["power".to_owned()],
            QueueOrder::default(),
        );
        assert!(choice.in_namespaces("power"));
        assert!(choice.in_namespaces("power::eps"));
        assert!(!choice.in_namespaces("powerline"));
        assert!(!choice.in_namespaces(""));

        let root = QueueChoice::new(Vec::new(), &[], &["::".to_owned()], QueueOrder::default());
        assert!(root.in_namespaces(""));
        assert!(!root.in_namespaces("power"));
    }

    #[test]
    fn tags_are_joined_by_and_and_lose_their_hash() {
        let choice = QueueChoice::new(
            Vec::new(),
            &["#mass".to_owned(), "power".to_owned()],
            &[],
            QueueOrder::default(),
        );
        assert!(choice.carries(&["power".to_owned(), "mass".to_owned()]));
        assert!(!choice.carries(&["mass".to_owned()]));
    }

    #[test]
    fn a_hold_without_its_node_is_listed_only_without_a_filter_by_state_or_namespace() {
        let none = QueueChoice::default();
        let tagged = QueueChoice::new(Vec::new(), &["mass".to_owned()], &[], QueueOrder::default());
        let by_state = QueueChoice::new(vec![StateFilter::OnHold], &[], &[], QueueOrder::default());
        let by_namespace = QueueChoice::new(
            Vec::new(),
            &[],
            &["power".to_owned()],
            QueueOrder::default(),
        );

        assert!(none.admits_hold(&[], true));
        assert!(tagged.admits_hold(&["mass".to_owned()], true));
        assert!(!by_state.admits_hold(&[], true));
        assert!(!by_namespace.admits_hold(&[], true));
        assert!(by_state.admits_hold(&[], false));
    }

    #[test]
    fn the_order_alone_is_no_filter() {
        let choice = QueueChoice::new(Vec::new(), &[], &[], QueueOrder::ById);
        assert!(!choice.filters());
        assert!(
            QueueChoice::new(vec![StateFilter::Blocked], &[], &[], QueueOrder::default()).filters()
        );
    }
}

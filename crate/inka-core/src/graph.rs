//! Graph representation of a project's argumentation structure.
//!
//! Nodes are blocks and an edge points from a block to each block it lists,
//! so the graph is the whole argument: objectives discharged through
//! structures down to bind and fiat leaves, and the counterclaims hung from
//! any of them. An edge carries the list it comes from as its [`EdgeKind`]:
//! `supporters:` or `defeaters:`. petgraph's [`DiGraph`] is the
//! underlying storage, and the structural features — topological order,
//! cycle enumeration, reachability — lean on its algorithms.
//!
//! Node ids are assigned in sorted block-ID order, not file or declaration
//! order, so every derived output (diagnostics, orders, snapshots) is stable
//! under file renames, splits, and block reordering.
//!
//! Construction is two passes over the loaded blocks: registration, which
//! reports duplicate ids, and resolution, which reports duplicate and
//! undefined references. A built graph therefore has exactly one node per
//! id and at most one edge of each kind per pair of nodes. Whole-graph
//! judgements — a missing objective, cycles, reachability, a node on both
//! sides — live in [`Graph::validate`], which reports them as diagnostics
//! without consuming the graph.
//!
//! Every node belongs to one [`Side`], which follows from the edges alone:
//! see [`Graph::side`].

use std::collections::{HashMap, HashSet};

use petgraph::Direction;
use petgraph::algo::{tarjan_scc, toposort};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::{Dfs, EdgeRef};
use serde::{Deserialize, Serialize};

use crate::ast::Block;
use crate::deadline;
use crate::interpolate::RenderedDescription;
use crate::manifest::Format;
use crate::project::Project;
use crate::source::{Diagnostics, Error, Warning};
use crate::view::{ArgumentView, EvidenceKind};

/// Identity of a node in the argument graph.
///
/// Ids are dense indices assigned in sorted block-ID order and minted only
/// by [`Graph::build`], mirroring the [`crate::source::FileId`] pattern.
/// `Ord` therefore follows block-ID order: sorting by `NodeId` sorts by
/// block ID. The inner index is private, so petgraph never leaks into the
/// public API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(NodeIndex);

impl NodeId {
    fn from_index(index: NodeIndex) -> Self {
        NodeId(index)
    }

    fn index(self) -> NodeIndex {
        self.0
    }
}

/// The list of a block an edge comes from, which is the way the edge points:
/// the target supports the source, or argues against it.
///
/// The kind belongs to the edge, not to the target: the same block may be a
/// supporter in one list and a defeater in another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeKind {
    /// An entry of `supporters:`.
    Supporter,
    /// An entry of `defeaters:`.
    Defeater,
}

impl EdgeKind {
    /// The kind's one spelling where it is written down.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            EdgeKind::Supporter => "supporter",
            EdgeKind::Defeater => "defeater",
        }
    }
}

/// One edge out of a node: the kind of the list and the node listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edge {
    pub kind: EdgeKind,
    pub target: NodeId,
}

/// The side of the argument a node belongs to.
///
/// The pro side is what the project wants to hold, the con side what
/// it wants not to hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Pro,
    Con,
}

impl Side {
    /// The side's one spelling where it is written down.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Side::Pro => "pro",
            Side::Con => "con",
        }
    }

    /// The side of a node listed, by an edge of `kind`, from a node on this
    /// side: a supporter stays on the side, a defeater is on the other one.
    #[must_use]
    pub const fn across(self, kind: EdgeKind) -> Side {
        match (self, kind) {
            (side, EdgeKind::Supporter) => side,
            (Side::Pro, EdgeKind::Defeater) => Side::Con,
            (Side::Con, EdgeKind::Defeater) => Side::Pro,
        }
    }
}

/// The sides some path from an objective leaves a node on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Reached {
    pro: bool,
    con: bool,
}

impl Reached {
    fn on(self, side: Side) -> bool {
        match side {
            Side::Pro => self.pro,
            Side::Con => self.con,
        }
    }

    /// Marks `side`, answering whether it was new.
    fn mark(&mut self, side: Side) -> bool {
        let slot = match side {
            Side::Pro => &mut self.pro,
            Side::Con => &mut self.con,
        };
        !std::mem::replace(slot, true)
    }

    fn both(self) -> bool {
        self.pro && self.con
    }
}

/// The argumentation graph of one loaded project.
///
/// Borrows the project's blocks rather than cloning them: the graph is a
/// structural view, and the [`Project`] stays the owner of the argument.
#[derive(Debug, Clone)]
pub struct Graph<'p> {
    /// Edges from a block to each block it lists; node weights are the
    /// blocks themselves, added in sorted block-ID order so [`NodeId`]s are
    /// deterministic.
    storage: DiGraph<&'p Block<RenderedDescription>, EdgeKind>,
    /// Block ID → node, for reference resolution and lookups.
    index: HashMap<&'p str, NodeId>,
    /// The sides each node is reached on, indexed like the nodes.
    reached: Vec<Reached>,
}

impl<'p> Graph<'p> {
    /// Builds the graph in two passes: register every block, then resolve
    /// every reference of a `supporters:` or `defeaters:` list to an edge.
    ///
    /// # Errors
    ///
    /// Returns every duplicate-id, duplicate-reference, and
    /// undefined-reference diagnostic, with spans on the offending id or
    /// reference. Both passes run to completion before returning, so one
    /// bad id does not hide another.
    pub fn build(blocks: &'p [Block<RenderedDescription>]) -> Result<Self, Vec<Error>> {
        let (graph, errors) = Self::build_collecting(blocks);
        if errors.is_empty() {
            Ok(graph)
        } else {
            Err(errors)
        }
    }

    /// Builds the graph from what is usable in `blocks`, whatever
    /// [`Graph::build`] would refuse them for, and keeps the errors beside
    /// it.
    ///
    /// This is for a caller that shows sides while the argument is being
    /// edited: the errors are the ones of [`Graph::build`], and
    /// [`UsableGraph::side`] answers a side only for a block whose side they
    /// leave certain. See [`UsableGraph`] for what is usable.
    #[must_use]
    pub fn build_usable(blocks: &'p [Block<RenderedDescription>]) -> UsableGraph<'p> {
        let (graph, errors) = Self::build_collecting(blocks);

        // The ids defined more than once.
        let mut seen: HashSet<&str> = HashSet::new();
        let duplicated: HashSet<&str> = blocks
            .iter()
            .map(|block| block.common().id.value.as_str())
            .filter(|id| !seen.insert(id))
            .collect();

        // Where the doubt starts: the node of each duplicated id, and each
        // node a definition of such an id lists. The first definition's
        // lists are edges of the graph already; listing them here as well
        // treats every definition alike.
        let mut pending: Vec<NodeIndex> = blocks
            .iter()
            .filter(|block| duplicated.contains(block.common().id.value.as_str()))
            .flat_map(|block| {
                std::iter::once(&block.common().id).chain(block.references().map(|entry| &entry.id))
            })
            .filter_map(|id| graph.index.get(id.value.as_str()))
            .map(|node| node.index())
            .collect();

        // The doubt reaches everything below, along edges of both kinds.
        let mut uncertain = vec![false; graph.storage.node_count()];
        while let Some(node) = pending.pop() {
            if std::mem::replace(&mut uncertain[node.index()], true) {
                continue;
            }
            pending.extend(graph.storage.neighbors(node));
        }

        UsableGraph {
            graph,
            errors,
            uncertain,
        }
    }

    /// Builds the usable portion of the graph while retaining construction
    /// errors, so `inka check` can continue with shape validation.
    fn build_collecting(blocks: &'p [Block<RenderedDescription>]) -> (Self, Vec<Error>) {
        let mut errors = Vec::new();

        // Registration: the first definition of an id wins its slot; every
        // later definition is an error anchored on the duplicate.
        let mut definitions: HashMap<&str, &Block<RenderedDescription>> = HashMap::new();
        for block in blocks {
            let id = &block.common().id;
            if definitions.contains_key(id.value.as_str()) {
                errors.push(Error::new(id.span, format!("duplicate id `{}`", id.value)));
            } else {
                definitions.insert(&id.value, block);
            }
        }

        // Interning in sorted block-ID order keeps NodeIds independent of
        // file layout and declaration order.
        let mut ids: Vec<&str> = definitions.keys().copied().collect();
        ids.sort_unstable();
        let mut graph = DiGraph::with_capacity(ids.len(), ids.len());
        let mut index = HashMap::with_capacity(ids.len());
        for id in ids {
            let node = graph.add_node(definitions[id]);
            index.insert(id, NodeId::from_index(node));
        }

        // Resolution: each reference becomes an edge or a diagnostic, the
        // same way under either list. The node set is fixed by now, so the
        // index range enumerates every parent without holding a borrow on
        // the graph.
        for parent in (0..graph.node_count()).map(NodeIndex::new) {
            let block: &Block<RenderedDescription> = graph[parent];
            let lists = [
                (EdgeKind::Supporter, block.supporters()),
                (EdgeKind::Defeater, block.defeaters()),
            ];
            for (kind, entries) in lists {
                // A reference is a duplicate within its own list. One named
                // in both lists is on both sides, which `validate` reports.
                let mut seen: HashSet<&str> = HashSet::new();
                for reference in entries.iter().map(|entry| &entry.id) {
                    if !seen.insert(reference.value.as_str()) {
                        errors.push(Error::new(
                            reference.span,
                            format!("duplicate reference `{}`", reference.value),
                        ));
                        continue;
                    }
                    match index.get(reference.value.as_str()) {
                        Some(target) => {
                            graph.add_edge(parent, target.index(), kind);
                        }
                        None => errors.push(Error::new(
                            reference.span,
                            format!("undefined reference `{}`", reference.value),
                        )),
                    }
                }
            }
        }

        let reached = reach(&graph);
        (
            Self {
                storage: graph,
                index,
                reached,
            },
            errors,
        )
    }

    /// Number of nodes in the graph.
    #[must_use]
    pub fn len(&self) -> usize {
        self.storage.node_count()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.storage.node_count() == 0
    }

    /// Every node, in sorted block-ID order.
    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.storage.node_indices().map(NodeId::from_index)
    }

    /// Resolves a block ID to its node.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<NodeId> {
        self.index.get(id).copied()
    }

    /// The block behind a node.
    ///
    /// # Panics
    ///
    /// Panics when `node` was minted by a different, larger graph.
    #[must_use]
    pub fn block(&self, node: NodeId) -> &'p Block<RenderedDescription> {
        self.storage[node.index()]
    }

    /// The block ID behind a node.
    #[must_use]
    pub fn id(&self, node: NodeId) -> &'p str {
        &self.block(node).common().id.value
    }

    /// The supporters of a node, in the order the block declares them.
    ///
    /// Reads the block's own list rather than petgraph's edge storage:
    /// declaration order is then self-evident. In a graph [`Graph::build`]
    /// returned, every entry resolves and none is repeated. In the graph of
    /// a [`UsableGraph`] an entry is read the way the edges were made: one
    /// that names nothing is left out, and so is one repeated in the list.
    #[must_use]
    pub fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.resolve(self.block(node).supporters())
    }

    /// The defeaters of a node, in the order the block declares them.
    #[must_use]
    pub fn defeaters(&self, node: NodeId) -> Vec<NodeId> {
        self.resolve(self.block(node).defeaters())
    }

    /// Every edge out of a node: its supporters, then its defeaters, each in
    /// the order the block declares them.
    #[must_use]
    pub fn edges(&self, node: NodeId) -> Vec<Edge> {
        let of = |kind| move |target| Edge { kind, target };
        let supporters = self.children(node).into_iter();
        let defeaters = self.defeaters(node).into_iter();
        supporters
            .map(of(EdgeKind::Supporter))
            .chain(defeaters.map(of(EdgeKind::Defeater)))
            .collect()
    }

    /// The nodes one list names, in its order: the edges construction made
    /// from the list. An entry that names nothing gave no edge, and an
    /// entry repeated in the list gave none beyond the first; neither
    /// occurs in a graph that built without errors, where this is the list
    /// as written.
    fn resolve(&self, entries: &[crate::ast::ListEntry]) -> Vec<NodeId> {
        let mut seen: HashSet<NodeId> = HashSet::new();
        entries
            .iter()
            .filter_map(|entry| self.index.get(entry.id.value.as_str()).copied())
            .filter(|&node| seen.insert(node))
            .collect()
    }

    /// Parents of a node — the nodes that list it, under either list — in
    /// sorted block-ID order, each once.
    ///
    /// The reverse direction is what later passes (blame, stale propagation)
    /// walk when a change must be traced back toward the objective.
    #[must_use]
    pub fn parents(&self, node: NodeId) -> Vec<NodeId> {
        let mut parents: Vec<NodeId> = self
            .storage
            .neighbors_directed(node.index(), Direction::Incoming)
            .map(NodeId::from_index)
            .collect();
        parents.sort_unstable();
        parents.dedup();
        parents
    }

    /// The side a node belongs to.
    ///
    /// The side follows from the number of `defeaters:` edges on a path from
    /// an objective to the node: an even number puts it on the pro side, an
    /// odd number on the con side. Every objective is on the pro side.
    ///
    /// `None` when the edges do not decide one: no objective reaches the
    /// node, or paths leave it on both sides. [`Graph::validate`] warns of
    /// the first and rejects the second, so in an argument that passed it
    /// every reachable node has a side.
    #[must_use]
    pub fn side(&self, node: NodeId) -> Option<Side> {
        let reached = self.reached[node.index().index()];
        match (reached.pro, reached.con) {
            (true, false) => Some(Side::Pro),
            (false, true) => Some(Side::Con),
            (true, true) | (false, false) => None,
        }
    }

    /// Every objective node, in sorted block-ID order.
    #[must_use]
    pub fn objectives(&self) -> Vec<NodeId> {
        self.nodes()
            .filter(|&node| matches!(self.block(node), Block::Objective(_)))
            .collect()
    }

    /// A topological order: every parent before all of its children.
    ///
    /// Returns `None` when the graph has a cycle; [`Graph::cycles`] names it.
    #[must_use]
    pub fn topological_order(&self) -> Option<Vec<NodeId>> {
        toposort(&self.storage, None)
            .ok()
            .map(|order| order.into_iter().map(NodeId::from_index).collect())
    }

    /// One representative cycle per strongly connected component, so an
    /// empty result proves the graph is a DAG.
    ///
    /// Each cycle lists its nodes in edge order starting from the component's
    /// smallest node; the closing edge back to the start is implied.
    #[must_use]
    pub fn cycles(&self) -> Vec<Vec<NodeId>> {
        let mut cycles: Vec<Vec<NodeId>> = tarjan_scc(&self.storage)
            .into_iter()
            .filter_map(|component| self.cycle_within(&component))
            .collect();
        cycles.sort_unstable();
        cycles
    }

    /// Every node reachable from `start` along edges of either kind,
    /// including `start` itself.
    #[must_use]
    pub fn reachable_from(&self, start: NodeId) -> HashSet<NodeId> {
        let mut dfs = Dfs::new(&self.storage, start.index());
        let mut reachable = HashSet::new();
        while let Some(node) = dfs.next(&self.storage) {
            reachable.insert(NodeId::from_index(node));
        }
        reachable
    }

    /// Structural diagnostics over the whole graph.
    ///
    /// `build` already rejected duplicate ids and dangling references, so
    /// everything here is a judgement on shape:
    ///
    /// - no objective block, including an empty graph → error, unanchored
    ///   because it concerns the project as a whole
    /// - a dependency cycle, over the edges of both kinds together → error
    ///   naming the full path
    /// - a node reachable on both sides → error naming the node
    /// - a node no objective reaches → warning, in the warnings lane so it
    ///   never fails the check
    ///
    /// Any number of objectives is legal; reachability is judged against
    /// all of them together, so a node is an orphan only when every
    /// objective misses it.
    #[must_use]
    pub fn validate(&self) -> Diagnostics {
        let mut diagnostics = Diagnostics::new();
        let objectives = self.objectives();

        if objectives.is_empty() {
            diagnostics
                .errors
                .push(Error::unanchored("no objective block found"));
        }

        for cycle in self.cycles() {
            let path = cycle
                .iter()
                .chain(cycle.first())
                .map(|&node| self.id(node))
                .collect::<Vec<_>>()
                .join(" → ");
            diagnostics.errors.push(Error::new(
                self.block(cycle[0]).common().id.span,
                format!("dependency cycle: {path}"),
            ));
        }

        for node in self.two_sided() {
            diagnostics.errors.push(Error::new(
                self.block(node).common().id.span,
                format!(
                    "`{}` is reachable on both sides: on the pro side {}, and on the \
                     con side {}",
                    self.id(node),
                    self.way_onto(node, Side::Pro),
                    self.way_onto(node, Side::Con),
                ),
            ));
        }

        if !objectives.is_empty() {
            let reachable: HashSet<NodeId> = objectives
                .iter()
                .flat_map(|&objective| self.reachable_from(objective))
                .collect();
            for node in self.nodes() {
                if !reachable.contains(&node) {
                    diagnostics.warnings.push(Warning::new(
                        self.block(node).common().id.span,
                        format!("`{}` is unreachable from any objective", self.id(node)),
                    ));
                }
            }
        }

        diagnostics
    }

    /// The nodes to report as reachable on both sides, in sorted block-ID
    /// order.
    ///
    /// Everything below such a node is on both sides too, for no reason of
    /// its own, so only the nodes where the two sides first meet are named:
    /// those none of whose parents is itself on both sides. Inside a cycle
    /// there may be no such node, and then every one is named.
    fn two_sided(&self) -> Vec<NodeId> {
        let both = |node: &NodeId| self.reached[node.index().index()].both();
        let all: Vec<NodeId> = self.nodes().filter(both).collect();
        let first: Vec<NodeId> = all
            .iter()
            .copied()
            .filter(|&node| !self.parents(node).iter().any(both))
            .collect();
        if first.is_empty() { all } else { first }
    }

    /// One way `node` comes to be on `side`, as words that follow "on the
    /// … side": the first parent, in block-ID order, whose own side and list
    /// put it there — a `supporters:` list before a `defeaters:` one — or
    /// that it is an objective.
    ///
    /// The edges are the ones the graph holds, not the lists of the blocks
    /// read again: a list may name a block that does not exist, which is an
    /// error of its own and no edge.
    fn way_onto(&self, node: NodeId, side: Side) -> String {
        if side == Side::Pro && matches!(self.block(node), Block::Objective(_)) {
            return "as an objective".to_owned();
        }
        let mut incoming: Vec<(NodeId, EdgeKind)> = self
            .storage
            .edges_directed(node.index(), Direction::Incoming)
            .map(|edge| (NodeId::from_index(edge.source()), *edge.weight()))
            .collect();
        incoming.sort_unstable();
        incoming.dedup();
        for (parent, kind) in incoming {
            let reached = self.reached[parent.index().index()];
            for from in [Side::Pro, Side::Con] {
                if reached.on(from) && from.across(kind) == side {
                    return format!(
                        "as a {} of the {}-side `{}`",
                        kind.name(),
                        from.name(),
                        self.id(parent)
                    );
                }
            }
        }
        unreachable!("a node reached on a side is an objective or listed from a reached node")
    }

    /// Finds a cycle inside one strongly connected component, or `None` when
    /// the component is a single node without a self-loop.
    fn cycle_within(&self, component: &[NodeIndex]) -> Option<Vec<NodeId>> {
        let start = *component.iter().min()?;
        if component.len() == 1 {
            return self
                .storage
                .find_edge(start, start)
                .map(|_| vec![NodeId::from_index(start)]);
        }

        let members: HashSet<NodeIndex> = component.iter().copied().collect();
        // Iterative DFS from `start`, restricted to the component. Every
        // component node reaches `start`, and each neighbor of a stacked node
        // is examined while that node is still on the stack, so the search
        // always closes the cycle before the stack empties.
        let mut visited = HashSet::from([start]);
        let mut stack = vec![(start, self.component_neighbors(start, &members))];
        loop {
            let Some((_, neighbors)) = stack.last_mut() else {
                unreachable!("a multi-node strongly connected component contains a cycle");
            };
            match neighbors.pop() {
                None => {
                    stack.pop();
                }
                Some(next) if next == start => {
                    return Some(
                        stack
                            .iter()
                            .map(|&(node, _)| NodeId::from_index(node))
                            .collect(),
                    );
                }
                Some(next) => {
                    if visited.insert(next) {
                        let next_neighbors = self.component_neighbors(next, &members);
                        stack.push((next, next_neighbors));
                    }
                }
            }
        }
    }

    /// Out-neighbors of `node` inside the component, sorted descending so
    /// that popping from the back visits the smallest node first.
    fn component_neighbors(&self, node: NodeIndex, members: &HashSet<NodeIndex>) -> Vec<NodeIndex> {
        let mut neighbors: Vec<NodeIndex> = self
            .storage
            .neighbors_directed(node, Direction::Outgoing)
            .filter(|neighbor| members.contains(neighbor))
            .collect();
        neighbors.sort_unstable_by(|a, b| b.cmp(a));
        neighbors
    }
}

/// The graph built from what is usable in blocks that [`Graph::build`] may
/// refuse, together with the errors it would refuse them for. Built by
/// [`Graph::build_usable`].
///
/// What is usable, for each error:
///
/// - **A duplicated id.** The first definition, in the order of the blocks,
///   is the node of the id, and its lists give the node's edges. A later
///   definition is no node, and its lists give no edges. A reference to the
///   id is an edge to that one node.
/// - **A reference to nothing.** The entry gives no edge. The block that
///   lists it stays a node, and so do its other entries' edges.
/// - **A reference repeated in one list.** The first entry gives the edge,
///   the repeated one nothing. No edge is lost.
///
/// The graph answers its lists accordingly: [`Graph::children`],
/// [`Graph::defeaters`] and [`Graph::edges`] leave out an entry that names
/// nothing and an entry repeated in its list, and keep the declared order.
///
/// [`UsableGraph::side`] answers a side only where these choices cannot
/// have made it wrong:
///
/// - A reference to nothing and a repeated reference take no side away.
///   Neither leaves out an edge between two blocks, so every side is the
///   one the blocks as written give. Leaving out an edge could in any case
///   only take a way to a block away, never put a block on a side.
/// - A duplicated id takes the side away from every definition of the id
///   and from every block below one of them: each block a definition lists,
///   in either list, and each block listed from there on down. Which
///   definition the id means is not known, so neither is what the id leads
///   to. Every other block has no definition of a duplicated id on any way
///   to it from an objective. Its side is what [`Graph::side`] answers, and
///   it is the same whichever definition is kept.
///
/// With no errors the sides are the ones of [`Graph::side`], block for
/// block.
#[derive(Debug, Clone)]
pub struct UsableGraph<'p> {
    graph: Graph<'p>,
    errors: Vec<Error>,
    /// Whether a duplicated id leaves the node's side uncertain, indexed
    /// like the nodes.
    uncertain: Vec<bool>,
}

impl<'p> UsableGraph<'p> {
    /// The graph of the usable part. Its [`Graph::side`] is not narrowed by
    /// the errors: ask [`UsableGraph::side`] for a side to show.
    #[must_use]
    pub fn graph(&self) -> &Graph<'p> {
        &self.graph
    }

    /// The errors [`Graph::build`] returns for the same blocks, in the same
    /// order; empty when it builds.
    #[must_use]
    pub fn errors(&self) -> &[Error] {
        &self.errors
    }

    /// The side of the block or blocks defined with `id`, when the errors
    /// leave it certain.
    ///
    /// `None` when no block has the id, when [`Graph::side`] answers `None`
    /// for its node — no objective reaches it, or paths leave it on both
    /// sides — and when the id is duplicated or lies below a definition of
    /// a duplicated id.
    #[must_use]
    pub fn side(&self, id: &str) -> Option<Side> {
        let node = self.graph.node(id)?;
        if self.uncertain[node.index().index()] {
            return None;
        }
        self.graph.side(node)
    }
}

/// The sides every node is reached on, walking from every objective on the
/// pro side.
///
/// A node is visited once per side at most, so the walk ends on a graph with
/// cycles too.
fn reach(graph: &DiGraph<&Block<RenderedDescription>, EdgeKind>) -> Vec<Reached> {
    let mut reached = vec![Reached::default(); graph.node_count()];
    let mut pending: Vec<(NodeIndex, Side)> = graph
        .node_indices()
        .filter(|&node| matches!(graph[node], Block::Objective(_)))
        .map(|node| (node, Side::Pro))
        .collect();
    while let Some((node, side)) = pending.pop() {
        if !reached[node.index()].mark(side) {
            continue;
        }
        for edge in graph.edges(node) {
            pending.push((edge.target(), side.across(*edge.weight())));
        }
    }
    reached
}

/// Builds the graph for a loaded project and runs every structural check.
///
/// This is the graph half of `inka check`: construction problems (duplicate
/// ids, duplicate or undefined references) and shape problems (a missing
/// objective, cycles, a node on both sides, unreachable nodes) come back as
/// one [`Diagnostics`] either way, together with every `until:` naming a
/// phase the manifest does not declare and every warning the sources raised
/// when they were read. A project with no blocks has no objective, so an empty
/// argument is rejected here too.
#[must_use]
pub fn check(project: &Project) -> Diagnostics {
    let Diagnostics {
        mut errors,
        warnings,
    } = check_blocks(&project.blocks);
    errors.extend(deadline::check(&project.blocks, &project.manifest.phases));
    // Sides are those of an argument that has them: one whose graph builds
    // and has no node on both.
    if errors.is_empty() {
        errors.extend(unfinished_counterclaims(project));
    }
    let warnings = [project.source_warnings.clone(), warnings].concat();
    Diagnostics { errors, warnings }
}

/// One error for each bind of a project of format 2 that cannot be hashed
/// — no evidence is imported for it — and is on the con side, or is listed
/// under `defeaters:` by some block: anchored at the id of its block, in
/// block order.
///
/// A counterclaim cannot be left unfinished. A bind without its evidence
/// has no view hash, so no record can be made on it: it takes no hold, and
/// a node listed under `defeaters:` carries one from the moment it exists;
/// on the con side it stops what it hangs from, and nothing can be recorded
/// that would resolve it. Until the evidence is there, what it says is
/// written as a `fiat`, which is hashed by its text and can announce with
/// `promote: bind` that it becomes one.
///
/// A bind whose evidence is imported has a hash whatever its executions
/// say, and is no error here: one that failed or is incomplete is the
/// evaluation's to report. A bind on the pro side that no `defeaters:` list
/// names is left to the evaluation as well, which says it is not
/// established. A project of format 1 has no con side and no defeaters.
fn unfinished_counterclaims(project: &Project) -> Vec<Error> {
    if project.format() != Format::V2 {
        return Vec::new();
    }
    let Ok(graph) = Graph::build(&project.blocks) else {
        return Vec::new();
    };
    let view = ArgumentView::of_project(project, &graph);
    let listed: HashSet<&str> = view
        .nodes
        .iter()
        .flat_map(|node| node.defeaters.iter().map(|entry| entry.id.as_str()))
        .collect();
    // The view has one node for each node of the graph, in its order.
    graph
        .nodes()
        .zip(&view.nodes)
        .filter_map(|(of_graph, node)| {
            let block = graph.block(of_graph);
            let reference = node.evidence.as_ref()?;
            // A bind on veriq evidence has no hash either, whatever is
            // delivered: that evidence is not evaluated yet. It is not
            // judged by this rule, which is about evidence that can be
            // imported and is not.
            if reference.kind != EvidenceKind::Test
                || project.evidence.get(&reference.target).is_some()
            {
                return None;
            }
            let is_listed = listed.contains(node.id.as_str());
            let place = match (node.side, is_listed) {
                (Some(Side::Con), true) => "it is a counterclaim",
                (Some(Side::Con), false) => "it is on the side of a counterclaim",
                (_, true) => {
                    "it is listed under `defeaters:`, where every node carries a hold from the \
                     moment it exists"
                }
                (_, false) => return None,
            };
            Some(Error::new(
                block.common().id.span,
                format!(
                    "bind `{}` cannot be reviewed yet, and {place}: no test evidence is imported \
                     for `{}`, so it has no view hash and no record can be made on it. Deliver \
                     the evidence, or write the \
                     block as a `fiat` until it is there; a `fiat` can say with `until:` and \
                     `promote: bind` that it becomes a bind",
                    node.id, reference.target
                ),
            ))
        })
        .collect()
}

/// Checks graph construction and shape in one pass. A partially resolved
/// graph is sufficient for cycle and reachability analysis, so construction
/// errors do not hide independent shape findings.
fn check_blocks(blocks: &[Block<RenderedDescription>]) -> Diagnostics {
    let (graph, mut errors) = Graph::build_collecting(blocks);
    let Diagnostics {
        errors: shape_errors,
        warnings,
    } = graph.validate();
    errors.extend(shape_errors);
    Diagnostics { errors, warnings }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::interpolate::interpolate;
    use crate::lexer::Lexer;
    use crate::parser::parse;
    use crate::source::SourceMap;

    /// Lexes, parses, and interpolates one synthetic file into blocks, the
    /// same pipeline the project loader runs.
    fn blocks(source: &str) -> Vec<Block<RenderedDescription>> {
        let mut map = SourceMap::new();
        let file_id = map.add_file("test.inka".into(), source.to_owned());
        let tokens = Lexer::new(file_id, source)
            .lex()
            .expect("test source should lex");
        let parsed = parse(file_id, &tokens);
        assert!(
            parsed.errors.is_empty(),
            "test source should parse cleanly: {:?}",
            parsed.errors
        );
        let values = HashMap::new();
        parsed
            .blocks
            .into_iter()
            .map(|block| {
                let rendered = interpolate(&block.common().description, &values)
                    .expect("test source should interpolate");
                block.with_description(rendered)
            })
            .collect()
    }

    /// Builds a graph expected to fail, returning its errors.
    fn build_errors(source: &str) -> Vec<Error> {
        Graph::build(&blocks(source)).expect_err("caller expects build errors")
    }

    fn ids<'g>(graph: &Graph<'g>, nodes: &[NodeId]) -> Vec<&'g str> {
        nodes.iter().map(|&node| graph.id(node)).collect()
    }

    const CLEAN_TREE: &str = "\
objective root {
  ```
  the root claim
  ```
  children: left, right
}
structure left {
  ```
  left branch
  ```
  children: leaf
}
fiat right {
  ```
  right leaf
  ```
}
fiat leaf {
  ```
  shared leaf
  ```
}
";

    #[test]
    fn assigns_node_ids_in_sorted_id_order() {
        // Arrange: declaration order differs from sorted order.
        let blocks = blocks(
            "\
objective z_root {
  ```
  root
  ```
  children: b, a
}
fiat b {
  ```
  b
  ```
}
fiat a {
  ```
  a
  ```
}
",
        );

        // Act
        let graph = Graph::build(&blocks).expect("graph should build");

        // Assert: nodes iterate in sorted block-ID order, not file order.
        let all: Vec<NodeId> = graph.nodes().collect();
        assert_eq!(ids(&graph, &all), ["a", "b", "z_root"]);
        assert!(graph.node("a") < graph.node("b"));
    }

    #[test]
    fn resolves_children_to_edges_in_declaration_order() {
        // Arrange & Act
        let blocks = blocks(CLEAN_TREE);
        let graph = Graph::build(&blocks).expect("graph should build");

        // Assert: children keep declaration order, parents resolve.
        let root = graph.node("root").expect("root should exist");
        assert_eq!(ids(&graph, &graph.children(root)), ["left", "right"]);
        let leaf = graph.node("leaf").expect("leaf should exist");
        assert_eq!(ids(&graph, &graph.parents(leaf)), ["left"]);
    }

    #[test]
    fn reports_duplicate_ids_at_the_redefinition() {
        // Arrange & Act
        let diagnostics = build_errors(
            "\
fiat a {
  ```
  first
  ```
}
fiat a {
  ```
  second
  ```
}
",
        );

        // Assert
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "duplicate id `a`");
    }

    #[test]
    fn reports_undefined_references_at_the_reference() {
        // Arrange & Act
        let diagnostics = build_errors(
            "\
objective root {
  ```
  root
  ```
  children: ghost
}
",
        );

        // Assert
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "undefined reference `ghost`");
    }

    #[test]
    fn collects_every_build_error_before_failing() {
        // Arrange & Act: one duplicate and one undefined reference.
        let diagnostics = build_errors(
            "\
objective root {
  ```
  root
  ```
  children: a, ghost
}
fiat a {
  ```
  a
  ```
}
fiat a {
  ```
  again
  ```
}
",
        );

        // Assert
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            messages,
            ["duplicate id `a`", "undefined reference `ghost`"]
        );
    }

    #[test]
    fn check_collects_build_errors_and_shape_findings() {
        // Arrange: the dangling reference is a construction error, while the
        // cycle and orphan are independent findings on the resolved portion.
        let blocks = blocks(
            "\
fiat orphan {
  ```
  orphan
  ```
}
objective root {
  ```
  root
  ```
  children: a
}
structure a {
  ```
  cycle
  ```
  children: a, missing
}
",
        );

        // Act
        let diagnostics = check_blocks(&blocks);

        // Assert
        let error_messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|error| error.message.as_str())
            .collect();
        assert_eq!(
            error_messages,
            ["undefined reference `missing`", "dependency cycle: a → a"]
        );
        assert_eq!(diagnostics.warnings.len(), 1);
        assert_eq!(
            diagnostics.warnings[0].message,
            "`orphan` is unreachable from any objective"
        );
    }

    #[test]
    fn reports_duplicate_child_references_at_the_reference() {
        // Arrange & Act: the same child is listed twice in one block.
        let diagnostics = build_errors(
            "\
objective root {
  ```
  root
  ```
  children: a, a
}
fiat a {
  ```
  a
  ```
}
",
        );

        // Assert
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "duplicate reference `a`");
    }

    #[test]
    fn topological_order_puts_parents_before_children() {
        // Arrange
        let blocks = blocks(CLEAN_TREE);
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let order = graph
            .topological_order()
            .expect("a tree should have a topological order");

        // Assert
        let position = |id: &str| {
            let node = graph.node(id).expect("node should exist");
            order
                .iter()
                .position(|&entry| entry == node)
                .expect("every node should appear in the order")
        };
        assert_eq!(order.len(), 4);
        assert!(position("root") < position("left"));
        assert!(position("root") < position("right"));
        assert!(position("left") < position("leaf"));
    }

    #[test]
    fn cycle_disables_topological_order_and_is_reported_with_its_path() {
        // Arrange
        let blocks = blocks(
            "\
objective root {
  ```
  root
  ```
  children: a
}
structure a {
  ```
  a
  ```
  children: b
}
structure b {
  ```
  b
  ```
  children: c
}
structure c {
  ```
  c
  ```
  children: a
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let cycles = graph.cycles();
        let diagnostics = graph.validate();

        // Assert
        assert_eq!(graph.topological_order(), None);
        assert_eq!(cycles.len(), 1);
        assert_eq!(ids(&graph, &cycles[0]), ["a", "b", "c"]);
        assert!(
            diagnostics
                .errors
                .iter()
                .any(|error| error.message == "dependency cycle: a → b → c → a"),
            "expected a cycle error, got {diagnostics:?}"
        );
    }

    #[test]
    fn reports_a_self_loop_as_a_cycle() {
        // Arrange
        let blocks = blocks(
            "\
objective root {
  ```
  root
  ```
  children: a
}
structure a {
  ```
  a
  ```
  children: a
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert
        assert_eq!(graph.cycles().len(), 1);
        assert!(
            diagnostics
                .errors
                .iter()
                .any(|error| error.message == "dependency cycle: a → a"),
            "expected a self-loop error, got {diagnostics:?}"
        );
    }

    #[test]
    fn validate_requires_an_objective() {
        // Arrange
        let blocks = blocks("fiat a {\n  ```\n  a\n  ```\n}\n");
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: the judgement concerns the whole project, so no span.
        assert_eq!(diagnostics.errors.len(), 1);
        assert_eq!(diagnostics.errors[0].message, "no objective block found");
        assert_eq!(diagnostics.errors[0].span, None);
        assert_eq!(diagnostics.warnings, []);
    }

    #[test]
    fn validate_reports_missing_objective_for_an_empty_graph() {
        // Arrange
        let graph = Graph::build(&[]).expect("an empty graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert
        assert_eq!(diagnostics.errors.len(), 1);
        assert_eq!(diagnostics.errors[0].message, "no objective block found");
        assert_eq!(diagnostics.errors[0].span, None);
    }

    #[test]
    fn validate_accepts_multiple_objectives() {
        // Arrange: several objectives are legal as long as together they
        // reach every node.
        let blocks = blocks(
            "\
objective one {
  ```
  one
  ```
  children: shared
}
objective two {
  ```
  two
  ```
  children: shared
}
fiat shared {
  ```
  shared
  ```
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act & Assert
        assert!(graph.validate().is_empty());
    }

    #[test]
    fn validate_warns_on_nodes_unreachable_from_any_objective() {
        // Arrange
        let blocks = blocks(
            "\
objective root {
  ```
  root
  ```
  children: a
}
fiat a {
  ```
  a
  ```
}
fiat orphan {
  ```
  orphan
  ```
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: the finding sits in the warnings lane, so the check
        // still passes.
        assert!(!diagnostics.has_errors());
        assert_eq!(diagnostics.warnings.len(), 1);
        assert_eq!(
            diagnostics.warnings[0].message,
            "`orphan` is unreachable from any objective"
        );
    }

    #[test]
    fn unreachability_is_judged_against_every_objective_together() {
        // Arrange: each objective reaches one leaf; only `orphan` is
        // reached by neither.
        let blocks = blocks(
            "\
objective one {
  ```
  one
  ```
  children: a
}
objective two {
  ```
  two
  ```
  children: b
}
fiat a {
  ```
  a
  ```
}
fiat b {
  ```
  b
  ```
}
fiat orphan {
  ```
  orphan
  ```
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: neither `a` nor `b` is flagged, only the true orphan.
        assert!(!diagnostics.has_errors());
        assert_eq!(diagnostics.warnings.len(), 1);
        assert_eq!(
            diagnostics.warnings[0].message,
            "`orphan` is unreachable from any objective"
        );
    }

    #[test]
    fn validate_accepts_a_clean_tree() {
        // Arrange
        let blocks = blocks(CLEAN_TREE);
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act & Assert
        assert!(graph.validate().is_empty());
    }

    #[test]
    fn reachable_from_includes_the_start_and_all_descendants() {
        // Arrange
        let blocks = blocks(CLEAN_TREE);
        let graph = Graph::build(&blocks).expect("graph should build");
        let root = graph.node("root").expect("root should exist");
        let left = graph.node("left").expect("left should exist");

        // Act
        let from_root = graph.reachable_from(root);
        let from_left = graph.reachable_from(left);

        // Assert
        assert_eq!(from_root.len(), 4);
        let mut left_ids: Vec<&str> = from_left.iter().map(|&node| graph.id(node)).collect();
        left_ids.sort_unstable();
        assert_eq!(left_ids, ["leaf", "left"]);
    }

    #[test]
    fn shared_children_have_every_parent() {
        // Arrange: DAG sharing — two structures reference the same leaf.
        let blocks = blocks(
            "\
objective root {
  ```
  root
  ```
  children: a, b
}
structure a {
  ```
  a
  ```
  children: shared
}
structure b {
  ```
  b
  ```
  children: shared
}
fiat shared {
  ```
  shared
  ```
}
",
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let shared = graph.node("shared").expect("shared should exist");

        // Assert
        assert_eq!(ids(&graph, &graph.parents(shared)), ["a", "b"]);
        assert!(graph.validate().is_empty());
    }

    /// One block in source form: its keyword and id, then the ids it lists.
    fn block(keyword: &str, id: &str, supporters: &[&str], defeaters: &[&str]) -> String {
        let list = |name: &str, ids: &[&str]| {
            if ids.is_empty() {
                String::new()
            } else {
                format!("  {name}: {}\n", ids.join(", "))
            }
        };
        let source = if keyword == "bind" {
            "  test: \"t\"\n"
        } else {
            ""
        };
        format!(
            "{keyword} {id} {{\n  ```\n  {id}\n  ```\n{}{source}{}}}\n",
            list("supporters", supporters),
            list("defeaters", defeaters),
        )
    }

    fn side_of(graph: &Graph<'_>, id: &str) -> Option<Side> {
        graph.side(graph.node(id).expect("the block exists"))
    }

    /// A claim with a counterclaim, the counterclaim's ground, and an answer
    /// to the counterclaim: every mode carries a `defeaters:` list somewhere.
    fn argument_with_defeaters() -> String {
        [
            block("objective", "root", &["claim", "checked"], &["doubt"]),
            block("fiat", "claim", &[], &[]),
            block("bind", "checked", &[], &["flaky"]),
            block("fiat", "flaky", &[], &["rerun"]),
            block("fiat", "rerun", &[], &[]),
            block("structure", "doubt", &["ground"], &["answer"]),
            block("fiat", "ground", &[], &[]),
            block("structure", "answer", &["detail"], &[]),
            block("fiat", "detail", &[], &[]),
        ]
        .concat()
    }

    #[test]
    fn an_edge_carries_the_list_it_comes_from() {
        // Arrange & Act
        let blocks = blocks(&argument_with_defeaters());
        let graph = Graph::build(&blocks).expect("graph should build");
        let root = graph.node("root").expect("root should exist");

        // Assert: supporters first, then defeaters, each in declared order.
        let edges: Vec<(EdgeKind, &str)> = graph
            .edges(root)
            .into_iter()
            .map(|edge| (edge.kind, graph.id(edge.target)))
            .collect();
        assert_eq!(
            edges,
            [
                (EdgeKind::Supporter, "claim"),
                (EdgeKind::Supporter, "checked"),
                (EdgeKind::Defeater, "doubt"),
            ]
        );
        assert_eq!(ids(&graph, &graph.children(root)), ["claim", "checked"]);
        assert_eq!(ids(&graph, &graph.defeaters(root)), ["doubt"]);
        // A defeater has the block that lists it as a parent.
        let doubt = graph.node("doubt").expect("doubt should exist");
        assert_eq!(ids(&graph, &graph.parents(doubt)), ["root"]);
        assert!(graph.validate().is_empty(), "{:?}", graph.validate());
    }

    #[test]
    fn an_undefined_or_repeated_defeater_is_reported_like_a_supporter() {
        // Arrange & Act
        let diagnostics = build_errors(
            &[
                block("objective", "root", &["a"], &["ghost", "a2", "a2"]),
                block("fiat", "a", &[], &["phantom"]),
                block("fiat", "a2", &[], &[]),
            ]
            .concat(),
        );

        // Assert
        let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "undefined reference `phantom`",
                "undefined reference `ghost`",
                "duplicate reference `a2`",
            ]
        );
    }

    #[test]
    fn the_side_follows_the_parity_of_defeater_edges_from_an_objective() {
        // Arrange & Act
        let blocks = blocks(&argument_with_defeaters());
        let graph = Graph::build(&blocks).expect("graph should build");

        // Assert
        let sides: Vec<(&str, Option<Side>)> = graph
            .nodes()
            .map(|node| (graph.id(node), graph.side(node)))
            .collect();
        assert_eq!(
            sides,
            [
                // A defeater of a defeater is back on the pro side.
                ("answer", Some(Side::Pro)),
                ("checked", Some(Side::Pro)),
                ("claim", Some(Side::Pro)),
                // A supporter stays on the side of the node that lists it.
                ("detail", Some(Side::Pro)),
                ("doubt", Some(Side::Con)),
                ("flaky", Some(Side::Con)),
                // A supporter of a defeater is on the con side.
                ("ground", Some(Side::Con)),
                ("rerun", Some(Side::Pro)),
                ("root", Some(Side::Pro)),
            ]
        );
    }

    #[test]
    fn without_defeaters_every_reachable_node_is_on_the_pro_side() {
        // Arrange & Act
        let blocks = blocks(CLEAN_TREE);
        let graph = Graph::build(&blocks).expect("graph should build");

        // Assert
        assert!(
            graph
                .nodes()
                .all(|node| graph.side(node) == Some(Side::Pro))
        );
    }

    #[test]
    fn a_node_reachable_on_both_sides_is_an_error_naming_it() {
        // Arrange: `shared` supports `root` and argues against `a`, which
        // are both on the pro side. `below` hangs from it.
        let blocks = blocks(
            &[
                block("objective", "root", &["a", "shared"], &[]),
                block("fiat", "a", &[], &["shared"]),
                block("structure", "shared", &["below"], &[]),
                block("fiat", "below", &[], &[]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: one error, on `shared`; `below` is on both sides only
        // because `shared` is, so it is not reported again.
        let messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "`shared` is reachable on both sides: on the pro side as a supporter of \
                 the pro-side `root`, and on the con side as a defeater of the \
                 pro-side `a`"
            ]
        );
        assert_eq!(
            diagnostics.errors[0].span,
            Some(
                graph
                    .block(graph.node("shared").expect("exists"))
                    .common()
                    .id
                    .span
            )
        );
        assert_eq!(side_of(&graph, "shared"), None);
        assert_eq!(side_of(&graph, "below"), None);
        assert_eq!(side_of(&graph, "a"), Some(Side::Pro));
    }

    #[test]
    fn a_side_conflict_beside_an_undefined_reference_reports_both() {
        // Arrange: `root` names `x` in both lists, and `ghost`, which no
        // block defines, before it.
        let blocks = blocks(
            &[
                block("objective", "root", &["x", "ghost"], &["x"]),
                block("fiat", "x", &[], &[]),
            ]
            .concat(),
        );

        // Act: the check that keeps going past a construction error.
        let diagnostics = check_blocks(&blocks);

        // Assert: describing the conflict reads the edges, so the reference
        // that became no edge is not asked for again.
        let messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "undefined reference `ghost`",
                "`x` is reachable on both sides: on the pro side as a supporter of the \
                 pro-side `root`, and on the con side as a defeater of the pro-side \
                 `root`",
            ]
        );
    }

    #[test]
    fn a_block_named_in_both_lists_of_one_block_is_on_both_sides() {
        // Arrange
        let blocks = blocks(
            &[
                block("objective", "root", &["x"], &["x"]),
                block("fiat", "x", &[], &[]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("the two lists are separate");

        // Act
        let diagnostics = graph.validate();

        // Assert
        assert_eq!(diagnostics.errors.len(), 1, "{diagnostics:?}");
        assert!(
            diagnostics.errors[0]
                .message
                .starts_with("`x` is reachable on both sides")
        );
        // The two edges make `root` one parent, not two.
        let x = graph.node("x").expect("x should exist");
        assert_eq!(ids(&graph, &graph.parents(x)), ["root"]);
    }

    #[test]
    fn a_supporter_in_one_list_and_a_defeater_in_another_may_be_on_one_side() {
        // Arrange: `answer` supports `root` directly, and defeats `doubt`,
        // a defeater of `root`: zero and two defeater edges, both even.
        let blocks = blocks(
            &[
                block("objective", "root", &["answer"], &["doubt"]),
                block("fiat", "doubt", &[], &["answer"]),
                block("fiat", "answer", &[], &[]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert_eq!(side_of(&graph, "answer"), Some(Side::Pro));
        assert_eq!(side_of(&graph, "doubt"), Some(Side::Con));
    }

    #[test]
    fn an_objective_listed_as_a_defeater_is_on_both_sides() {
        // Arrange: every objective is on the pro side to begin with.
        let blocks = blocks(
            &[
                block("objective", "root", &["a"], &["other"]),
                block("objective", "other", &["a"], &[]),
                block("fiat", "a", &[], &[]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: `a` follows from `other`, so only `other` is named.
        let messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "`other` is reachable on both sides: on the pro side as an objective, \
                 and on the con side as a defeater of the pro-side `root`"
            ]
        );
    }

    #[test]
    fn a_node_no_objective_reaches_has_no_side() {
        // Arrange
        let blocks = blocks(
            &[
                block("objective", "root", &["a"], &[]),
                block("fiat", "a", &[], &[]),
                block("fiat", "orphan", &[], &["a"]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert: the orphan's lists put nothing on a side.
        assert_eq!(side_of(&graph, "orphan"), None);
        assert_eq!(side_of(&graph, "a"), Some(Side::Pro));
        assert!(!diagnostics.has_errors(), "{diagnostics:?}");
        assert_eq!(diagnostics.warnings.len(), 1);
    }

    #[test]
    fn a_cycle_through_a_defeaters_edge_is_reported_with_its_path() {
        // Arrange: `a` and `b` argue against each other. Each has one side
        // by every path, so the cycle is the only thing wrong.
        let blocks = blocks(
            &[
                block("objective", "root", &["a"], &[]),
                block("fiat", "a", &[], &["b"]),
                block("fiat", "b", &[], &["a"]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert
        let messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(messages, ["dependency cycle: a → b → a"]);
        assert_eq!(graph.topological_order(), None);
    }

    #[test]
    fn a_cycle_over_both_kinds_of_edge_is_reported_and_validation_ends() {
        // Arrange: `a` lists `b` as a defeater and `b` lists `a` as a
        // supporter, so the cycle also leaves both on both sides.
        let blocks = blocks(
            &[
                block("objective", "root", &["a"], &[]),
                block("structure", "a", &["leaf"], &["b"]),
                block("structure", "b", &["a"], &[]),
                block("fiat", "leaf", &[], &[]),
            ]
            .concat(),
        );
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let diagnostics = graph.validate();

        // Assert
        let messages: Vec<&str> = diagnostics
            .errors
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert!(
            messages.contains(&"dependency cycle: a → b → a"),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.starts_with("`a` is reachable on both sides")),
            "{messages:?}"
        );
    }

    /// The sides `usable` answers for `ids`, in their order.
    fn usable_sides<'a>(usable: &UsableGraph<'_>, ids: &[&'a str]) -> Vec<(&'a str, Option<Side>)> {
        ids.iter().map(|&id| (id, usable.side(id))).collect()
    }

    #[test]
    fn a_usable_graph_without_errors_answers_the_sides_of_the_graph() {
        // Arrange
        let blocks = blocks(&argument_with_defeaters());
        let graph = Graph::build(&blocks).expect("graph should build");

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert
        assert!(usable.errors().is_empty(), "{:?}", usable.errors());
        assert_eq!(usable.graph().len(), graph.len());
        for node in graph.nodes() {
            assert_eq!(
                usable.side(graph.id(node)),
                graph.side(node),
                "{}",
                graph.id(node)
            );
        }
        assert_eq!(usable.side("nowhere"), None);
    }

    #[test]
    fn a_reference_to_nothing_takes_no_side_away() {
        // Arrange: `root` lists `ghost`, which no block defines, between
        // two entries that are defined.
        let blocks = blocks(
            &[
                block("objective", "root", &["claim", "ghost"], &["doubt"]),
                block("fiat", "claim", &[], &[]),
                block("fiat", "doubt", &[], &["phantom", "answer"]),
                block("fiat", "answer", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert: the errors are the ones `build` refuses the blocks for,
        // and every block keeps the side its defined entries give it.
        assert_eq!(
            usable.errors(),
            Graph::build(&blocks).expect_err("two references name nothing")
        );
        assert_eq!(usable.errors().len(), 2);
        assert_eq!(
            usable_sides(&usable, &["root", "claim", "doubt", "answer", "ghost"]),
            [
                ("root", Some(Side::Pro)),
                ("claim", Some(Side::Pro)),
                ("doubt", Some(Side::Con)),
                ("answer", Some(Side::Pro)),
                ("ghost", None),
            ]
        );
    }

    #[test]
    fn a_reference_repeated_in_one_list_takes_no_side_away() {
        // Arrange
        let blocks = blocks(
            &[
                block(
                    "objective",
                    "root",
                    &["claim", "claim"],
                    &["doubt", "doubt"],
                ),
                block("fiat", "claim", &[], &[]),
                block("fiat", "doubt", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert
        assert_eq!(usable.errors().len(), 2, "{:?}", usable.errors());
        assert_eq!(
            usable_sides(&usable, &["root", "claim", "doubt"]),
            [
                ("root", Some(Side::Pro)),
                ("claim", Some(Side::Pro)),
                ("doubt", Some(Side::Con)),
            ]
        );
    }

    #[test]
    fn the_lists_of_a_usable_graph_are_the_edges_it_was_built_with() {
        // Arrange: `root` repeats an entry in each list, names `ghost`,
        // which no block defines, and names `claim` in both lists.
        let blocks = blocks(
            &[
                block(
                    "objective",
                    "root",
                    &["claim", "ghost", "other", "claim"],
                    &["doubt", "doubt", "claim"],
                ),
                block("fiat", "claim", &[], &[]),
                block("fiat", "other", &[], &[]),
                block("fiat", "doubt", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);
        let graph = usable.graph();
        let root = graph.node("root").expect("root should exist");

        // Assert: each list without the entry that names nothing and
        // without repeats, the first entry kept, in declared order. The
        // two lists stay apart: `claim` is in both.
        assert_eq!(usable.errors().len(), 3, "{:?}", usable.errors());
        assert_eq!(ids(graph, &graph.children(root)), ["claim", "other"]);
        assert_eq!(ids(graph, &graph.defeaters(root)), ["doubt", "claim"]);
        let edges: Vec<(EdgeKind, &str)> = graph
            .edges(root)
            .into_iter()
            .map(|edge| (edge.kind, graph.id(edge.target)))
            .collect();
        assert_eq!(
            edges,
            [
                (EdgeKind::Supporter, "claim"),
                (EdgeKind::Supporter, "other"),
                (EdgeKind::Defeater, "doubt"),
                (EdgeKind::Defeater, "claim"),
            ]
        );
        let claim = graph.node("claim").expect("claim should exist");
        assert_eq!(ids(graph, &graph.parents(claim)), ["root"]);
    }

    #[test]
    fn a_block_no_objective_reaches_has_no_side_in_a_usable_graph() {
        // Arrange: a graph with an error, in which nothing lists `orphan`
        // and only the unlisted `apart` lists `under`.
        let blocks = blocks(
            &[
                block("objective", "root", &["claim", "ghost"], &[]),
                block("fiat", "claim", &[], &[]),
                block("fiat", "orphan", &[], &[]),
                block("structure", "apart", &["under"], &[]),
                block("fiat", "under", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert
        assert_eq!(usable.errors().len(), 1, "{:?}", usable.errors());
        assert_eq!(
            usable_sides(&usable, &["root", "claim", "orphan", "apart", "under"]),
            [
                ("root", Some(Side::Pro)),
                ("claim", Some(Side::Pro)),
                ("orphan", None),
                ("apart", None),
                ("under", None),
            ]
        );
    }

    #[test]
    fn a_block_reached_on_both_sides_has_no_side_in_a_usable_graph() {
        // Arrange: `shared` supports `root`, on the pro side, and `doubt`,
        // on the con side. `twin` is defined twice and lists nothing, so
        // `shared` is below no definition of a duplicated id.
        let blocks = blocks(
            &[
                block("objective", "root", &["shared", "twin"], &["doubt"]),
                block("structure", "doubt", &["shared"], &[]),
                block("fiat", "shared", &[], &[]),
                block("fiat", "twin", &[], &[]),
                block("fiat", "twin", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert: the blocks around `shared` have their sides.
        assert_eq!(usable.errors().len(), 1, "{:?}", usable.errors());
        assert_eq!(
            usable_sides(&usable, &["root", "doubt", "shared", "twin"]),
            [
                ("root", Some(Side::Pro)),
                ("doubt", Some(Side::Con)),
                ("shared", None),
                ("twin", None),
            ]
        );
    }

    #[test]
    fn a_duplicated_id_has_no_side_and_leaves_the_blocks_beside_it_theirs() {
        // Arrange: `twin` is defined twice and lists nothing.
        let blocks = blocks(
            &[
                block("objective", "root", &["claim", "twin"], &["doubt"]),
                block("fiat", "claim", &[], &[]),
                block("fiat", "twin", &[], &[]),
                block("fiat", "twin", &[], &[]),
                block("fiat", "doubt", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert: the first definition is the node, which the graph puts on
        // the pro side; the usable graph does not say which block is meant.
        assert_eq!(
            usable.errors(),
            Graph::build(&blocks).expect_err("an id is defined twice")
        );
        let twin = usable.graph().node("twin").expect("the id has a node");
        assert_eq!(usable.graph().side(twin), Some(Side::Pro));
        assert_eq!(
            usable_sides(&usable, &["root", "claim", "twin", "doubt"]),
            [
                ("root", Some(Side::Pro)),
                ("claim", Some(Side::Pro)),
                ("twin", None),
                ("doubt", Some(Side::Con)),
            ]
        );
    }

    #[test]
    fn a_block_below_any_definition_of_a_duplicated_id_has_no_side() {
        // Arrange: `mid` is defined twice. The first definition leads to
        // `first` and, below it, `deep`. The second lists `second`, and as
        // a defeater `shared`, which `root` lists as a supporter: with the
        // second definition kept, `shared` would be on both sides.
        let blocks = blocks(
            &[
                block("objective", "root", &["mid", "shared", "kept"], &["doubt"]),
                block("structure", "mid", &["first"], &[]),
                block("structure", "mid", &["second"], &["shared"]),
                block("structure", "first", &["deep"], &[]),
                block("fiat", "deep", &[], &[]),
                block("fiat", "second", &[], &[]),
                block("fiat", "shared", &[], &[]),
                block("fiat", "kept", &[], &[]),
                block("fiat", "doubt", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert: the graph itself follows the first definition.
        let graph_side = |id: &str| {
            let node = usable.graph().node(id).expect("the block exists");
            usable.graph().side(node)
        };
        assert_eq!(graph_side("first"), Some(Side::Pro));
        assert_eq!(graph_side("shared"), Some(Side::Pro));
        assert_eq!(graph_side("second"), None);
        // Nothing below either definition has a side; what no definition
        // leads to keeps its own.
        assert_eq!(
            usable_sides(
                &usable,
                &[
                    "root", "mid", "first", "deep", "second", "shared", "kept", "doubt"
                ]
            ),
            [
                ("root", Some(Side::Pro)),
                ("mid", None),
                ("first", None),
                ("deep", None),
                ("second", None),
                ("shared", None),
                ("kept", Some(Side::Pro)),
                ("doubt", Some(Side::Con)),
            ]
        );
    }

    #[test]
    fn a_duplicated_objective_leaves_no_side_below_it() {
        // Arrange: the second `root` lists what the first does not.
        let blocks = blocks(
            &[
                block("objective", "root", &["claim"], &[]),
                block("objective", "root", &["claim"], &["other"]),
                block("fiat", "claim", &[], &[]),
                block("fiat", "other", &[], &[]),
                block("objective", "apart", &["own"], &[]),
                block("fiat", "own", &[], &[]),
            ]
            .concat(),
        );

        // Act
        let usable = Graph::build_usable(&blocks);

        // Assert: the objective that is defined once keeps its argument.
        assert_eq!(
            usable_sides(&usable, &["root", "claim", "other", "apart", "own"]),
            [
                ("root", None),
                ("claim", None),
                ("other", None),
                ("apart", Some(Side::Pro)),
                ("own", Some(Side::Pro)),
            ]
        );
    }
}

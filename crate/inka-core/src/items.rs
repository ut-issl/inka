//! Items: the terms, figures and tables of an argument, which a description
//! refers to with `{@id}`.
//!
//! An item is not a node. This module is everything the project does with
//! one beside parsing and printing it: resolving the references of every
//! description and every item body and expanding them with the values
//! ([`render`]), refusing a cycle of references between items ([`cycles`]),
//! reading and checking the image of every figure ([`load_images`]), warning
//! of an item nothing refers to ([`unused`]), and answering which items a
//! description reaches ([`Items::reached`]).
//!
//! Everything but the warning is found while the project loads, as an
//! undefined `{$var}` is: a description that refers to nothing cannot be
//! rendered, and a figure without its image cannot be shown or hashed.

mod image;
mod svg;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::ast::{Block, Description, Item, ItemKind, namespace_of, qualified};
use crate::interpolate::{Named, RenderedDescription, interpolate_with_items};
use crate::source::{Error, Span, Warning};
use crate::storage::ReadText;

pub use image::{Image, ImageType, MAX_IMAGE_BYTES, project_path, shown_as};

/// The items of a project by their full id, and the walk that finds the
/// items a description reaches.
#[derive(Debug, Clone)]
pub struct Items<'p> {
    by_id: HashMap<&'p str, &'p Item<RenderedDescription>>,
}

impl<'p> Items<'p> {
    /// Indexes the items of a loaded project ([`crate::project::Project::items`]).
    #[must_use]
    pub fn new(items: &'p [Item<RenderedDescription>]) -> Self {
        Self {
            by_id: items
                .iter()
                .map(|item| (item.id.value.as_str(), item))
                .collect(),
        }
    }

    /// The item with the full id `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&'p Item<RenderedDescription>> {
        self.by_id.get(id).copied()
    }

    /// Every item `description` reaches, once each: those it refers to and,
    /// transitively, those the bodies of these items refer to, in the order
    /// a walk first meets them — the references of the description in order,
    /// each followed, depth first, by the references of the item's body, an
    /// item already met being passed over.
    ///
    /// The position of an item in the answer is its number in the table the
    /// view hash writes. `description` is the description of a node or the
    /// body of an item.
    #[must_use]
    pub fn reached(
        &self,
        description: &'p RenderedDescription,
    ) -> Vec<&'p Item<RenderedDescription>> {
        walk(description.references(), |id| {
            self.get(id).map(|item| (item, item.body.references()))
        })
    }
}

/// The walk that numbers the items a description reaches: from `references`,
/// the ids its text refers to in order, each item followed, depth first, by
/// the references of its own body, an item already met being passed over.
/// `item` answers an id with the item and the references of its body; an id
/// it does not know is passed over.
///
/// The one walk of the project's items ([`Items::reached`]) and of the
/// items of a view ([`crate::view::ArgumentView::reached`]), so the two
/// number alike.
pub fn walk<'a, T>(
    references: &'a [String],
    item: impl Fn(&str) -> Option<(&'a T, &'a [String])>,
) -> Vec<&'a T> {
    let mut met: HashSet<&str> = HashSet::new();
    let mut order = Vec::new();
    let mut pending = vec![references.iter()];
    while let Some(references) = pending.last_mut() {
        let Some(id) = references.next() else {
            pending.pop();
            continue;
        };
        if !met.contains(id.as_str())
            && let Some((found, inner)) = item(id)
        {
            met.insert(id);
            order.push(found);
            pending.push(inner.iter());
        }
    }
    order
}

/// Renders every description and every item body: each `{$var}` becomes its
/// value and each `{@id}` the display name of its item, in one pass.
///
/// Returns the rendered blocks and items — those whose text rendered — and
/// every error: an id that both a node and an item define, or two items; an
/// undefined value; a `{@id}` that names no item, or names a node. The
/// caller refuses the project when there is one.
pub(crate) fn render(
    blocks: Vec<Block>,
    items: Vec<Item>,
    values: &HashMap<String, String>,
) -> (
    Vec<Block<RenderedDescription>>,
    Vec<Item<RenderedDescription>>,
    Vec<Error>,
) {
    let mut errors = duplicate_ids(&blocks, &items);

    let (descriptions, bodies) = {
        let named = names(&blocks, &items);
        let render_in =
            |id: &str, description| render_text(description, namespace_of(id), values, &named);
        let descriptions: Vec<_> = blocks
            .iter()
            .map(|block| {
                let common = block.common();
                render_in(&common.id.value, &common.description)
            })
            .collect();
        let bodies: Vec<_> = items
            .iter()
            .map(|item| render_in(&item.id.value, &item.body))
            .collect();
        (descriptions, bodies)
    };

    let mut rendered_blocks = Vec::with_capacity(blocks.len());
    for (block, description) in blocks.into_iter().zip(descriptions) {
        match description {
            Ok(description) => rendered_blocks.push(block.with_description(description)),
            Err(found) => errors.extend(found),
        }
    }
    let mut rendered_items = Vec::with_capacity(items.len());
    for (item, body) in items.into_iter().zip(bodies) {
        match body {
            Ok(body) => rendered_items.push(item.with_body(body)),
            Err(found) => errors.extend(found),
        }
    }
    (rendered_blocks, rendered_items, errors)
}

/// What each id of `blocks` and `items` names: an item, with its display
/// name, or a node. The first definition of an id is the one a reference
/// means, as it is for the graph; a second one is an error of its own.
pub(crate) fn names<'a>(blocks: &'a [Block], items: &'a [Item]) -> HashMap<&'a str, Named<'a>> {
    let mut named: HashMap<&str, Named<'_>> = HashMap::new();
    for (_, id, item) in definitions(blocks, items) {
        named.entry(id).or_insert(match item {
            Some(item) => Named::Item {
                id,
                name: &item.name.value,
            },
            None => Named::Node,
        });
    }
    named
}

/// Renders `description`, a text of a block or an item in `namespace`:
/// each `{$var}` becomes its value and each `{@id}` the display name of the
/// item `named` has for it, the id read in the namespace as a list entry is.
pub(crate) fn render_text(
    description: &Description,
    namespace: &str,
    values: &HashMap<String, String>,
    named: &HashMap<&str, Named<'_>>,
) -> Result<RenderedDescription, Vec<Error>> {
    interpolate_with_items(description, values, &|reference| {
        named
            .get(qualified(namespace, reference).as_str())
            .copied()
            .unwrap_or(Named::Nothing)
    })
}

/// Every definition of an id, of a block or of an item, in the order of the
/// files and of the text: where the id is written, the id, and the item when
/// it is one.
fn definitions<'a>(
    blocks: &'a [Block],
    items: &'a [Item],
) -> Vec<(Span, &'a str, Option<&'a Item>)> {
    let mut all: Vec<(Span, &str, Option<&Item>)> = blocks
        .iter()
        .map(|block| {
            let id = &block.common().id;
            (id.span, id.value.as_str(), None)
        })
        .chain(
            items
                .iter()
                .map(|item| (item.id.span, item.id.value.as_str(), Some(item))),
        )
        .collect();
    all.sort_by_key(|(span, _, _)| (span.file_id, span.start));
    all
}

/// The duplicate-id error for every id an item shares: with a node, or with
/// another item. It is the error of the graph for two nodes of one id, at
/// every definition after the first. Two nodes of one id that no item
/// shares are left to the graph, which reports them.
fn duplicate_ids(blocks: &[Block], items: &[Item]) -> Vec<Error> {
    let of_items: HashSet<&str> = items.iter().map(|item| item.id.value.as_str()).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    definitions(blocks, items)
        .into_iter()
        .filter(|(_, id, _)| !seen.insert(id) && of_items.contains(id))
        .map(|(span, id, _)| Error::new(span, format!("duplicate id `{id}`")))
        .collect()
}

/// An error for each cycle of references between items: an item whose body
/// refers to itself, or to an item whose body leads back to it.
///
/// One cycle is reported for each group of items that reach one another, at
/// the id of its first item in id order, with the full path.
pub(crate) fn cycles(items: &[Item<RenderedDescription>]) -> Vec<Error> {
    let mut sorted: Vec<&Item<RenderedDescription>> = items.iter().collect();
    sorted.sort_by(|a, b| a.id.value.cmp(&b.id.value));
    let index: HashMap<&str, usize> = sorted
        .iter()
        .enumerate()
        .map(|(position, item)| (item.id.value.as_str(), position))
        .collect();
    let mut graph = petgraph::graph::DiGraph::<(), ()>::with_capacity(sorted.len(), 0);
    let nodes: Vec<_> = sorted.iter().map(|_| graph.add_node(())).collect();
    for (from, item) in sorted.iter().enumerate() {
        let mut targets: Vec<usize> = item
            .body
            .references()
            .iter()
            .filter_map(|id| index.get(id.as_str()).copied())
            .collect();
        targets.sort_unstable();
        targets.dedup();
        for to in targets {
            graph.add_edge(nodes[from], nodes[to], ());
        }
    }

    let mut found: Vec<Vec<usize>> = petgraph::algo::tarjan_scc(&graph)
        .into_iter()
        .filter_map(|component| cycle_within(&graph, &component))
        .collect();
    found.sort_unstable();
    found
        .into_iter()
        .map(|cycle| {
            let path = cycle
                .iter()
                .chain(cycle.first())
                .map(|&position| sorted[position].id.value.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            Error::new(
                sorted[cycle[0]].id.span,
                format!("cycle of references between items: {path}"),
            )
        })
        .collect()
}

/// A cycle inside one strongly connected component, from its smallest node,
/// or `None` when the component is one node that does not refer to itself.
fn cycle_within(
    graph: &petgraph::graph::DiGraph<(), ()>,
    component: &[petgraph::graph::NodeIndex],
) -> Option<Vec<usize>> {
    let start = *component.iter().min()?;
    if component.len() == 1 && graph.find_edge(start, start).is_none() {
        return None;
    }
    let members: HashSet<_> = component.iter().copied().collect();
    let neighbors = |node| {
        // Sorted descending, so that popping from the back visits the
        // smallest first.
        let mut neighbors: Vec<_> = graph
            .neighbors(node)
            .filter(|neighbor| members.contains(neighbor))
            .collect();
        neighbors.sort_unstable_by(|a, b| b.cmp(a));
        neighbors
    };
    // A depth-first walk inside the component. Every node of it reaches
    // `start`, and each neighbor of a node is looked at while the node is
    // on the stack, so the walk closes the cycle before the stack empties.
    let mut visited = HashSet::from([start]);
    let mut stack = vec![(start, neighbors(start))];
    while let Some((_, pending)) = stack.last_mut() {
        match pending.pop() {
            None => {
                stack.pop();
            }
            Some(next) if next == start => {
                return Some(stack.iter().map(|(node, _)| node.index()).collect());
            }
            Some(next) => {
                if visited.insert(next) {
                    stack.push((next, neighbors(next)));
                }
            }
        }
    }
    None
}

/// Reads the image of every figure of the project at `project_dir` and
/// checks it: by the full id of its figure, each image that may be shown,
/// and an error for each that may not — a file that is missing, lies outside
/// the project, is no PNG, JPEG, SVG or WebP by its name and its first bytes
/// together, is larger than [`MAX_IMAGE_BYTES`], or is an SVG that could run
/// script or reach outside the file.
pub(crate) fn load_images<D>(
    project_dir: &Path,
    reader: &dyn ReadText,
    items: &[Item<D>],
) -> (BTreeMap<String, Image>, Vec<Error>) {
    let mut images = BTreeMap::new();
    let mut errors = Vec::new();
    for item in items {
        let ItemKind::Figure(file) = &item.kind else {
            continue;
        };
        match image::load(project_dir, reader, &file.path.value) {
            Ok(image) => {
                images.insert(item.id.value.clone(), image);
            }
            Err(problems) => errors.extend(
                problems
                    .into_iter()
                    .map(|problem| Error::new(file.path.span, problem)),
            ),
        }
    }
    (images, errors)
}

/// The image files the figures of the argument files `sources` name, each
/// source being the bytes of one `*.inka` file: by their path from the
/// project root, written with `/`, sorted, each once — the `file:` of every
/// `figure`, resolved by name.
///
/// This is what a caller that hands the core a project file by file reads
/// beside the argument files — from a commit of the history, from a listing
/// of a branch — so that the core can check each image. A path that leads
/// outside the project is left out, and so are the figures of a source that
/// is not UTF-8 or does not lex: loading the project says what is wrong
/// with them. Whether a file is there is not looked at.
#[must_use]
pub fn figure_files<'a>(sources: impl IntoIterator<Item = &'a [u8]>) -> Vec<String> {
    let mut source_map = crate::source::SourceMap::new();
    let file_id = source_map.add_file(std::path::PathBuf::new(), String::new());
    let mut paths = std::collections::BTreeSet::new();
    for text in sources {
        let Ok(text) = std::str::from_utf8(text) else {
            continue;
        };
        let Ok(tokens) = crate::lexer::Lexer::new(file_id, text).lex() else {
            continue;
        };
        for item in crate::parser::parse(file_id, &tokens).items {
            if let ItemKind::Figure(file) = &item.kind {
                let image = project_path(&file.path.value);
                if !image.is_empty() {
                    paths.insert(image);
                }
            }
        }
    }
    paths.into_iter().collect()
}

/// A warning for each item nothing refers to: no description of a node and
/// no body of an item names it with `{@id}`.
#[must_use]
pub fn unused(
    blocks: &[Block<RenderedDescription>],
    items: &[Item<RenderedDescription>],
) -> Vec<Warning> {
    let referred: HashSet<&str> = blocks
        .iter()
        .flat_map(|block| block.common().description.references())
        .chain(items.iter().flat_map(|item| item.body.references()))
        .map(String::as_str)
        .collect();
    items
        .iter()
        .filter(|item| !referred.contains(item.id.value.as_str()))
        .map(|item| {
            Warning::new(
                item.id.span,
                format!(
                    "{} `{id}` is not referred to: no description and no item names it with \
                     `{{@{id}}}`",
                    item.kind.keyword(),
                    id = item.id.value
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;

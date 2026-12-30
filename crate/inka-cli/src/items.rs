//! The `inka items` command: every term, figure and table of the argument,
//! each with the nodes that refer to it.
//!
//! An item is no node, so no other command lists one for itself: `inka
//! review` shows an item with a target that reaches it, and `inka export`
//! carries the items beside the graph. This is the listing: which items the
//! argument defines, and what would be asked for again if one changed — the
//! nodes whose description refers to it, and those that reach it only
//! through the body of another item.
//!
//! The same listing is written for a person and, with `--json`, as one JSON
//! document:
//!
//! ```json
//! {
//!   "items": [
//!     { "kind": "figure", "id": "aocs::layout", "name": "Figure 1",
//!       "tags": [], "body": "…", "comment": null,
//!       "figure": { "file": "figures/layout.svg", "media_type": "image/svg+xml",
//!                   "digest": "sha256:…" },
//!       "references": ["budget"],
//!       "referred_by": ["wheels"], "reached_by": ["root"],
//!       "referred_by_items": ["rw"] }
//!   ]
//! }
//! ```
//!
//! Items come in id order. `references` are the items the body refers to,
//! each once, in the order it first names them. `referred_by` are the nodes
//! whose description refers to the item, and `reached_by` those that reach
//! it through other items and do not refer to it themselves, both in id
//! order. `referred_by_items` are the items whose body refers to the item,
//! in id order. The three name every node and item of the argument that
//! refers to it, also an item the listing was narrowed past. `figure` is
//! `null` on a term and a table. An item nothing refers to is listed with
//! the three lists empty: that it is not used is a warning of `inka check`.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, Write};
use std::path::Path;

use inka_core::view::{ArgumentView, ItemKind, ViewItem};
use serde::Serialize;

use crate::check::Outcome;
use crate::eval::carries;
use crate::load::load_view;
use crate::review::Screen;

/// What `inka items` lists and how.
#[derive(Debug, Clone, Copy)]
pub struct Shape<'a> {
    /// Write JSON instead of the listing for a person.
    pub json: bool,
    /// List only the items of these kinds; every kind when empty.
    pub kinds: &'a [ItemKind],
    /// List only the items that carry every one of these tags, each written
    /// with or without its `#`.
    pub tags: &'a [String],
}

/// The listing as a document.
#[derive(Debug, Serialize)]
struct Listing<'v> {
    items: Vec<Listed<'v>>,
}

/// One item with the nodes that refer to it.
#[derive(Debug, Serialize)]
struct Listed<'v> {
    kind: ItemKind,
    id: &'v str,
    name: &'v str,
    tags: &'v [String],
    body: &'v str,
    comment: Option<&'v str>,
    figure: Option<Figure<'v>>,
    /// The items the body refers to, each once, in the order it first
    /// names them.
    references: Vec<&'v str>,
    /// The nodes whose description refers to the item, in id order.
    referred_by: Vec<&'v str>,
    /// The nodes that reach the item through other items only, in id order.
    reached_by: Vec<&'v str>,
    /// The items whose body refers to the item, in id order: every one of
    /// the argument, also one the listing leaves out.
    referred_by_items: Vec<&'v str>,
}

/// The image of a figure.
#[derive(Debug, Serialize)]
struct Figure<'v> {
    /// The path of the file from the project root, written with `/`.
    file: &'v str,
    media_type: &'v str,
    /// The SHA-256 of the bytes of the file, as `sha256:<hex>`.
    digest: String,
}

/// The ids of `references`, each once, in the order they first stand.
fn distinct(references: &[String]) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    references
        .iter()
        .map(String::as_str)
        .filter(|id| seen.insert(*id))
        .collect()
}

/// What refers to each item of a view, by the id of the item: made once for
/// a listing, with one walk for each node, whatever the listing leaves out.
#[derive(Default)]
struct Referrers<'v> {
    /// The nodes whose description refers to the item, in id order.
    direct: HashMap<&'v str, Vec<&'v str>>,
    /// The nodes that reach the item through other items only, in id order.
    through: HashMap<&'v str, Vec<&'v str>>,
    /// The items whose body refers to the item, in id order.
    items: HashMap<&'v str, Vec<&'v str>>,
}

impl<'v> Referrers<'v> {
    fn of(view: &'v ArgumentView) -> Self {
        let mut referrers = Self::default();
        // The nodes come in id order, and so does each list.
        for node in &view.nodes {
            let direct: BTreeSet<&str> = node.references.iter().map(String::as_str).collect();
            for reached in view.reached(&node.references) {
                let lists = if direct.contains(reached.id.as_str()) {
                    &mut referrers.direct
                } else {
                    &mut referrers.through
                };
                lists.entry(&reached.id).or_default().push(&node.id);
            }
        }
        // The items come in id order too.
        for item in &view.items {
            for target in distinct(&item.references) {
                referrers.items.entry(target).or_default().push(&item.id);
            }
        }
        referrers
    }
}

/// Every item of `view` that `shape` asks for, in id order, each with the
/// nodes that refer to it, those that reach it through other items, and the
/// items whose body refers to it. What refers to an item is not narrowed
/// with the listing.
fn listing<'v>(view: &'v ArgumentView, shape: &Shape<'_>) -> Listing<'v> {
    let referrers = Referrers::of(view);
    let of = |lists: &HashMap<&'v str, Vec<&'v str>>, id: &str| -> Vec<&'v str> {
        lists.get(id).cloned().unwrap_or_default()
    };
    let listed = |item: &'v ViewItem| Listed {
        kind: item.kind,
        id: &item.id,
        name: &item.name,
        tags: &item.tags,
        body: &item.body,
        comment: item.comment.as_deref(),
        figure: item.figure.as_ref().map(|figure| Figure {
            file: &figure.path,
            media_type: &figure.media_type,
            digest: figure.digest.to_string(),
        }),
        references: distinct(&item.references),
        referred_by: of(&referrers.direct, &item.id),
        reached_by: of(&referrers.through, &item.id),
        referred_by_items: of(&referrers.items, &item.id),
    };
    Listing {
        items: view
            .items
            .iter()
            .filter(|item| shape.kinds.is_empty() || shape.kinds.contains(&item.kind))
            .filter(|item| carries(&item.tags, shape.tags))
            .map(listed)
            .collect(),
    }
}

/// `text` as the listing prints it: each character no surface draws as
/// written as its stand-in ([`Screen::shown`]), in no style, since the
/// listing carries none.
fn shown(text: &str) -> String {
    Screen {
        color: false,
        width: Screen::DEFAULT_WIDTH,
    }
    .shown(text)
}

/// The listing for a person: each item on a line of its own — its kind, its
/// id, its tags and its display name — and under it the file of a figure,
/// the nodes that refer to it, those that reach it through other items, and
/// the items whose body refers to it.
fn write_listing(listing: &Listing<'_>, out: &mut impl Write) -> io::Result<()> {
    for item in &listing.items {
        let tags: Vec<String> = item
            .tags
            .iter()
            .map(|tag| format!(" #{}", shown(tag)))
            .collect();
        let tags = tags.concat();
        writeln!(
            out,
            "{} {}{tags}  \"{}\"",
            item.kind.name(),
            shown(item.id),
            shown(item.name)
        )?;
        if let Some(figure) = &item.figure {
            writeln!(
                out,
                "  file: {} ({})",
                shown(figure.file),
                figure.media_type
            )?;
        }
        let named = |ids: &[&str]| -> String {
            ids.iter()
                .map(|id| shown(id))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if item.referred_by.is_empty() && item.reached_by.is_empty() {
            writeln!(out, "  referred to by no node")?;
        }
        if !item.referred_by.is_empty() {
            writeln!(out, "  referred to by: {}", named(&item.referred_by))?;
        }
        if !item.reached_by.is_empty() {
            writeln!(
                out,
                "  reached through other items by: {}",
                named(&item.reached_by)
            )?;
        }
        if !item.referred_by_items.is_empty() {
            writeln!(
                out,
                "  referred to in the items: {}",
                named(&item.referred_by_items)
            )?;
        }
    }
    Ok(())
}

/// Runs `inka items` against `project_dir`, writing the listing to `out`
/// and any findings to `err`.
///
/// Nothing is written to `out` unless the project loads: a project that
/// does not is reported as every command that loads one reports it.
///
/// # Errors
///
/// Propagates any I/O error from writing to `out` or `err`.
pub fn run(
    project_dir: &Path,
    shape: &Shape<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    let Some(view) = load_view(project_dir, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let listing = listing(&view, shape);
    if shape.json {
        let mut json = serde_json::to_string_pretty(&listing).map_err(io::Error::other)?;
        json.push('\n');
        out.write_all(json.as_bytes())?;
    } else {
        write_listing(&listing, out)?;
    }
    Ok(Outcome::Ok)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use inka_core::view::{Mode, NodeComments, ViewNode};

    use super::*;

    fn node(id: String, references: Vec<String>) -> ViewNode {
        ViewNode {
            id,
            mode: Mode::Fiat,
            namespace: String::new(),
            file: String::new(),
            description: String::new(),
            tags: Vec::new(),
            evidence: None,
            deadline: None,
            children: Vec::new(),
            defeaters: Vec::new(),
            side: None,
            comments: NodeComments::default(),
            references,
        }
    }

    fn term(id: String, references: Vec<String>) -> ViewItem {
        ViewItem {
            id,
            kind: ItemKind::Term,
            name: String::new(),
            body: String::new(),
            comment: None,
            tags: Vec::new(),
            figure: None,
            references,
        }
    }

    /// A view of `count` nodes and `count` items: node `n` refers to item
    /// `n`, and each item refers to the next, in runs of ten.
    fn view_of(count: usize) -> ArgumentView {
        let name = |kind: &str, number: usize| format!("{kind}{number:06}");
        ArgumentView {
            nodes: (0..count)
                .map(|number| node(name("n", number), vec![name("i", number)]))
                .collect(),
            edges: Vec::new(),
            roots: Vec::new(),
            declared_at: BTreeMap::new(),
            items: (0..count)
                .map(|number| {
                    let next = (number % 10 != 9 && number + 1 < count)
                        .then(|| name("i", number + 1))
                        .into_iter()
                        .collect();
                    term(name("i", number), next)
                })
                .collect(),
        }
    }

    const ALL: Shape<'static> = Shape {
        json: true,
        kinds: &[],
        tags: &[],
    };

    #[test]
    fn the_listing_names_what_refers_to_each_item_directly_through_items_and_in_a_body() {
        // Arrange: the items 0 to 9 form one run.
        let view = view_of(20);

        // Act
        let listing = listing(&view, &ALL);

        // Assert: item 2 is named by node 2, reached by the nodes 0 and 1
        // through the items before it, and named in the body of item 1.
        let third = &listing.items[2];
        assert_eq!(third.id, "i000002");
        assert_eq!(third.referred_by, ["n000002"]);
        assert_eq!(third.reached_by, ["n000000", "n000001"]);
        assert_eq!(third.referred_by_items, ["i000001"]);
        assert_eq!(third.references, ["i000003"]);
        // The first item of a run is named by its node alone.
        let eleventh = &listing.items[10];
        assert_eq!(eleventh.referred_by, ["n000010"]);
        assert!(eleventh.reached_by.is_empty() && eleventh.referred_by_items.is_empty());
    }

    #[test]
    fn the_listing_of_many_items_walks_from_each_node_once() {
        // Arrange: 3,000 nodes and 3,000 items. Walking from every node for
        // every item, with every reference looked up through the items in
        // turn, is some 10^11 steps; one walk for each node is some 10^7.
        let view = view_of(3_000);
        let started = std::time::Instant::now();

        // Act
        let listing = listing(&view, &ALL);

        // Assert
        assert_eq!(listing.items.len(), 3_000);
        assert_eq!(listing.items[2_999].referred_by, ["n002999"]);
        assert_eq!(listing.items[2_999].reached_by.len(), 9);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "took {:?}",
            started.elapsed()
        );
    }
}

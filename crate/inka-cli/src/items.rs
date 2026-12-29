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
//!       "referred_by": ["wheels"], "reached_by": ["root"] }
//!   ]
//! }
//! ```
//!
//! Items come in id order. `references` are the items the body refers to,
//! each once, in the order it first names them. `referred_by` are the nodes
//! whose description refers to the item, and `reached_by` those that reach
//! it through other items and do not refer to it themselves, both in id
//! order. `figure` is `null` on a term and a table. An item nothing refers
//! to is listed with both lists empty: that it is not used is a warning of
//! `inka check`.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::Path;

use inka_core::view::{ArgumentView, ItemKind, ViewItem};
use serde::Serialize;

use crate::check::Outcome;
use crate::eval::carries;
use crate::load::load_view;
use crate::review::sanitize;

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

/// Every item of `view` that `shape` asks for, in id order, each with the
/// nodes that refer to it and those that reach it through other items.
fn listing<'v>(view: &'v ArgumentView, shape: &Shape<'_>) -> Listing<'v> {
    let listed = |item: &'v ViewItem| {
        let mut referred_by = Vec::new();
        let mut reached_by = Vec::new();
        // The nodes come in id order, and so do the two lists.
        for node in &view.nodes {
            if node.references.contains(&item.id) {
                referred_by.push(node.id.as_str());
            } else if view
                .reached(&node.references)
                .iter()
                .any(|reached| reached.id == item.id)
            {
                reached_by.push(node.id.as_str());
            }
        }
        Listed {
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
            referred_by,
            reached_by,
        }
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

/// The listing for a person: each item on a line of its own — its kind, its
/// id, its tags and its display name — and under it the file of a figure,
/// the nodes that refer to it, those that reach it through other items, and
/// the items whose body refers to it.
fn write_listing(
    view: &ArgumentView,
    listing: &Listing<'_>,
    out: &mut impl Write,
) -> io::Result<()> {
    for item in &listing.items {
        let tags: Vec<String> = item
            .tags
            .iter()
            .map(|tag| format!(" #{}", sanitize(tag)))
            .collect();
        let tags = tags.concat();
        writeln!(
            out,
            "{} {}{tags}  \"{}\"",
            item.kind.name(),
            sanitize(item.id),
            sanitize(item.name)
        )?;
        if let Some(figure) = &item.figure {
            writeln!(
                out,
                "  file: {} ({})",
                sanitize(figure.file),
                figure.media_type
            )?;
        }
        let named = |ids: &[&str]| -> String {
            ids.iter()
                .map(|id| sanitize(id))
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
        // Which bodies name the item: every item of the argument is asked,
        // whatever the listing leaves out.
        let within: Vec<&str> = view
            .items
            .iter()
            .filter(|other| other.references.iter().any(|id| id == item.id))
            .map(|other| other.id.as_str())
            .collect();
        if !within.is_empty() {
            writeln!(out, "  referred to in the items: {}", named(&within))?;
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
        write_listing(&view, &listing, out)?;
    }
    Ok(Outcome::Ok)
}

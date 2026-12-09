//! Inlay hints, of two kinds.
//!
//! Each `supporters:` or `defeaters:` entry carries the first line of the
//! contract of the block it names, so an argument reads in place instead of
//! one jump per name. When the label does not show the whole contract, a
//! Markdown tooltip does.
//!
//! Each block carries its side before its keyword, `(pro)` or `(con)`: the
//! side follows from the graph and is written nowhere in the source. The
//! core decides it ([`Graph::build_usable`]); nothing here walks an edge.
//!
//! VS Code caps the *combined* label length of every hint on one line
//! (`editor.inlayHints.maximumLength`, 43 by default) and drops the hints past
//! the cap, so a `supporters:` line naming several blocks would show only the
//! first. The bundled extension lifts that cap for inka files; other clients
//! get the same per-hint labels and their own line policy.

use lsp_types::{InlayHint, InlayHintLabel, InlayHintTooltip, MarkupContent, MarkupKind};

use inka_core::graph::Graph;
use inka_core::normalize;
use inka_core::project::Project;
use inka_core::source::FileId;

use crate::{navigate, position};

/// Longest hint label, in characters; a longer first line ends in `…`.
const LABEL_BUDGET: usize = 48;

/// The hints for `file` whose anchors lie inside the `[start, end]` byte
/// range — the visible range the client asked about.
///
/// A reference without exactly one definition gets no hint: a dangling name
/// has nothing to say, and a duplicated one would attribute one block's words
/// to the other.
pub fn hints(project: &Project, file: FileId, start: usize, end: usize) -> Vec<InlayHint> {
    let Some(source) = project.source_map.file(file) else {
        return Vec::new();
    };
    let mut found = sides(project, file, start, end);
    for block in &project.blocks {
        for child in block.references().map(|entry| &entry.id) {
            if child.span.file_id != file || child.span.end < start || child.span.start > end {
                continue;
            }
            let definitions = navigate::definitions(project, &child.value);
            let [definition] = definitions.as_slice() else {
                continue;
            };
            let description = normalize::description(definition.common().description.rendered());
            let Some(label) = description
                .lines()
                .next()
                .filter(|line| !line.is_empty())
                .map(truncate)
            else {
                continue;
            };
            let tooltip = tooltip(&label, description);
            found.push(InlayHint {
                position: position::position(source, child.span.end),
                label: InlayHintLabel::String(label),
                kind: None,
                text_edits: None,
                tooltip,
                padding_left: Some(true),
                padding_right: None,
                data: None,
            });
        }
    }
    found
}

/// The side of every block defined in `file` whose keyword lies inside the
/// `[start, end]` byte range, as a hint before the keyword.
///
/// A block the graph gives no side gets no hint: one reachable on both
/// sides, which `check` rejects, and one no objective reaches.
///
/// While the graph does not build — a duplicated id or a reference to
/// nothing, which diagnostics report — the hints are the sides the errors
/// leave certain, as the core answers them ([`UsableGraph::side`]): a
/// reference to nothing takes no hint away, and a duplicated id takes it
/// from every definition of the id and from every block below one of them.
///
/// Only a project whose format has `defeaters:` is hinted: without the
/// list every block an objective reaches is on the pro side.
///
/// [`UsableGraph::side`]: inka_core::graph::UsableGraph::side
fn sides(project: &Project, file: FileId, start: usize, end: usize) -> Vec<InlayHint> {
    if !project.format().has_defeaters() {
        return Vec::new();
    }
    let Some(source) = project.source_map.file(file) else {
        return Vec::new();
    };
    let usable = Graph::build_usable(&project.blocks);
    let mut found = Vec::new();
    for block in &project.blocks {
        // A block's span starts at its mode keyword.
        let span = block.common().span;
        if span.file_id != file || span.start < start || span.start > end {
            continue;
        }
        let Some(side) = usable.side(&block.common().id.value) else {
            continue;
        };
        found.push(InlayHint {
            position: position::position(source, span.start),
            label: InlayHintLabel::String(format!("({})", side.name())),
            kind: None,
            text_edits: None,
            tooltip: None,
            padding_left: None,
            padding_right: Some(true),
            data: None,
        });
    }
    found.sort_by_key(|hint| (hint.position.line, hint.position.character));
    found
}

/// The whole contract as Markdown, or nothing when the label already shows
/// all of it — a one-line contract within the budget.
fn tooltip(label: &str, description: String) -> Option<InlayHintTooltip> {
    (label != description).then_some(InlayHintTooltip::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value: description,
    }))
}

/// The first `LABEL_BUDGET` characters, with `…` marking a cut.
fn truncate(line: &str) -> String {
    let mut characters = line.chars();
    let short: String = characters.by_ref().take(LABEL_BUDGET).collect();
    if characters.next().is_some() {
        format!("{short}…")
    } else {
        short
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_cuts_at_the_budget_on_a_character_boundary() {
        // Arrange: multibyte characters around the boundary.
        let long = "あ".repeat(LABEL_BUDGET + 1);
        let exact = "x".repeat(LABEL_BUDGET);

        // Act & Assert
        assert_eq!(truncate(&long).chars().count(), LABEL_BUDGET + 1);
        assert!(truncate(&long).ends_with('…'));
        assert_eq!(truncate(&exact), exact);
        assert_eq!(truncate("short"), "short");
    }
}

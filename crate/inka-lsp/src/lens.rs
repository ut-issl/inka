//! Read-only code lenses: every block definition shows whether its node is
//! currently established, straight from evaluation's judgement.
//!
//! A lens is informational — its command is empty, so clicking does nothing.
//! Records are read from disk, not through the overlay store: an editor
//! session edits the argument, while records are appended by `inka review`
//! outside it. The server asks clients that support it to re-request
//! lenses when a watched file changes (see the server's refresh request).

use std::collections::HashMap;
use std::path::Path;

use lsp_types::{CodeLens, Command, Range};

use inka_core::eval::{Blame, evaluate};
use inka_core::graph::Graph;
use inka_core::policy::formal::NotFormal;
use inka_core::project::Project;
use inka_core::records;
use inka_core::source::FileId;
use inka_core::view::ArgumentView;

use crate::position;

/// The lenses for every block defined in `file`, or `None` when the argument
/// cannot be evaluated at all (a graph that does not build, a phase the order
/// does not list) — those are diagnostics' findings, not lens content. The
/// graph gate comes first, so a broken argument answers `None` whatever the
/// record store looks like.
pub fn lenses(root: &Path, project: &Project, file: FileId) -> Option<Vec<CodeLens>> {
    let source = project.source_map.file(file)?;
    let graph = Graph::build(&project.blocks).ok()?;
    let view = ArgumentView::of_project(project, &graph);
    let format = project.format();
    let records = match records::load(
        &records::store_dir(root, format),
        format,
        inka_core::identity::Issuers::shipped(),
    ) {
        Ok(records) => records,
        // A record store that cannot be read is one loud lens, not a guess:
        // judging without the records would misreport every node.
        Err(error) => return Some(vec![note(format!("records unreadable: {error}"))]),
    };
    let evaluation = evaluate(
        &view,
        &project.manifest.phases,
        project.policy.as_ref(),
        &records,
        &project.evidence,
    )
    .ok()?;
    let established: HashMap<&str, bool> = evaluation
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node.established))
        .collect();
    let blamed: HashMap<&str, &Blame> = evaluation
        .blame
        .iter()
        .map(|blame| (blame.node.as_str(), blame))
        .collect();

    // A policy that is not formal is said once in each file, above its
    // blocks: every verdict below is computed with it, and none of them
    // makes the argument established.
    let mut found: Vec<CodeLens> = evaluation
        .policy_not_formal
        .iter()
        .map(|not_formal| note(not_formal_title(not_formal)))
        .collect();
    for block in &project.blocks {
        let id = &block.common().id;
        if id.span.file_id != file {
            continue;
        }
        let Some(&is_established) = established.get(id.value.as_str()) else {
            continue;
        };
        found.push(CodeLens {
            range: position::range(source, id.span),
            command: Some(Command {
                title: title(is_established, blamed.get(id.value.as_str()).copied()),
                command: String::new(),
                arguments: None,
            }),
            data: None,
        });
    }
    Some(found)
}

/// One line of verdict: established, the node's own blame reasons, or — with
/// no reason of its own — the only remaining cause, an unestablished child.
fn title(established: bool, blame: Option<&Blame>) -> String {
    if established {
        return "✓ established".to_owned();
    }
    match blame {
        Some(blame) => {
            let reasons: Vec<String> = blame.reasons.iter().map(ToString::to_string).collect();
            format!("✗ {}", reasons.join("; "))
        }
        None => "✗ a child is not established".to_owned(),
    }
}

/// A policy that is not formal, in one line: that it is not accepted, the
/// parts whose acceptances are missing — to replace any of the versions its
/// acceptances name, each part once — or that no acceptance names one yet,
/// then that a version named is not formal, with the parts whose holds
/// keep one out — its own, or those of a version it rests on, each part
/// once — and the parts on hold. `inka eval` says which rules are not met,
/// and of which version, and which version each hold keeps out.
fn not_formal_title(not_formal: &NotFormal) -> String {
    let mut missing: Vec<&str> = Vec::new();
    for part in not_formal
        .replacing
        .iter()
        .flat_map(|replacing| &replacing.missing)
    {
        if !missing.contains(&part.part.as_str()) {
            missing.push(&part.part);
        }
    }
    let mut said = vec!["✗ the policy is not accepted".to_owned()];
    if not_formal.replacing.is_empty() {
        said.push(": no acceptance of a part names a version to replace yet".to_owned());
    }
    if !missing.is_empty() {
        said.push(format!(
            ": acceptances are missing of {}",
            missing.join(", ")
        ));
    }
    if not_formal
        .replacing
        .iter()
        .any(|replacing| !replacing.formal)
    {
        said.push("; a version named as replaced is not formal".to_owned());
        let mut keeping_out: Vec<&str> = Vec::new();
        for replacing in &not_formal.replacing {
            let through = replacing
                .kept_out_through
                .iter()
                .flat_map(|through| &through.holds);
            for hold in replacing.kept_out_by.iter().chain(through) {
                if !keeping_out.contains(&hold.part.as_str()) {
                    keeping_out.push(&hold.part);
                }
            }
        }
        if !keeping_out.is_empty() {
            said.push(format!(", kept out by holds on {}", keeping_out.join(", ")));
        }
    }
    if !not_formal.holds.is_empty() {
        let held: Vec<&str> = not_formal
            .holds
            .iter()
            .map(|hold| hold.part.as_str())
            .collect();
        said.push(format!("; on hold: {}", held.join(", ")));
    }
    said.concat()
}

/// A file-level notice pinned to the first line.
fn note(title: String) -> CodeLens {
    CodeLens {
        range: Range::default(),
        command: Some(Command {
            title,
            command: String::new(),
            arguments: None,
        }),
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use inka_core::eval::BlameReason;
    use inka_core::view::Mode;

    #[test]
    fn title_reads_the_verdict_and_its_own_reasons() {
        // Arrange
        let blame = Blame {
            node: "leaf".to_owned(),
            mode: Mode::Fiat,
            reasons: vec![BlameReason::MissingAcceptance],
        };

        // Act & Assert
        assert_eq!(title(true, None), "✓ established");
        assert_eq!(
            title(false, Some(&blame)),
            "✗ no acceptance covers the current content"
        );
        assert_eq!(title(false, None), "✗ a child is not established");
    }
}

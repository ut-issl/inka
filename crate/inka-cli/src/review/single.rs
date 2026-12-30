//! The form of `inka review` that records one decision, given whole on the
//! command line: no page is shown for it.
//!
//! The flags are the labels a record can carry: `--accept`, `--resolved`,
//! `--hold`, `--abstain` and `--dismiss` on a node, `--abstain --on <hold>`
//! and `--release <hold>` on a hold, and `--reattach <hold> --to <node>`,
//! which writes a hold and a release together. `--until <phase>` goes with
//! `--accept`, `--resolved` and `--dismiss`: the reservation of the
//! reviewer, past which the record no longer counts.
//!
//! Every decision is applied by [`core_review::apply`], the function `inka
//! serve` applies a page's request by: what is recorded, what is refused and
//! what the write is conditional on are the core's. This module turns the
//! arguments into an operation and the records into lines.

use std::path::Path;

use inka_core::argument::{Argument, load_argument_with};
use inka_core::graph::Side;
use inka_core::judge::{self, Judge};
use inka_core::record::node::{Label, Record, RecordId};
use inka_core::records;
use inka_core::review::{self as core_review, Operation, Reviewer};
use inka_core::storage::WorkingTree;
use inka_core::wire::{NodeData, Snapshot, Status};

use super::{Screen, Session};

/// A decision the non-interactive form records, as its flags give it.
#[derive(Debug)]
pub enum Decision {
    /// `<node> --accept`: the node, which is on the pro side, is accepted.
    /// With `--until <phase>`, until the project is past that phase.
    Accept {
        target: String,
        comment: Option<String>,
        until: Option<String>,
    },
    /// `<node> --resolved`: the node, which is on the con side, is resolved.
    /// With `--until <phase>`, until the project is past that phase.
    Resolved {
        target: String,
        comment: Option<String>,
        until: Option<String>,
    },
    /// `<node> --hold`: a hold is placed on the node. It must say why, and
    /// the rules refuse it when it does not.
    Hold {
        target: String,
        comment: Option<String>,
    },
    /// `<node> --abstain`: no judgement on the node.
    Abstain {
        target: String,
        comment: Option<String>,
    },
    /// `<node> --dismiss`: the node, a bind of the con side whose evidence
    /// is not imported, is set aside. It must say why, and the rules refuse
    /// it when it does not, or when the node is not such a bind. With
    /// `--until <phase>`, until the project is past that phase.
    Dismiss {
        target: String,
        comment: Option<String>,
        until: Option<String>,
    },
    /// `--abstain --on <hold>`: no judgement on whether the hold should be
    /// released.
    AbstainOn {
        /// The hold, as it was named on the command line.
        hold: String,
        comment: Option<String>,
    },
    /// `--release <hold>`: the hold ends. It must say why, and the rules
    /// refuse it when it does not.
    Release {
        hold: String,
        comment: Option<String>,
    },
    /// `--reattach <hold> --to <node>`: a hold that fails the overall result
    /// is placed on the node, and the old one released.
    Reattach {
        hold: String,
        to: String,
        comment: Option<String>,
    },
}

/// Records `decision` in the project read as `argument` through the storage
/// of `context`, and returns the lines that confirm it, or what refused it.
///
/// The decision reads no page: it is recorded whether or not the rest of the
/// argument evaluates. It is still not recorded into a store that does not
/// read, and the records read here are part of what its write is conditional
/// on.
pub(super) fn run(
    project_dir: &Path,
    context: &Reviewer<'_>,
    argument: &Argument,
    decision: &Decision,
    session: &mut Session<'_>,
) -> Result<Vec<String>, String> {
    core_review::check_store(context.records_dir, context.storage, context.issuers)
        .map_err(|error| error.to_string())?;
    let operation = operation_of(context, argument, decision)?;
    // Where a hold about to be released is in force, read before it ends.
    let (released, released_on) = match &operation {
        Operation::Release { hold, .. } => (
            Some(hold.to_string()),
            in_force_on(context, argument, *hold),
        ),
        _ => (None, Vec::new()),
    };

    let timestamp = (session.now)();
    let written = core_review::apply(context, project_dir, argument, None, operation, timestamp)
        .map_err(|error| error.to_string())?;

    let file = format!(
        "{}/{}.jsonl",
        records::RECORDS_DIR,
        // The file the record is in, which may spell the approver's name in
        // another case than it was given in.
        records::file_stem(context.records_dir, context.approver)
    );
    let records = written.on_nodes();
    let mut lines: Vec<String> = records
        .iter()
        .map(|record| format!("{} in {file}", record_line(record, session.screen)))
        .chain(places_line(records))
        .collect();
    lines.extend(remaining_holds(
        project_dir,
        context.approver,
        released.as_deref(),
        &released_on,
        session.screen,
    ));
    Ok(lines)
}

/// The operation `decision` asks for, or why it is not one: a hold that
/// cannot be told from what names it, or a label that is not the one a node
/// of the target's side takes.
fn operation_of(
    context: &Reviewer<'_>,
    argument: &Argument,
    decision: &Decision,
) -> Result<Operation, String> {
    let hold = |named: &str| hold_named(context, named);
    Ok(match decision {
        Decision::Accept {
            target,
            comment,
            until,
        } => {
            on_the_side(argument, target, Side::Pro)?;
            Operation::Accept {
                target: target.clone(),
                comment: comment.clone(),
                until: until.clone(),
            }
        }
        Decision::Resolved {
            target,
            comment,
            until,
        } => {
            on_the_side(argument, target, Side::Con)?;
            Operation::Accept {
                target: target.clone(),
                comment: comment.clone(),
                until: until.clone(),
            }
        }
        Decision::Hold { target, comment } => Operation::Hold {
            target: target.clone(),
            comment: comment.clone(),
        },
        Decision::Abstain { target, comment } => Operation::Abstain {
            target: target.clone(),
            comment: comment.clone(),
        },
        Decision::Dismiss {
            target,
            comment,
            until,
        } => Operation::Dismiss {
            target: target.clone(),
            comment: comment.clone(),
            until: until.clone(),
        },
        Decision::AbstainOn {
            hold: named,
            comment,
        } => Operation::AbstainOnHold {
            hold: hold(named)?,
            comment: comment.clone(),
        },
        Decision::Release {
            hold: named,
            comment,
        } => Operation::Release {
            hold: hold(named)?,
            comment: comment.clone(),
        },
        Decision::Reattach {
            hold: named,
            to,
            comment,
        } => Operation::Reattach {
            hold: hold(named)?,
            to: to.clone(),
            comment: comment.clone(),
        },
    })
}

/// Checks that the label asked for is the one a node of the side of `target`
/// takes: an accept on the pro side, a resolved on the con side. A target
/// that is no node, or is on neither side, is left to the rules, which say
/// so.
fn on_the_side(argument: &Argument, target: &str, wanted: Side) -> Result<(), String> {
    let Some(side) = argument.view.node(target).and_then(|node| node.side) else {
        return Ok(());
    };
    if side == wanted {
        return Ok(());
    }
    let (asked, takes, flag) = match wanted {
        Side::Pro => ("an accept", "a resolved", "--resolved"),
        Side::Con => ("a resolved", "an accept", "--accept"),
    };
    Err(format!(
        "`{target}` is on the {} side, and {asked} is not recorded there: a node of that side \
         takes {takes}, with `{flag}`",
        side.name()
    ))
}

/// The fewest digits a hold is named by.
pub(super) const SHORTEST_PREFIX: usize = 8;

/// The identifier a hold is named by on the command line: in full, as
/// `sha256:<64 hex digits>`, or by the first eight or more of its digits when
/// they are those of one hold only.
///
/// An identifier given in full is passed on as it is, and the rules say
/// whether it is one of a hold that can be named. A prefix is looked up
/// among the holds recorded in the store, released ones included, so that
/// the rules say of a released one that it is.
fn hold_named(context: &Reviewer<'_>, named: &str) -> Result<RecordId, String> {
    let digits = match hold_name(named)? {
        HoldName::Full(id) => return Ok(id),
        HoldName::Prefix(digits) => digits,
    };
    let recorded = records::load_with(context.records_dir, context.storage, context.issuers)
        .map_err(|error| error.to_string())?;
    let recorded = recorded.into_nodes();
    let holds: Vec<Named> = recorded
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .map(|record| Named {
            id: record.id(),
            by: Judge::of(record),
            target: record.target().to_string(),
        })
        .collect();
    one_of(digits, &holds)
}

/// What names a hold on the command line.
pub(super) enum HoldName<'a> {
    /// The identifier in full.
    Full(RecordId),
    /// The first digits of the identifier, eight or more.
    Prefix(&'a str),
}

/// How `named` names a hold, or that it names none: it is neither an
/// identifier nor the start of one.
pub(super) fn hold_name(named: &str) -> Result<HoldName<'_>, String> {
    // The message is an error, written to standard error: no styling.
    let screen = Screen::UNSTYLED;
    if let Ok(id) = named.parse::<RecordId>() {
        return Ok(HoldName::Full(id));
    }
    let digits = named.strip_prefix("sha256:").unwrap_or(named);
    // All of the digits without `sha256:` in front are the identifier too.
    if let Ok(id) = format!("sha256:{digits}").parse::<RecordId>() {
        return Ok(HoldName::Full(id));
    }
    if is_prefix(digits) {
        return Ok(HoldName::Prefix(digits));
    }
    Err(format!(
        "`{}` does not name a hold: a hold is named by the identifier of its record, \
         `sha256:` and 64 hex digits, or by the first {SHORTEST_PREFIX} or more of the digits",
        screen.shown(named)
    ))
}

/// Whether `digits` can be the start of a hash, short of the whole: eight
/// or more hex digits in lowercase, and fewer than 64.
pub(super) fn is_prefix(digits: &str) -> bool {
    digits.len() >= SHORTEST_PREFIX
        && digits.len() < 64
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// A recorded hold, as a prefix is looked up among them.
pub(super) struct Named {
    pub(super) id: RecordId,
    pub(super) by: Judge,
    pub(super) target: String,
}

/// The one hold of `holds` whose identifier starts with `digits`, or why
/// there is not one: none does, or several do, which are then listed so
/// that one can be named by more digits.
pub(super) fn one_of(digits: &str, holds: &[Named]) -> Result<RecordId, String> {
    // The message is an error, written to standard error: no styling.
    let screen = Screen::UNSTYLED;
    let prefix = format!("sha256:{digits}");
    let matching: Vec<&Named> = holds
        .iter()
        .filter(|hold| hold.id.to_string().starts_with(&prefix))
        .collect();
    match matching.as_slice() {
        [] => Err(format!(
            "no hold has an identifier that starts with {digits}"
        )),
        [hold] => Ok(hold.id),
        several => Err(format!(
            "{digits} is the start of the identifier of {} holds; name one by more digits: {}",
            several.len(),
            several
                .iter()
                .map(|hold| format!(
                    "{} (by {} on {})",
                    hold.id,
                    screen.shown(&hold.by.to_string()),
                    screen.shown(&hold.target)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The nodes the hold `id` is in force on as the project was read: none
/// when the page does not evaluate, which stops no release.
fn in_force_on(context: &Reviewer<'_>, argument: &Argument, id: RecordId) -> Vec<String> {
    let id = id.to_string();
    core_review::page_for(
        argument,
        context.records_dir,
        context.storage,
        Some(context.reviewing()),
        context.issuers,
    )
    .map(|page| {
        page.snapshot
            .nodes
            .iter()
            .filter(|node| held(node).any(|hold| hold == id))
            .map(|node| node.id.clone())
            .collect()
    })
    .unwrap_or_default()
}

/// What is said after the lines of the records when one hold was recorded
/// as several: the text of the node stands in more than one place, and each
/// place has its own hold, to be released on its own.
pub(super) fn places_line(records: &[Record]) -> Option<String> {
    let holds = records
        .iter()
        .filter(|record| record.label() == Label::Hold)
        .count();
    (holds > 1).then(|| format!("recorded {holds} holds, one for each place this text stands"))
}

/// The identifiers of the holds in force on `node`.
fn held(node: &NodeData) -> impl Iterator<Item = &str> {
    node.holds.iter().map(|hold| hold.id.as_str())
}

/// What is said after a release about each node of the con side the hold
/// was in force on and that still stands: how many holds remain on it and
/// whose they are, or that none does. Such a node can be taken out of the
/// argument without leaving a hold without a target only once every hold on
/// it is released.
///
/// The project is read again for it, as it is after the release. Nothing is
/// said when that reading has no page: the release is recorded all the same.
fn remaining_holds(
    project_dir: &Path,
    approver: &str,
    released: Option<&str>,
    released_on: &[String],
    screen: Screen,
) -> Vec<String> {
    let Some(released) = released else {
        return Vec::new();
    };
    let storage = WorkingTree::new(project_dir);
    let Ok(argument) = load_argument_with(project_dir, &storage) else {
        return Vec::new();
    };
    let store = records::store_dir(project_dir);
    let Ok(page) = core_review::page(
        &argument,
        &store,
        &storage,
        Some(approver),
        inka_core::identity::Issuers::shipped(),
    ) else {
        return Vec::new();
    };
    let mut lines = stays_in_force(&page.snapshot, released, screen);
    lines.extend(remaining_on(&page.snapshot.nodes, released_on, screen));
    lines.extend(covering_on(&page.snapshot, released, screen));
    lines
}

/// What is said after the hold `released` is released when the releases
/// that refer to it do not end it: that it stays in force, and which
/// `release` rules of the policy they do not meet. Nothing when the hold
/// is ended.
pub(super) fn stays_in_force(page: &Snapshot, released: &str, screen: Screen) -> Vec<String> {
    let on_nodes = page
        .nodes
        .iter()
        .flat_map(|node| node.holds.iter())
        .map(|hold| (&hold.id, &hold.unmet));
    let failing = page
        .failing_holds
        .iter()
        .map(|hold| (&hold.id, &hold.unmet));
    let Some((_, unmet)) = on_nodes.chain(failing).find(|(id, _)| *id == released) else {
        return Vec::new();
    };
    let why: Vec<String> = unmet
        .iter()
        .map(|rule| inka_core::eval::release_not_met(rule))
        .collect();
    let line = if why.is_empty() {
        format!("hold {released} stays in force")
    } else {
        format!("hold {released} stays in force: {}", why.join("; "))
    };
    vec![screen.shown(&line)]
}

/// What is said after the hold `released` is released about each hold that
/// a session placed to cover it ([`core_review::covers`]): that it remains.
/// Such a hold is one of its own, and a release of the hold it covered does
/// not end it.
///
/// The holds are those in force on a node of the page, and those that fail
/// the overall result: a covering hold whose nodes and their listers are
/// all gone stands on no node, and remains all the same. Each is said once.
pub(super) fn covering_on(page: &Snapshot, released: &str, screen: Screen) -> Vec<String> {
    let covering = format!("covers {released} on ");
    let on_nodes = page
        .nodes
        .iter()
        .flat_map(|node| node.holds.iter())
        .map(|hold| (&hold.id, &hold.by, &hold.target, &hold.comment));
    let failing = page
        .failing_holds
        .iter()
        .map(|hold| (&hold.id, &hold.by, &hold.target, &hold.comment));
    let mut said: Vec<&str> = Vec::new();
    let mut lines = Vec::new();
    for (id, by, target, comment) in on_nodes.chain(failing) {
        let Some(listers) = comment.strip_prefix(&covering) else {
            continue;
        };
        if said.contains(&id.as_str()) {
            continue;
        }
        said.push(id);
        lines.push(format!(
            "hold {id} by {} remains on {}: it was placed to cover the released hold on {}, and \
             is released on its own",
            screen.shown(&by.to_string()),
            screen.shown(target),
            screen.shown(listers)
        ));
    }
    lines
}

/// As [`remaining_holds`], of the nodes of a page that was read already:
/// the reading a session goes on with, so that what is said here is what
/// its next prompt shows.
pub(super) fn remaining_on(
    nodes: &[NodeData],
    released_on: &[String],
    screen: Screen,
) -> Vec<String> {
    nodes
        .iter()
        .filter(|node| released_on.contains(&node.id))
        .filter(|node| matches!(node.status, Status::DefeaterStanding { .. }))
        .map(|node| {
            let target = format!("{}:{}", node.mode.name(), node.id);
            // Who holds it, as the page groups them: the core tells people
            // apart, not this front end. A hold the `hold` rules of the
            // node leave out holds nothing there.
            let by = judge::list(&node.holders);
            let holding = node
                .holds
                .iter()
                .filter(|hold| hold.left_out_by.is_empty())
                .count();
            match holding {
                0 => format!("no hold remains on {target}: it can be removed"),
                1 => format!("1 hold remains on {target}: by {}", screen.shown(&by)),
                count => format!("{count} holds remain on {target}: by {}", screen.shown(&by)),
            }
        })
        .collect()
}

/// The confirmation of one record: the label and what it is on.
/// A record about a hold — a release, an abstain on a hold — names the hold,
/// and in brackets what the hold was placed on. A record that carries its
/// reviewer's `until` says the phase after what it is on.
pub(super) fn record_line(record: &Record, screen: Screen) -> String {
    let style = screen.styled(match record.label() {
        Label::Accept | Label::Resolved | Label::Release | Label::Dismiss => {
            console::Style::new().green()
        }
        Label::Hold => console::Style::new().red(),
        Label::Abstain => console::Style::new().dim(),
    });
    let recorded = style.apply_to(format!("recorded {}", record.label().name()));
    let target = screen.target(record.target().kind(), record.target().id());
    let until = record.until().map_or_else(String::new, |until| {
        format!(" until {}", screen.shown(until))
    });
    match record.re() {
        Some(hold) => format!("{recorded} of {hold} (on {target}){until}"),
        None => format!("{recorded} of {target}{until}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use inka_core::record::node::Frontend;

    /// An unsigned hold's judge, made on the command line.
    fn by(reviewer: &str) -> Judge {
        Judge {
            reviewer: reviewer.to_owned(),
            display_name: None,
            frontend: Frontend::ReviewArgs,
        }
    }

    /// The identifier whose digits are `start` followed by zeros.
    fn id(start: &str) -> RecordId {
        format!("sha256:{start:0<64}")
            .parse()
            .expect("an identifier")
    }

    fn holds() -> Vec<Named> {
        vec![
            Named {
                id: id("aaaaaaaa11"),
                by: by("bob"),
                target: "fiat:leaf".to_owned(),
            },
            Named {
                id: id("aaaaaaaa22"),
                by: by("carol"),
                target: "objective:root".to_owned(),
            },
            Named {
                id: id("bbbbbbbb"),
                by: by("dave"),
                target: "fiat:leaf".to_owned(),
            },
        ]
    }

    #[test]
    fn a_prefix_that_is_the_start_of_one_identifier_names_that_hold() {
        assert_eq!(one_of("bbbbbbbb", &holds()), Ok(id("bbbbbbbb")));
        assert_eq!(one_of("aaaaaaaa1", &holds()), Ok(id("aaaaaaaa11")));
    }

    #[test]
    fn a_prefix_that_is_the_start_of_none_is_refused() {
        assert_eq!(
            one_of("cccccccc", &holds()),
            Err("no hold has an identifier that starts with cccccccc".to_owned())
        );
    }

    #[test]
    fn a_prefix_that_is_the_start_of_several_is_refused_and_they_are_listed() {
        let message = one_of("aaaaaaaa", &holds()).expect_err("two holds start so");

        assert_eq!(
            message,
            format!(
                "aaaaaaaa is the start of the identifier of 2 holds; name one by more digits: \
                 {} (by ? bob on the command line on fiat:leaf), {} (by ? carol on the command \
                 line on objective:root)",
                id("aaaaaaaa11"),
                id("aaaaaaaa22")
            )
        );
    }
}

//! The interactive review of a project: the holds that fail the
//! overall result first, then one target at a time, each in a fixed order —
//! the judgement on the node, then each hold in force on it.
//!
//! One target goes through five steps (`web-ui.md`, The order of one
//! target):
//!
//! 1. the local view is shown and the judgement is asked;
//! 2. a hold or an abstain is recorded at once;
//! 3. each hold already in force on the node is shown, one at a time;
//! 4. what is chosen for each hold is recorded;
//! 5. an accept or a resolved is recorded when no hold is left in force on
//!    the node, and otherwise is not, which is said and is no failure.
//!
//! Every record is made by [`core_review::apply`], on a reading of the
//! project taken for it: the reading in hand, which is replaced after every
//! write the session attempts. What is offered follows the words of the
//! documents; which of them a node takes is the core's to say.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Write};
use std::path::Path;

use inka_core::counting::HoldRuling;
use inka_core::eval::BlameReason;
use inka_core::graph::Side;
use inka_core::hash::StoredItem;
use inka_core::hash::{StoredView, ViewHash};
use inka_core::lines::{LineChange, LineDifference};
use inka_core::queue::{QueueChoice, StateFilter};
use inka_core::record::node::{Frontend, Label, Record, RecordId};
use inka_core::recording::Refusal;
use inka_core::records;
use inka_core::review::{self as core_review, BlockedReason, DecideError, Expected, Operation};
use inka_core::storage::WorkingTree;
use inka_core::view::Mode;
use inka_core::wire::{
    Deadlines, FailingHold, HoldData, ItemsChange, NodeData, Status, ViewDifference,
};

use super::single::{covering_on, places_line, record_line, remaining_on, stays_in_force};
use super::{
    Frame, Group, Heading, Reading, Request, Screen, Session, blocked_line, every_hold, fail,
    filter_line, frame, has_changed, holds_in_force as holds_of_the_page, left_out_shown, listed,
    prompt_comment, read_again, read_answer, remaining_line, settled_line, state_detail,
    status_name, statuses_of, untagged_line, wrap, write_failing_hold, write_failing_holds,
    write_policy_not_formal, write_sections, write_shown,
};
use crate::check::Outcome;

/// One answer on offer: the words of the operation, with the key that
/// chooses it set in brackets inside them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Offer {
    before: &'static str,
    key: char,
    after: &'static str,
}

pub(super) const fn offer(before: &'static str, key: char, after: &'static str) -> Offer {
    Offer { before, key, after }
}

// The words are those of the documents; a key means one thing wherever it
// is offered.
pub(super) const ACCEPT: Offer = offer("", 'a', "ccept");
const MARK_RESOLVED: Offer = offer("mark ", 'r', "esolved");
const NOT_RESOLVED: Offer = offer("", 'n', "ot resolved");
pub(super) const PLACE_HOLD: Offer = offer("place ", 'h', "old");
pub(super) const ABSTAIN: Offer = offer("a", 'b', "stain");
const DISMISS: Offer = offer("d", 'i', "smiss");
// The acceptance of the situation, with the reviewer's `until` on it:
// offered beside it in a project that has phases.
const ACCEPT_UNTIL: Offer = offer("accept ", 'u', "ntil a phase");
const RESOLVED_UNTIL: Offer = offer("resolved ", 'u', "ntil a phase");
const DISMISS_UNTIL: Offer = offer("dismiss ", 'u', "ntil a phase");
pub(super) const RELEASE_HOLD: Offer = offer("re", 'l', "ease hold");
const REATTACH_HOLD: Offer = offer("r", 'e', "attach hold");
const CHANGE_DECISION: Offer = offer("", 'c', "hange decision");
const RAISE_DEFEATER: Offer = offer("raise ", 'd', "efeater");
const ANSWER_DEFEATER: Offer = offer("answer ", 'd', "efeater");
const TURN_INTO_DEFEATER: Offer = offer("", 't', "urn into defeater");
pub(super) const SKIP: Offer = offer("", 's', "kip");
pub(super) const QUIT: Offer = offer("", 'q', "uit");

/// The judgement chosen on a node in step 1.
enum Judgement {
    /// An accept or a resolved, by the side: recorded in step 5. `until`
    /// is the phase the reviewer gives it until, when they name one.
    Accept {
        comment: Option<String>,
        until: Option<String>,
    },
    /// A hold, with its reason: recorded in step 2.
    Hold {
        comment: String,
    },
    /// An abstain: recorded in step 2.
    Abstain {
        comment: Option<String>,
    },
    /// A dismissal of a counterclaim whose evidence is not there, with its
    /// reason: recorded in step 2. `until` is as on an acceptance.
    Dismiss {
        comment: String,
        until: Option<String>,
    },
    /// No judgement yet: a defeater is written on the node first, and the
    /// node is shown again with it.
    Defeater(Written),
    /// None now: the holds on the node are still gone through.
    None,
    Quit,
}

/// A defeater as the reviewer typed it.
struct Written {
    id: String,
    description: String,
    until: Option<String>,
}

/// What came of trying to record one operation.
#[derive(PartialEq, Eq)]
enum Tried {
    /// Recorded: these records were written.
    Recorded(Vec<Record>),
    /// Not recorded, and no failure: the project is not what was shown, and
    /// that was said. What was on screen is shown again.
    Again,
    /// Not recorded: nothing was given where something was asked for.
    GivenUp,
    /// Not recorded, which is a failure of the session: it was said.
    Failed,
    /// The project can no longer be read as one to review.
    Lost,
}

/// What was answered about the deadline of a new defeater.
enum Deadline {
    /// The phase its `until:` names.
    Phase(String),
    /// None: it has no `until:`.
    None,
    /// The input ended before an answer.
    InputEnded,
}

/// Where the walk goes after the holds on a node.
enum Holds {
    /// Every hold was gone through.
    Done,
    Quit,
    /// The node is to be shown again before anything else.
    Again,
}

/// What opening a session found to say.
#[derive(Clone, Copy)]
struct Opened {
    /// Whether holds that fail the overall result were listed: those the
    /// reviewer has abstained on.
    listed: bool,
    /// Whether there is such a hold the reviewer is asked about.
    asked: bool,
}

/// Where the walk goes after a step.
#[derive(PartialEq, Eq)]
enum Flow {
    On,
    Quit,
}

/// One interactive session over a project.
struct Walk<'a, 's, 'i, O, E> {
    project_dir: &'a Path,
    request: &'a Request,
    /// The choice the walk goes by: the request's, without the filter by
    /// state under `--all`, where a target already judged has no single
    /// state of the queue to be filtered by (`cli.md`).
    choice: QueueChoice,
    session: &'s mut Session<'i>,
    out: &'a mut O,
    err: &'a mut E,
    color: bool,
    /// The reading the next thing is shown from and recorded on.
    reading: Reading,
    recorded: usize,
    failed: usize,
    /// Set when the project could not be read again: the session ends.
    lost: bool,
    /// Set when a defeater was written on the target on screen, until the
    /// target is shown again.
    edited: bool,
    /// The holds that failed the overall result when the session started
    /// and were asked about then, by identifier.
    asked_at_start: HashSet<String>,
    /// How many times the project was read again: what was read before is
    /// still what the walk goes by while this has not moved.
    readings: usize,
    /// The holds this session has placed on a node, by identifier: none of
    /// them is shown to the reviewer as a hold that was already there.
    placed: HashSet<String>,
}

/// Runs the interactive review of the project at `project_dir`.
/// With `all`, every target is walked, those the reviewer has judged among
/// them; without it, the targets that still take a decision of theirs.
pub(super) fn run(
    project_dir: &Path,
    request: &Request,
    all: bool,
    session: &mut Session<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    color: bool,
) -> io::Result<Outcome> {
    if !session.input_is_tty {
        return fail(
            "standard input is not a terminal; use --list to see the queue, or the flag of a \
             decision to record one, such as `<id> --accept` or `<id> --hold --comment \"...\"`",
            err,
            color,
        );
    }
    // A session registers, when it starts, every defeater the source has
    // and the records do not.
    match register(
        project_dir,
        &request.approver,
        request.device.as_ref(),
        Frontend::Review,
        &(session.now)(),
        session.screen,
    ) {
        Ok(lines) => {
            for line in lines {
                writeln!(out, "{line}")?;
            }
        }
        // What was written before the step that failed is said all the
        // same: it stays written, and a session started again would not
        // say it.
        Err(failed) => {
            for line in &failed.done {
                writeln!(out, "{line}")?;
            }
            return fail(&failed.to_string(), err, color);
        }
    }
    let Some(reading) = read_again(project_dir, request, err, color)? else {
        return Ok(Outcome::Failed);
    };
    let choice = if all {
        QueueChoice {
            states: Vec::new(),
            ..request.choice.clone()
        }
    } else {
        request.choice.clone()
    };
    let mut walk = Walk {
        project_dir,
        request,
        choice,
        session,
        out,
        err,
        color,
        reading,
        recorded: 0,
        failed: 0,
        lost: false,
        edited: false,
        asked_at_start: HashSet::new(),
        readings: 0,
        placed: HashSet::new(),
    };
    // How many records the filters of the policy leave out, or each with
    // `--verbose`, at the start and again at the end: the walk asks about
    // none of them, and none is to be dropped silently.
    walk.left_out()?;
    let opened = walk.open(all)?;
    // The targets are those of the project as it reads after the holds
    // that fail the overall result were dealt with: a hold reattached there
    // puts its new node among them.
    let mut walked = Vec::new();
    let mut asked = opened.asked;
    if walk.holds_without_a_target()? == Flow::On && !walk.lost {
        walked = walk.walked_targets(all);
        // Under a filter, the holds it lists that no walked target shows.
        let beside = walk.holds_beside(&walked);
        asked |= !beside.is_empty();
        if walked.is_empty() && !asked {
            walk.nothing_to_ask(opened)?;
        }
        if walk.holds_beside_the_walk(beside)? == Flow::On && !walk.lost {
            walk.targets(&walked, all)?;
        }
    }
    if !walked.is_empty() || asked || walk.recorded > 0 || walk.failed > 0 {
        let left = remaining_line(
            &walk.reading.page,
            &walk.reading.argument.view,
            &walk.choice,
        );
        writeln!(walk.out, "decisions recorded: {}; {left}", walk.recorded)?;
    }
    walk.left_out()?;
    walk.policy_not_formal()?;
    Ok(if walk.failed == 0 {
        Outcome::Ok
    } else {
        Outcome::Failed
    })
}

/// What a session does when it starts, and how far it came when it could
/// not finish: the lines of what was written before the step that failed.
pub type StartFailed = core_review::StartFailed<String>;

#[cfg(test)]
pub(super) use core_review::StartStep;

/// Writes the hold a session places on each defeater of the project at
/// `project_dir` that is not registered, and then on each place a hold
/// stands on by its text and does not reach, as `approver`, and returns a
/// line for each. Nothing is written, and nothing returned, when every
/// defeater is registered and every place covered.
///
/// # Errors
///
/// Returns what is to be said when the project or its records do not read,
/// or the holds could not be written, with the lines of the holds that
/// were written before: the registrations stay when the covering fails.
pub fn register(
    project_dir: &Path,
    approver: &str,
    device: Option<&inka_core::identity::Device>,
    frontend: Frontend,
    timestamp: &inka_core::record::Timestamp,
    screen: Screen,
) -> Result<Vec<String>, StartFailed> {
    let storage = WorkingTree::new(project_dir);
    let line = |note: &core_review::StartNote| {
        let started = match note {
            core_review::StartNote::Wrote(started) => started,
            // A defeater whose `hold` rules would leave this session's hold
            // out is not registered by it, and that is said.
            core_review::StartNote::Skipped(skipped) => return screen.shown(&skipped.to_string()),
        };
        let record = &started.record;
        let target = screen.shown(&record.target().to_string());
        let file = &started.file;
        match record
            .comment()
            .and_then(|comment| comment.strip_prefix("covers "))
        {
            Some(covered) if started.covering => {
                let (hold, listers) = covered.split_once(" on ").unwrap_or((covered, ""));
                format!(
                    "covered {target} under {} for hold {hold}: recorded a hold on it in {file}",
                    screen.shown(listers)
                )
            }
            _ => format!("registered {target} from source: recorded a hold on it in {file}"),
        }
    };
    core_review::start_session_noting(
        &storage,
        project_dir,
        approver,
        device,
        frontend,
        timestamp,
        inka_core::identity::Issuers::shipped(),
    )
    .map(|written| written.iter().map(line).collect())
    .map_err(|failed| StartFailed {
        done: failed.done.iter().map(line).collect(),
        step: failed.step,
        message: failed.message,
    })
}

/// The steps of a session's start, in order: [`core_review::started`].
#[cfg(test)]
pub(super) use core_review::started;

/// The places of the project at `project_dir` that an unreleased hold
/// stands on by its text and does not reach: those a session covers when
/// it starts. None when the project itself does not load, which `inka
/// check` reports for itself.
///
/// # Errors
///
/// Returns what is wrong with the record store when its records do not
/// read.
pub fn uncovered(project_dir: &Path) -> Result<Vec<Uncovered>, String> {
    let Ok(argument) = inka_core::argument::load_argument(project_dir) else {
        return Ok(Vec::new());
    };
    let store = records::store_dir(project_dir);
    match records::load(&store, inka_core::identity::Issuers::shipped()) {
        Ok(recorded) => {
            let ruling = HoldRuling::of(&argument, &recorded).map_err(|error| error.to_string())?;
            Ok(core_review::uncovered(&ruling, recorded.on_nodes())
                .into_iter()
                .map(|gap| {
                    let text_not_stored = gap.held_text.is_some_and(|(_, hash)| {
                        records::load_view_with(&store, hash, &inka_core::storage::DiskText)
                            .ok()
                            .flatten()
                            .is_none()
                    });
                    Uncovered {
                        gap,
                        text_not_stored,
                    }
                })
                .collect())
        }
        Err(error) => Err(error.to_string()),
    }
}

/// A place a hold stands on and does not reach, as the command line says
/// it.
#[derive(Debug, Clone)]
pub struct Uncovered {
    pub gap: core_review::Uncovered,
    /// No session can cover it: the holds stand on the node by its id, and
    /// the stored view of their text is not in the store.
    pub text_not_stored: bool,
}

impl Uncovered {
    /// What is to be done about it: what a session does, or, where no
    /// session can, what a person can.
    #[must_use]
    pub fn remedy(&self) -> &'static str {
        if self.text_not_stored {
            "no hold names it there, and the text it was placed on is not stored; restore that \
             stored view, or release the hold"
        } else {
            "no hold names it there; start `inka review` to cover it"
        }
    }
}

/// The defeaters of the project at `project_dir` that are not registered,
/// by id: those a session would place a hold on when it starts. None when
/// the project itself does not load, which `inka check` reports for itself.
///
/// # Errors
///
/// Returns what is wrong with the record store when its records do not
/// read: which defeaters they register is then not
/// known, and is not taken to be all of them.
pub fn unregistered(project_dir: &Path) -> Result<Vec<String>, String> {
    let Ok(argument) = inka_core::argument::load_argument(project_dir) else {
        return Ok(Vec::new());
    };
    match records::load(
        &records::store_dir(project_dir),
        inka_core::identity::Issuers::shipped(),
    ) {
        Ok(recorded) => {
            let ruling = HoldRuling::of(&argument, &recorded).map_err(|error| error.to_string())?;
            Ok(core_review::unregistered(&ruling, recorded.on_nodes()))
        }
        Err(error) => Err(error.to_string()),
    }
}

/// What is said under a hold asked about on a node: each `release` rule
/// its releases do not meet, and each `hold` rule of the node that leaves
/// it out.
fn hold_notes_here(hold: &HoldData) -> Vec<String> {
    hold.unmet
        .iter()
        .map(|rule| inka_core::eval::release_not_met(rule))
        .chain(
            hold.left_out_by
                .iter()
                .map(|rule| inka_core::eval::left_out_by(rule)),
        )
        .collect()
}

/// Whether the reviewer has dealt with `hold`, which fails the overall
/// result, as far as they can: they have abstained on it, or have released
/// it and it stays in force all the same, since the releases do not meet a
/// `release` rule of the policy on it. Such a hold is not asked about.
const fn dealt_with(hold: &FailingHold) -> bool {
    hold.abstained || hold.released
}

/// The rules of the policy that apply to a node and that the acceptances of
/// it do not meet, each as `inka eval` says it: what the node still waits
/// for when others have accepted it.
fn rules_not_met(status: &Status) -> Vec<String> {
    let (Status::Blamed { reasons } | Status::DefeaterStanding { reasons }) = status else {
        return Vec::new();
    };
    reasons
        .iter()
        .filter(|reason| matches!(reason, BlameReason::RuleNotMet { .. }))
        .map(ToString::to_string)
        .collect()
}

/// Prompts on `out` with `offers` until one of them is answered on the
/// input of `session`, and returns its key; end of input is a quit.
pub(super) fn choose(
    session: &mut Session<'_>,
    out: &mut impl Write,
    offers: &[Offer],
) -> io::Result<char> {
    let key = session.screen.bold();
    loop {
        let shown: Vec<String> = offers
            .iter()
            .map(|offer| {
                format!(
                    "{}[{}]{}",
                    offer.before,
                    key.apply_to(offer.key),
                    offer.after
                )
            })
            .collect();
        write!(out, "{} > ", shown.join("  "))?;
        out.flush()?;
        let Some(line) = read_answer(session)? else {
            writeln!(out)?;
            return Ok(QUIT.key);
        };
        let mut typed = line.chars();
        if let (Some(typed), None) = (typed.next(), typed.next())
            && offers.iter().any(|offer| offer.key == typed)
        {
            return Ok(typed);
        }
        let keys: Vec<String> = offers.iter().map(|offer| offer.key.to_string()).collect();
        let (last, rest) = keys.split_last().expect("something is on offer");
        writeln!(out, "please answer {} or {last}", rest.join(", "))?;
    }
}

/// What of `judgement` on the target `id` is recorded at once, in step 2:
/// a hold, an abstain or a dismissal.
fn at_once(judgement: &Judgement, id: &str) -> Option<Operation> {
    let target = id.to_owned();
    match judgement {
        Judgement::Hold { comment } => Some(Operation::Hold {
            target,
            comment: Some(comment.clone()),
        }),
        Judgement::Abstain { comment } => Some(Operation::Abstain {
            target,
            comment: comment.clone(),
        }),
        Judgement::Dismiss { comment, until } => Some(Operation::Dismiss {
            target,
            comment: Some(comment.clone()),
            until: until.clone(),
        }),
        Judgement::Accept { .. } | Judgement::None | Judgement::Quit => None,
        Judgement::Defeater(_) => unreachable!("a defeater is written before step 2"),
    }
}

impl<O: Write, E: Write> Walk<'_, '_, '_, O, E> {
    fn screen(&self) -> Screen {
        self.session.screen
    }

    /// Says how many records the filters of the policy leave out, as the
    /// project reads now, or with `--verbose` each with the reason, as
    /// `inka eval` does; nothing when there is none.
    fn left_out(&mut self) -> io::Result<()> {
        let screen = self.screen();
        let left_out = left_out_shown(&self.reading.page, &self.choice.tags);
        for line in crate::eval::left_out_lines(&left_out, self.request.verbose) {
            writeln!(self.out, "{}", screen.shown(&line))?;
        }
        Ok(())
    }

    /// Says, as `inka review --list` does after everything it lists, that
    /// the version of the policy in the file is not formal and what it
    /// lacks; nothing when it is formal, and in a project without a policy.
    fn policy_not_formal(&mut self) -> io::Result<()> {
        write_policy_not_formal(
            self.reading.page.snapshot.policy_not_formal.as_ref(),
            self.session.screen,
            self.out,
        )
    }

    /// Opens the session: says what it will not ask about.
    fn open(&mut self, all: bool) -> io::Result<Opened> {
        let screen = self.screen();
        let page = &self.reading.page;
        let choice = &self.choice;
        // Under a filter, the targets it admits and the holds it lists; what
        // remains is not narrowed, and that is said first.
        let queue = choice.arrange(&self.reading.argument.view, &page.queue);
        let carried = |hold: &&FailingHold| choice.admits_hold(&hold.tags, hold.without_target);
        if choice.filters() {
            // The holds are those `--list` counts: every one in force that
            // was recorded on a node that carried the tags, and those that
            // fail the overall result.
            let failing = &page.snapshot.failing_holds;
            let in_force = holds_of_the_page(&page.snapshot.nodes, failing)
                .iter()
                .filter(|hold| choice.admits_hold(&hold.hold.tags, hold.hold.without_target))
                .count();
            let holds = (
                in_force + failing.iter().filter(carried).count(),
                every_hold(page),
            );
            writeln!(
                self.out,
                "{}",
                filter_line(
                    choice,
                    &listed(page, &queue, holds),
                    "what remains to review is"
                )
            )?;
        }
        // The holds that fail the overall result and that the reviewer has
        // abstained on, or has released without ending them, stay listed,
        // and are not asked about again.
        let abstained: Vec<FailingHold> = page
            .snapshot
            .failing_holds
            .iter()
            .filter(carried)
            .filter(|hold| dealt_with(hold))
            .cloned()
            .collect();
        if !abstained.is_empty() {
            write_failing_holds(&abstained, &page.snapshot.nodes, screen, self.out)?;
            writeln!(self.out)?;
        }
        if !all {
            write_sections(
                &queue,
                &[Group::OnHold, Group::Blocked],
                true,
                screen,
                self.out,
            )?;
        }
        let asked = page
            .snapshot
            .failing_holds
            .iter()
            .filter(carried)
            .any(|hold| !dealt_with(hold));
        Ok(Opened {
            listed: !abstained.is_empty(),
            asked,
        })
    }

    /// The targets the session walks, in the order of the review, as the
    /// reading in hand has them.
    fn walked_targets(&self, all: bool) -> Vec<String> {
        let page = &self.reading.page;
        let choice = &self.choice;
        let view = &self.reading.argument.view;
        // Under a filter, only the targets it admits, in the chosen order.
        let queue = choice.arrange(view, &page.queue);
        if all {
            choice.arrange_ids(view, &page.targets)
        } else {
            queue
                .items
                .iter()
                .filter(|item| item.state.takes_decision())
                .map(|item| item.id.clone())
                .collect()
        }
    }

    /// Says, once, that the session has no target to walk and no hold to
    /// ask about.
    fn nothing_to_ask(&mut self, opened: Opened) -> io::Result<()> {
        if opened.listed {
            writeln!(
                self.out,
                "no target needs a decision; the argument does not pass while the holds above \
                 stand"
            )
        } else if !self.choice.filters() {
            writeln!(self.out, "nothing needs a decision")
        } else {
            writeln!(self.out, "nothing that is listed needs a decision")
        }
    }

    /// Under a filter, the holds it lists that no target of `walked` shows,
    /// by identifier: those in force that were recorded on a node that
    /// carried every tag, and are in force now only on nodes the walk does
    /// not come to — the tag was taken off the node after the hold was
    /// placed, say. One the reviewer has abstained on is not asked about.
    /// A hold that fails the overall result is asked about before these.
    fn holds_beside(&self, walked: &[String]) -> Vec<String> {
        let choice = &self.choice;
        if !choice.filters() {
            return Vec::new();
        }
        let page = &self.reading.page;
        let failing = &page.snapshot.failing_holds;
        holds_of_the_page(&page.snapshot.nodes, failing)
            .into_iter()
            .filter(|found| !found.hold.abstained && !found.hold.released)
            .filter(|found| choice.admits_hold(&found.hold.tags, found.hold.without_target))
            .filter(|found| !found.on.iter().any(|on| walked.contains(on)))
            .map(|found| found.hold.id.clone())
            .collect()
    }

    /// The hold `id` as the reading in hand has it, with the nodes it is in
    /// force on, while it is in force, does not fail the overall result,
    /// and the reviewer has neither abstained on it nor released it.
    fn beside(&self, id: &str) -> Option<(HoldData, Vec<String>)> {
        let page = &self.reading.page;
        let failing = &page.snapshot.failing_holds;
        holds_of_the_page(&page.snapshot.nodes, failing)
            .into_iter()
            .find(|found| found.hold.id == id && !found.hold.abstained && !found.hold.released)
            .map(|found| (found.hold.clone(), found.on))
    }

    /// Asks about each hold of `asked` on its own: shown with who placed
    /// it, on what, why, where it is in force now and the text it was
    /// placed on, it takes a release or an abstain. No judgement is asked
    /// on the nodes it is in force on, which the filter does not list; and
    /// it is not turned into a defeater here, which is written on a node
    /// that is on screen.
    fn holds_beside_the_walk(&mut self, asked: Vec<String>) -> io::Result<Flow> {
        for id in asked {
            // Set when what was chosen for the hold was not recorded on a
            // project that had changed.
            let mut tried = false;
            while let Some((hold, on)) = self.beside(&id) {
                let Ok(named) = hold.id.parse::<RecordId>() else {
                    break;
                };
                self.show_beside(&hold, &on)?;
                let operation = match self.choose(&[RELEASE_HOLD, ABSTAIN, SKIP, QUIT])? {
                    'l' => match self.required_comment("a release must say why")? {
                        Some(comment) => Operation::Release {
                            hold: named,
                            comment: Some(comment),
                        },
                        None => break,
                    },
                    'b' => Operation::AbstainOnHold {
                        hold: named,
                        comment: None,
                    },
                    's' => break,
                    _ => return Ok(Flow::Quit),
                };
                match self.record(operation, None)? {
                    Tried::Again => tried = true,
                    Tried::Lost => return Ok(Flow::Quit),
                    _ => break,
                }
            }
            // The change may have made the hold one that fails the overall
            // result — the node it was on is gone, say. The holds of that
            // kind were asked about before these, so it would be asked
            // about by nothing: it is asked about here, as those are, with
            // a reattachment among what it takes.
            if tried && self.failing(&id).is_some() {
                self.asked_at_start.insert(id.clone());
                if self.failing_hold(&id)? == Flow::Quit {
                    return Ok(Flow::Quit);
                }
            }
        }
        Ok(Flow::On)
    }

    fn show_beside(&mut self, hold: &HoldData, on: &[String]) -> io::Result<()> {
        let screen = self.screen();
        let rule = screen.dim();
        let header = format!(
            "{} {} ",
            rule.apply_to("──"),
            screen
                .group(Group::OnHold)
                .apply_to("Hold on a node that is not listed")
        );
        let fill = screen
            .width
            .saturating_sub(console::measure_text_width(&header));
        writeln!(self.out, "\n{header}{}", rule.apply_to("─".repeat(fill)))?;
        writeln!(
            self.out,
            "  {} by {} on {}: {} ({})",
            screen.shown(&hold.id),
            screen.shown(&hold.by.to_string()),
            screen.shown(&hold.target),
            screen.shown(&hold.comment),
            screen.shown(&crate::eval::place_of_a_hold(hold.without_target, on))
        )?;
        // The `hold` rules that leave it out are those of every node it is
        // in force on, not of the first alone.
        let page = &self.reading.page;
        let notes: Vec<String> =
            holds_of_the_page(&page.snapshot.nodes, &page.snapshot.failing_holds)
                .into_iter()
                .find(|found| found.hold.id == hold.id)
                .map_or_else(Vec::new, |found| {
                    crate::eval::hold_notes(&hold.unmet, found.left_out.iter().copied())
                });
        for note in notes {
            writeln!(self.out, "    {}", screen.shown(&note))?;
        }
        self.text_as_it_was(hold.text.as_ref())?;
        writeln!(self.out)
    }

    /// Prompts with `offers` until one of them is answered, and returns its
    /// key; end of input is a quit.
    fn choose(&mut self, offers: &[Offer]) -> io::Result<char> {
        choose(self.session, self.out, offers)
    }

    /// A comment that may be left empty.
    fn optional_comment(&mut self) -> io::Result<Option<String>> {
        write!(self.out, "comment (optional) > ")?;
        self.out.flush()?;
        Ok(read_answer(self.session)?.filter(|comment| !comment.is_empty()))
    }

    /// A comment that is required; `None`, which is said, when none is
    /// given.
    fn required_comment(&mut self, why: &str) -> io::Result<Option<String>> {
        let comment = prompt_comment(self.session, why, self.out)?;
        if comment.is_none() {
            writeln!(self.out, "no comment given; skipped")?;
        }
        Ok(comment)
    }

    /// Takes a new reading of the project. When it cannot be read as one to
    /// review, that is said and the session is at its end.
    fn read(&mut self) -> io::Result<()> {
        self.readings += 1;
        if let Some(reading) = read_again(self.project_dir, self.request, self.err, self.color)? {
            self.reading = reading;
        } else {
            self.failed += 1;
            self.lost = true;
        }
        Ok(())
    }

    /// Records `operation` on the reading in hand, conditional on
    /// `expected` when it is on a node, and says what came of it. A record
    /// the rules take only with a reason is asked for the reason and tried
    /// again with it.
    fn record(
        &mut self,
        mut operation: Operation,
        expected: impl Into<Expected>,
    ) -> io::Result<Tried> {
        let screen = self.screen();
        let expected = expected.into();
        loop {
            // Where a hold about to be released is in force, read before
            // it ends.
            let (released, released_on) = match &operation {
                Operation::Release { hold, .. } => {
                    (Some(hold.to_string()), self.in_force_on(&hold.to_string()))
                }
                _ => (None, Vec::new()),
            };
            let timestamp = (self.session.now)();
            let outcome = core_review::apply(
                &self.reading.reviewer(self.request),
                self.project_dir,
                &self.reading.argument,
                expected,
                operation.clone(),
                timestamp,
            );
            match outcome {
                Ok(records) => {
                    let records = records.into_nodes();
                    let screen = self.screen();
                    for record in &records {
                        writeln!(self.out, "{}", record_line(record, screen))?;
                    }
                    // A hold on a text that stands in several places is a
                    // hold for each: that is said, and they are the
                    // reviewer's own, not ones that were already there.
                    if let Some(line) = places_line(&records) {
                        writeln!(self.out, "{line}")?;
                    }
                    if matches!(operation, Operation::Hold { .. }) {
                        self.placed
                            .extend(records.iter().map(|record| record.id().to_string()));
                    }
                    self.recorded += 1;
                    self.read()?;
                    if self.lost {
                        return Ok(Tried::Lost);
                    }
                    // Said from the reading the next prompt is made on, so
                    // that the two agree.
                    for line in
                        remaining_on(&self.reading.page.snapshot.nodes, &released_on, screen)
                    {
                        writeln!(self.out, "{line}")?;
                    }
                    if let Some(released) = &released {
                        let snapshot = &self.reading.page.snapshot;
                        for line in stays_in_force(snapshot, released, screen)
                            .into_iter()
                            .chain(covering_on(snapshot, released, screen))
                        {
                            writeln!(self.out, "{line}")?;
                        }
                    }
                    return Ok(Tried::Recorded(records));
                }
                // A further record of this reviewer on the target must say
                // why. Nothing was written: the reason is asked for, and
                // the same operation is tried again with it.
                Err(DecideError::Refused(refusal @ Refusal::CommentRequiredAgain { .. }))
                    if comment_of(&operation).is_none() =>
                {
                    writeln!(self.out, "{}", screen.shown(&refusal.to_string()))?;
                    let Some(reason) = self.required_comment("a further record must say why")?
                    else {
                        return Ok(Tried::GivenUp);
                    };
                    operation = with_comment(operation, reason);
                }
                Err(error) => return self.not_recorded(&error),
            }
        }
    }

    /// Says what follows from an operation that was not recorded.
    fn not_recorded(&mut self, error: &DecideError) -> io::Result<Tried> {
        let screen = self.screen();
        // Whether a refusal is a failure is known once the project is read
        // again: the rule may have read a record that landed after the
        // target was shown.
        let shown = self.reading.page.clone();
        let changed = has_changed(error);
        let refused = matches!(error, DecideError::Refused(_));
        self.read()?;
        if self.lost {
            fail(&error.to_string(), self.err, self.color)?;
            return Ok(Tried::Lost);
        }
        if changed || (refused && self.reading.page != shown) {
            writeln!(
                self.out,
                "{}; the project has changed since this was shown: showing it again as it \
                 reads now",
                screen.shown(&error.to_string())
            )?;
            return Ok(Tried::Again);
        }
        // Said next to the prompt it answers, and the command fails: a
        // decision that was taken and not kept must not exit zero.
        fail(&error.to_string(), self.err, self.color)?;
        self.err.flush()?;
        self.failed += 1;
        Ok(Tried::Failed)
    }

    /// Asks for a defeater: its id, its text and, when it has one, the
    /// phase of its `until:`. `initial` is the text it has when none is
    /// typed: the comment of the hold it is written from. `None`, which is
    /// said, when no id or no text is given.
    fn new_defeater(&mut self, initial: Option<&str>) -> io::Result<Option<Written>> {
        let screen = self.screen();
        write!(self.out, "defeater id > ")?;
        self.out.flush()?;
        let Some(id) = read_answer(self.session)?.filter(|id| !id.is_empty()) else {
            writeln!(self.out, "no id given; skipped")?;
            return Ok(None);
        };
        if let Some(initial) = initial {
            writeln!(
                self.out,
                "text (an empty line ends it; none keeps the comment of the hold: {})",
                screen.shown(initial)
            )?;
        } else {
            writeln!(self.out, "text (an empty line ends it)")?;
        }
        let mut lines: Vec<String> = Vec::new();
        loop {
            write!(self.out, "> ")?;
            self.out.flush()?;
            match read_answer(self.session)? {
                Some(line) if !line.is_empty() => lines.push(line),
                // An empty line ends the text.
                Some(_) => break,
                // The end of the input ends nothing: no defeater is written
                // from a text that was cut off.
                None => return self.cut_off(),
            }
        }
        let description = match (lines.is_empty(), initial) {
            (false, _) => lines.join("\n"),
            (true, Some(initial)) => initial.to_owned(),
            (true, None) => {
                writeln!(self.out, "no text given; skipped")?;
                return Ok(None);
            }
        };
        let until = match self.deadline()? {
            Deadline::Phase(phase) => Some(phase),
            Deadline::None => None,
            Deadline::InputEnded => return self.cut_off(),
        };
        Ok(Some(Written {
            id,
            description,
            until,
        }))
    }

    /// Says that the input ended while a defeater was being typed, and
    /// that none is written.
    fn cut_off(&mut self) -> io::Result<Option<Written>> {
        writeln!(self.out, "\nthe input ended; no defeater is written")?;
        Ok(None)
    }

    /// Asks which phase the `until:` of a new defeater names: one of the
    /// project's phases, in their order, or none, which an empty line is.
    /// The phase is chosen by its number, so one the project does not have
    /// cannot be given. A phase whose name an `until:` cannot be written
    /// with is not offered, and is named as left out. A project with no
    /// phase to offer is not asked.
    ///
    /// The end of the input before an answer is no answer, and not the
    /// empty one.
    fn deadline(&mut self) -> io::Result<Deadline> {
        let screen = self.screen();
        // A deadline that has passed is none: a node past its `until:` takes
        // no record. The phases from the current one on are offered, as the
        // core gives them to every front end.
        let Deadlines {
            offered: phases,
            passed,
            unnamable: left_out,
            ..
        } = Deadlines::of(&self.reading.argument.manifest.phases);
        let passed: Vec<String> = passed
            .iter()
            .map(|phase| format!("`{}`", screen.shown(phase)))
            .collect();
        if !passed.is_empty() {
            writeln!(
                self.out,
                "not offered, since the project is past them: {}",
                passed.join(", ")
            )?;
        }
        if !left_out.is_empty() {
            let named: Vec<String> = left_out
                .iter()
                .map(|phase| format!("`{}`", screen.shown(phase)))
                .collect();
            writeln!(
                self.out,
                "not offered, since an `until:` cannot be written with the name: {}",
                named.join(", ")
            )?;
        }
        if phases.is_empty() {
            return Ok(Deadline::None);
        }
        let choices: Vec<String> = std::iter::once("[0] none".to_owned())
            .chain(
                phases
                    .iter()
                    .enumerate()
                    .map(|(index, phase)| format!("[{}] {}", index + 1, screen.shown(phase))),
            )
            .collect();
        writeln!(self.out, "until: {}", choices.join("  "))?;
        loop {
            write!(self.out, "until (a number; none when empty) > ")?;
            self.out.flush()?;
            let Some(answer) = read_answer(self.session)? else {
                return Ok(Deadline::InputEnded);
            };
            if answer.is_empty() {
                return Ok(Deadline::None);
            }
            match answer.parse::<usize>() {
                Ok(0) => return Ok(Deadline::None),
                Ok(chosen) if chosen <= phases.len() => {
                    return Ok(Deadline::Phase(phases[chosen - 1].clone()));
                }
                _ => writeln!(
                    self.out,
                    "please answer a number from 0 to {}",
                    phases.len()
                )?,
            }
        }
    }

    /// Asks which phase the reviewer gives their acceptance until: one of
    /// `phases`, those from the current one on, by its number, or none,
    /// which an empty line is. The record then no longer counts once the
    /// project is past the phase.
    fn own_until(&mut self, phases: &[String]) -> io::Result<Deadline> {
        let screen = self.screen();
        let choices: Vec<String> = std::iter::once("[0] none".to_owned())
            .chain(
                phases
                    .iter()
                    .enumerate()
                    .map(|(index, phase)| format!("[{}] {}", index + 1, screen.shown(phase))),
            )
            .collect();
        writeln!(self.out, "until: {}", choices.join("  "))?;
        loop {
            write!(self.out, "until (a number; none when empty) > ")?;
            self.out.flush()?;
            let Some(answer) = read_answer(self.session)? else {
                writeln!(self.out, "\nthe input ended; nothing is recorded")?;
                return Ok(Deadline::InputEnded);
            };
            if answer.is_empty() {
                return Ok(Deadline::None);
            }
            match answer.parse::<usize>() {
                Ok(0) => return Ok(Deadline::None),
                Ok(chosen) if chosen <= phases.len() => {
                    return Ok(Deadline::Phase(phases[chosen - 1].clone()));
                }
                _ => writeln!(
                    self.out,
                    "please answer a number from 0 to {}",
                    phases.len()
                )?,
            }
        }
    }

    /// Writes `written` as a defeater on the node `on`, shown with the hash
    /// `expected`, and, with `from_hold`, releases the hold it is written
    /// from: the block, the reviewer's hold on it and the release in one
    /// write. A defeater that cannot be written as it was typed is said,
    /// and is not a failure of the session.
    fn raise(
        &mut self,
        on: &str,
        written: Written,
        expected: Expected,
        from_hold: Option<RecordId>,
    ) -> io::Result<Tried> {
        let screen = self.screen();
        let raise = core_review::Raise {
            on: on.to_owned(),
            id: written.id,
            description: written.description,
            until: written.until,
            from_hold,
        };
        let timestamp = (self.session.now)();
        let outcome = core_review::apply(
            &self.reading.reviewer(self.request),
            self.project_dir,
            &self.reading.argument,
            expected,
            Operation::Raise(raise.clone()),
            timestamp,
        );
        match outcome {
            Ok(records) => {
                let records = records.into_nodes();
                let screen = self.screen();
                let attacked = self
                    .reading
                    .argument
                    .view
                    .node(on)
                    .map_or_else(|| on.to_owned(), |node| screen.target(node.mode, on));
                writeln!(
                    self.out,
                    "wrote defeater {} on {attacked}",
                    screen.target(Mode::Fiat, &raise.id)
                )?;
                for record in &records {
                    writeln!(self.out, "{}", record_line(record, screen))?;
                }
                self.recorded += 1;
                // The hold on the new defeater is the reviewer's own, just
                // placed: it is not shown to them as one that was already
                // there. The release of a hold it was written from is no
                // hold.
                self.placed.extend(
                    records
                        .iter()
                        .filter(|record| record.label() == Label::Hold)
                        .map(|record| record.id().to_string()),
                );
                // The node it was written on reads differently now: it is
                // shown once more, also when nothing is left to decide on
                // it as it reads.
                self.edited = true;
                self.read()?;
                Ok(if self.lost {
                    Tried::Lost
                } else {
                    Tried::Recorded(records)
                })
            }
            Err(DecideError::Raise(error)) => {
                writeln!(self.out, "{}", screen.shown(&error.to_string()))?;
                Ok(Tried::GivenUp)
            }
            Err(error) => {
                let left = left_by(
                    &error,
                    &raise,
                    &self.reading.store,
                    self.project_dir,
                    &self.request.approver,
                );
                let tried = self.not_recorded(&error)?;
                if let Some(left) = left {
                    writeln!(self.err, "{left}")?;
                    self.err.flush()?;
                }
                Ok(tried)
            }
        }
    }

    /// The nodes the hold `id` is in force on in the reading in hand.
    fn in_force_on(&self, id: &str) -> Vec<String> {
        self.reading
            .page
            .snapshot
            .nodes
            .iter()
            .filter(|node| node.holds.iter().any(|hold| hold.id == id))
            .map(|node| node.id.clone())
            .collect()
    }

    /// The holds that fail the overall result come first: none of them is
    /// dealt with in the local view of a target. Each is shown with who
    /// placed it, its comment and the text as it was, and takes a release,
    /// a reattachment or an abstain. One the reviewer has abstained on is
    /// not asked about again.
    fn holds_without_a_target(&mut self) -> io::Result<Flow> {
        let asked: Vec<String> = self
            .reading
            .page
            .snapshot
            .failing_holds
            .iter()
            .filter(|hold| {
                self.request
                    .choice
                    .admits_hold(&hold.tags, hold.without_target)
            })
            .filter(|hold| !dealt_with(hold))
            .map(|hold| hold.id.clone())
            .collect();
        // None of them is asked about again on a node it is in force on.
        self.asked_at_start.extend(asked.iter().cloned());
        for id in asked {
            if self.failing_hold(&id)? == Flow::Quit {
                return Ok(Flow::Quit);
            }
        }
        Ok(Flow::On)
    }

    /// Asks about the hold `id` while it fails the overall result and the
    /// reviewer has not abstained on it: it takes a release, a reattachment
    /// or an abstain, and is shown again when what was chosen was not
    /// recorded on a project that had changed.
    fn failing_hold(&mut self, id: &str) -> io::Result<Flow> {
        while let Some(hold) = self.failing(id) {
            self.show_failing(&hold)?;
            let Ok(named) = hold.id.parse::<RecordId>() else {
                break;
            };
            let operation =
                match self.choose(&[RELEASE_HOLD, REATTACH_HOLD, ABSTAIN, SKIP, QUIT])? {
                    'l' => match self.required_comment("a release must say why")? {
                        Some(comment) => Operation::Release {
                            hold: named,
                            comment: Some(comment),
                        },
                        None => break,
                    },
                    'e' => match self.destination(&hold)? {
                        Some((to, expected)) => {
                            let comment = self.optional_comment()?;
                            let operation = Operation::Reattach {
                                hold: named,
                                to,
                                comment,
                            };
                            // The destination as it was offered: its hash, and
                            // the side of the hold, which it is on.
                            let shown = Expected {
                                view_hash: expected,
                                side: Some(hold.side),
                            };
                            match self.record(operation, shown)? {
                                Tried::Again => continue,
                                Tried::Lost => return Ok(Flow::Quit),
                                _ => break,
                            }
                        }
                        None => break,
                    },
                    'b' => Operation::AbstainOnHold {
                        hold: named,
                        comment: None,
                    },
                    's' => break,
                    _ => return Ok(Flow::Quit),
                };
            match self.record(operation, None)? {
                Tried::Again => {}
                Tried::Lost => return Ok(Flow::Quit),
                _ => break,
            }
        }
        Ok(Flow::On)
    }

    /// The hold `id` as the reading in hand has it, while it fails the
    /// overall result and the reviewer has not abstained on it.
    fn failing(&self, id: &str) -> Option<FailingHold> {
        self.reading
            .page
            .snapshot
            .failing_holds
            .iter()
            .find(|hold| hold.id == id && !dealt_with(hold))
            .filter(|hold| self.choice.admits_hold(&hold.tags, hold.without_target))
            .cloned()
    }

    fn show_failing(&mut self, hold: &FailingHold) -> io::Result<()> {
        let screen = self.screen();
        let rule = screen.dim();
        // A hold whose own node is gone has no target; one that is still in
        // force somewhere fails for a branch it lost.
        let gone = !self
            .reading
            .page
            .snapshot
            .nodes
            .iter()
            .any(|node| format!("{}:{}", node.mode.name(), node.id) == hold.target);
        let name = if gone {
            "Hold without a target"
        } else {
            "Hold that fails the overall result"
        };
        let header = format!(
            "{} {} ",
            rule.apply_to("──"),
            screen.group(Group::OnHold).apply_to(name)
        );
        let fill = screen
            .width
            .saturating_sub(console::measure_text_width(&header));
        writeln!(self.out, "\n{header}{}", rule.apply_to("─".repeat(fill)))?;
        write_failing_hold(hold, &self.reading.page.snapshot.nodes, screen, self.out)?;
        self.text_as_it_was(hold.text.as_ref())?;
        writeln!(self.out)
    }

    /// The local view a hold was placed on, as far as the terminal shows
    /// it: its description, or that it is not stored.
    fn text_as_it_was(&mut self, text: Option<&StoredView>) -> io::Result<()> {
        let screen = self.screen();
        let Some(text) = text else {
            return writeln!(self.out, "    the text it was placed on is not stored");
        };
        writeln!(self.out, "    the text it was placed on:")?;
        let lines = wrap(
            &text.description,
            screen.width.saturating_sub(4 + 4),
            screen,
        );
        for line in frame(&lines, None, &[], Frame::Child, screen) {
            writeln!(self.out, "    {line}")?;
        }
        Ok(())
    }

    /// Asks which node `hold` is reattached to, among the nodes of its side
    /// that take a record, and returns it with the hash its local view has:
    /// `None` when none is named.
    fn destination(
        &mut self,
        hold: &FailingHold,
    ) -> io::Result<Option<(String, Option<ViewHash>)>> {
        let screen = self.screen();
        let offered: Vec<(String, Option<ViewHash>)> = {
            let page = &self.reading.page;
            page.targets
                .iter()
                .filter_map(|id| page.snapshot.nodes.iter().find(|node| &node.id == id))
                .filter(|node| node.side == Some(hold.side))
                .map(|node| (node.id.clone(), hash_of(node)))
                .collect()
        };
        if offered.is_empty() {
            writeln!(
                self.out,
                "no node of the {} side takes a hold",
                hold.side.name()
            )?;
            return Ok(None);
        }
        let ids: Vec<&str> = offered.iter().map(|(id, _)| id.as_str()).collect();
        writeln!(
            self.out,
            "nodes of the {} side: {}",
            hold.side.name(),
            screen.shown(&ids.join(", "))
        )?;
        loop {
            write!(self.out, "reattach to > ")?;
            self.out.flush()?;
            let Some(named) = read_answer(self.session)?.filter(|named| !named.is_empty()) else {
                writeln!(self.out, "no node given; skipped")?;
                return Ok(None);
            };
            if let Some(found) = offered.iter().find(|(id, _)| *id == named) {
                return Ok(Some(found.clone()));
            }
            writeln!(
                self.out,
                "`{}` is not a node of the {} side",
                screen.shown(&named),
                hold.side.name()
            )?;
        }
    }

    /// Walks `walked`, one target at a time.
    fn targets(&mut self, walked: &[String], all: bool) -> io::Result<()> {
        let mut remaining: VecDeque<String> = walked.iter().cloned().collect();
        // Every target the walk has taken up, shown or still to show.
        let mut taken: HashSet<String> = walked.iter().cloned().collect();
        let mut shown = 0usize;
        while let Some(id) = remaining.pop_front() {
            shown += 1;
            let total = shown + remaining.len();
            let read_before = self.readings;
            if self.target(&id, (shown, total), all)? == Flow::Quit || self.lost {
                break;
            }
            // What follows looks at the project as it reads now, and a
            // skip changes nothing: it is done only when the project was
            // read again.
            if self.readings == read_before {
                continue;
            }
            if all {
                // A walk of every target takes up one that has appeared: a
                // defeater that was raised is walked next, before the
                // targets that were to follow.
                let new: Vec<String> = self
                    .new_targets()
                    .into_iter()
                    .filter(|id| taken.insert(id.clone()))
                    .collect();
                for id in new.into_iter().rev() {
                    remaining.push_front(id);
                }
            } else {
                // A record can settle more than its own target: an acceptance
                // counts for every node with the same kind and local view.
                let screen = self.screen();
                let open: HashSet<&str> = self
                    .reading
                    .page
                    .queue
                    .items
                    .iter()
                    .filter(|item| item.state.takes_decision())
                    .map(|item| item.id.as_str())
                    .collect();
                let (kept, settled): (VecDeque<String>, VecDeque<String>) = remaining
                    .drain(..)
                    .partition(|id| open.contains(id.as_str()));
                for id in settled {
                    if let Some(node) = self.reading.argument.view.node(&id) {
                        writeln!(self.out, "{}", settled_line(node.mode, &id, screen))?;
                    }
                }
                remaining = kept;
            }
        }
        Ok(())
    }

    /// The targets a walk of every target takes up when the project is
    /// read again, in the order of the review: every node a record can be
    /// made on. Those it has taken up already are the caller's to leave
    /// out.
    fn new_targets(&self) -> Vec<String> {
        // Under a filter, those that carry every tag, as when the walk
        // started.
        self.walked_targets(true)
    }

    /// One target, through the five steps.
    fn target(&mut self, id: &str, place: (usize, usize), all: bool) -> io::Result<Flow> {
        // The holds of the node this visit has gone through: one that was
        // left as it is is not shown again when the node is.
        let mut passed: HashSet<String> = HashSet::new();
        loop {
            // Step 1: the local view, and the judgement.
            let Some(shown) = self.show(id, place, all)? else {
                return Ok(Flow::On);
            };
            let judgement = match self.judgement(&shown)? {
                // A defeater is written on the node. The local view has
                // changed: it is shown again with the defeater in it, and
                // the judgement is asked again.
                Judgement::Defeater(written) => {
                    if self.raise(id, written, shown.expected(), None)? == Tried::Lost {
                        return Ok(Flow::Quit);
                    }
                    continue;
                }
                judgement => judgement,
            };
            if matches!(judgement, Judgement::Quit) {
                return Ok(Flow::Quit);
            }
            // Step 2: a hold, an abstain or a dismissal is recorded at once.
            let mut placed = None;
            if let Some(operation) = at_once(&judgement, id) {
                match self.record(operation, shown.expected())? {
                    Tried::Recorded(records) => placed = records.first().map(Record::id),
                    Tried::Again => continue,
                    Tried::GivenUp | Tried::Failed => return Ok(Flow::On),
                    Tried::Lost => return Ok(Flow::Quit),
                }
            }
            // Steps 3 and 4: each hold already in force on the node.
            match self.holds_on(id, placed, &mut passed, shown.expected())? {
                Holds::Quit => return Ok(Flow::Quit),
                // A hold was turned into a defeater, or was to be: the
                // local view is not, or may not be, the one on screen. It
                // is shown again, with the defeater in it when one was
                // written, and the judgement is asked again first —
                // whatever it was before, and also when there was none.
                Holds::Again => continue,
                Holds::Done => {}
            }
            // Step 5: the accept or the resolved, when no hold is left.
            let Judgement::Accept { comment, until } = judgement else {
                return Ok(Flow::On);
            };
            let label = shown.side.map_or(Label::Accept, Label::acceptance_on);
            // The holds were gone through on readings taken after the
            // target was shown. What was recorded there stays; the acceptance
            // is for the target as the last of them has it.
            if let Some(why) = self.takes_no_acceptance(id) {
                writeln!(
                    self.out,
                    "no {} recorded: {} {why}",
                    label.name(),
                    self.screen().target(shown.mode, id)
                )?;
                return Ok(Flow::On);
            }
            // A hold the `hold` rules of the node leave out stops nothing
            // there (`policy-language.md`, Holds): it stays listed, and
            // does not keep the acceptance from being recorded, as the
            // core does not refuse it for such a hold.
            let held = |walk: &Self| -> Vec<String> {
                walk.holds_of(id)
                    .iter()
                    .filter(|hold| hold.left_out_by.is_empty())
                    .map(|hold| hold.id.clone())
                    .collect()
            };
            if !held(self).is_empty() {
                // Nothing is written on this way out, so nothing would say
                // that the holds are not what the reading has: another
                // reviewer may have released one meanwhile. The project is
                // read once more, and the target shown again when they
                // are not.
                let before = held(self);
                self.read()?;
                if self.lost {
                    return Ok(Flow::Quit);
                }
                if held(self) != before {
                    writeln!(
                        self.out,
                        "the holds on {} have changed since they were shown: showing it again \
                         as it reads now",
                        self.screen().target(shown.mode, id)
                    )?;
                    continue;
                }
                writeln!(
                    self.out,
                    "no {} recorded: {} on {}",
                    label.name(),
                    match before.len() {
                        1 => "1 hold remains".to_owned(),
                        count => format!("{count} holds remain"),
                    },
                    self.screen().target(shown.mode, id)
                )?;
                return Ok(Flow::On);
            }
            let operation = Operation::Accept {
                target: id.to_owned(),
                comment,
                until,
            };
            match self.record(operation, shown.expected())? {
                // The local view is not the one the judgement was made on:
                // it is shown again, and the judgement asked again.
                Tried::Again => {}
                Tried::Lost => return Ok(Flow::Quit),
                _ => return Ok(Flow::On),
            }
        }
    }

    /// Why the reading in hand takes no acceptance of the target `id`, in
    /// words that follow its name: it is gone from the argument, or it is
    /// blocked. `None` when it takes one.
    fn takes_no_acceptance(&self, id: &str) -> Option<String> {
        if self.reading.argument.view.node(id).is_none() {
            return Some("is no longer in the argument".to_owned());
        }
        // One reason on the line, or each on a line of its own below it.
        self.blocked(id).map(|reasons| match reasons {
            [reason] => format!(
                "takes no decision now: {}",
                blocked_line(reason, self.screen())
            ),
            _ => reasons
                .iter()
                .fold("takes no decision now:".to_owned(), |said, reason| {
                    format!("{said}\n  {}", blocked_line(reason, self.screen()))
                }),
        })
    }

    /// Every reason the reading in hand lists the target `id` as blocked
    /// for, when it does.
    fn blocked(&self, id: &str) -> Option<&[BlockedReason]> {
        self.reading
            .page
            .queue
            .blocked
            .iter()
            .find(|blocked| blocked.id == id)
            .map(|blocked| blocked.reasons.as_slice())
    }

    /// The holds in force on the node `id` in the reading in hand.
    fn holds_of(&self, id: &str) -> &[HoldData] {
        self.reading
            .page
            .snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .map_or(&[], |node| node.holds.as_slice())
    }

    /// Steps 3 and 4: each hold in force on the node `id` that the reviewer
    /// has not abstained on, one at a time, with what is chosen for it
    /// recorded before the next is shown. `placed` is the hold this session
    /// has just recorded on the node, which is not one that was already
    /// there. A hold that fails the overall result was asked about when
    /// the session started and is not asked about here; left in force, it
    /// still keeps an acceptance from being recorded.
    ///
    /// `shown` is what the reviewer was shown of the node: a defeater a
    /// hold is turned into is written on the node as that, and on nothing
    /// they have not seen. After a conversion, recorded or not, the node
    /// is to be shown again.
    fn holds_on(
        &mut self,
        id: &str,
        placed: Option<RecordId>,
        passed: &mut HashSet<String>,
        shown: Expected,
    ) -> io::Result<Holds> {
        let screen = self.screen();
        let placed = placed.map(|placed| placed.to_string());
        // The next hold is taken from the reading in hand, which is a new
        // one after every record that was tried: a hold another reviewer
        // placed meanwhile is asked about too. While the reading is the
        // same, the holds are gone through in their order without being
        // looked at twice; after a new one, from the first again, leaving
        // out those gone through in this visit. A hold that was asked
        // about when the session started is not asked about here; one that
        // came to fail the overall result since is.
        let (mut from, mut read) = (0usize, self.readings);
        loop {
            if self.readings != read {
                (from, read) = (0, self.readings);
            }
            // Only the hold that is asked about is copied out of the page.
            let next = self
                .holds_of(id)
                .iter()
                .enumerate()
                .skip(from)
                .find(|(_, hold)| {
                    !hold.abstained
                        && !hold.released
                        && Some(&hold.id) != placed.as_ref()
                        && !self.placed.contains(&hold.id)
                        && !self.asked_at_start.contains(&hold.id)
                        && !passed.contains(&hold.id)
                        // Under a filter, the holds it lists: those recorded
                        // on a node that carried every tag. One that is left
                        // out here still keeps an acceptance from being
                        // recorded.
                        && self.choice.admits_hold(&hold.tags, hold.without_target)
                })
                .map(|(index, hold)| (index, hold.clone()));
            let Some((index, hold)) = next else {
                break;
            };
            from = index + 1;
            let Ok(named) = hold.id.parse::<RecordId>() else {
                passed.insert(hold.id);
                continue;
            };
            writeln!(
                self.out,
                "  hold {} by {} on {}: {}",
                screen.shown(&hold.id),
                screen.shown(&hold.by.to_string()),
                screen.shown(&hold.target),
                screen.shown(&hold.comment)
            )?;
            for note in hold_notes_here(&hold) {
                writeln!(self.out, "    {}", screen.shown(&note))?;
            }
            self.text_as_it_was(hold.text.as_ref())?;
            let offers = [RELEASE_HOLD, ABSTAIN, TURN_INTO_DEFEATER, SKIP, QUIT];
            let operation = match self.choose(&offers)? {
                'l' => self
                    .required_comment("a release must say why")?
                    .map(|comment| Operation::Release {
                        hold: named,
                        comment: Some(comment),
                    }),
                'b' => Some(Operation::AbstainOnHold {
                    hold: named,
                    comment: None,
                }),
                // The defeater is written from the hold, whose comment is
                // its text unless another is typed, and the hold is
                // released in the same write.
                't' => {
                    // A comment is plain text, and the text of a block is
                    // not: `{$name}` in it is read as the name of a value.
                    // Such a comment is not written as it is; the reviewer
                    // types what the defeater says.
                    let default = match inka_core::defeater_notes::comment_not_text(&hold.comment) {
                        Some(why) => {
                            writeln!(self.out, "{why}")?;
                            None
                        }
                        None => Some(hold.comment.as_str()),
                    };
                    let Some(written) = self.new_defeater(default)? else {
                        passed.insert(hold.id);
                        continue;
                    };
                    return Ok(match self.raise(id, written, shown, Some(named))? {
                        Tried::Lost => Holds::Quit,
                        // Recorded, the hold is released. Not recorded, the
                        // node is shown again, and this hold after it: it
                        // was not gone through.
                        _ => Holds::Again,
                    });
                }
                's' => None,
                _ => return Ok(Holds::Quit),
            };
            let Some(operation) = operation else {
                passed.insert(hold.id);
                continue;
            };
            match self.record(operation, None)? {
                // Not recorded on a project that changed: the hold is asked
                // about again, as the reading in hand has it.
                Tried::Again => {}
                Tried::Lost => return Ok(Holds::Quit),
                _ => {
                    passed.insert(hold.id);
                }
            }
        }
        Ok(Holds::Done)
    }

    /// Step 1, its first half: shows the target `id` as the reading in hand
    /// has it. `None`, which is said, when it takes no decision any more.
    fn show(&mut self, id: &str, place: (usize, usize), all: bool) -> io::Result<Option<Shown>> {
        let screen = self.screen();
        let reading = &self.reading;
        let view = &reading.argument.view;
        let queued = reading.target(id).map(|(item, _)| item);
        let found = view.node(id).zip(
            reading
                .page
                .snapshot
                .nodes
                .iter()
                .find(|node| node.id == id),
        );
        // With `--all` a target the reviewer has judged is shown too, and
        // one the reading lists as blocked is not: no record is taken on it.
        // So is, once, a target a defeater was just written on: its view
        // is another, and may be one the reviewer's judgement on an
        // identical node elsewhere already covers.
        let edited = std::mem::take(&mut self.edited);
        let offered = queued.is_some() || ((all || edited) && self.blocked(id).is_none());
        // Under a filter, a target is one that carries every tag as the
        // project reads now: one that lost a tag since the walk was built
        // is left out, which is said.
        let in_states =
            queued.is_none_or(|item| self.choice.in_states(StateFilter::of(&item.state)));
        if let Some(node) = view.node(id)
            && offered
            && !(self.choice.admits_node(node) && in_states)
        {
            writeln!(
                self.out,
                "{}",
                untagged_line(node.mode, id, &self.choice, screen)
            )?;
            return Ok(None);
        }
        let Some((node, data)) = found.filter(|_| offered) else {
            if let Some(node) = view.node(id) {
                writeln!(self.out, "{}", settled_line(node.mode, id, screen))?;
            }
            return Ok(None);
        };
        // The state the queue gives the target, or, for one that is not in
        // the reviewer's queue, the status of the node.
        let heading = match queued {
            Some(item) => {
                let group = Group::of(&item.state);
                Heading {
                    side: node.side,
                    state: group.name(),
                    group,
                    detail: state_detail(&item.state, screen),
                    rules_not_met: rules_not_met(&data.status),
                    without_evidence: data.without_evidence.clone(),
                }
            }
            None => Heading {
                side: node.side,
                state: status_name(&data.status),
                group: match data.status {
                    Status::Established | Status::DefeaterResolved => Group::AcceptedByOthers,
                    _ => Group::OnHold,
                },
                detail: None,
                rules_not_met: rules_not_met(&data.status),
                without_evidence: data.without_evidence.clone(),
            },
        };
        let statuses = statuses_of(&reading.page.snapshot.nodes);
        write_shown(
            node,
            &heading,
            place,
            &data.local,
            &statuses,
            screen,
            self.out,
        )?;
        if let Some(own) = &data.own {
            let comment = own.comment.as_ref().map_or_else(String::new, |comment| {
                format!(": {}", screen.shown(comment))
            });
            let until = own.until.as_ref().map_or_else(String::new, |until| {
                format!(" until {}", screen.shown(until))
            });
            writeln!(
                self.out,
                "  your judgement: {}{until}{comment}\n",
                own.label.name()
            )?;
        }
        if let Some(changed) = &data.changed_since_accepted {
            for line in difference(changed) {
                writeln!(self.out, "  {}", screen.shown(&line))?;
            }
            writeln!(self.out)?;
        }
        Ok(Some(Shown {
            mode: node.mode,
            side: node.side,
            hash: hash_of(data),
            judged: data.own.is_some(),
            takes_resolved: core_review::takes_resolved(node),
            without_evidence: data.without_evidence.is_some(),
        }))
    }

    /// Step 1, its second half: asks for the judgement on the target on
    /// screen, in the words its situation gives.
    fn judgement(&mut self, shown: &Shown) -> io::Result<Judgement> {
        // A target the reviewer has judged takes a change of decision,
        // which must say why.
        let mut why = None;
        // A defeater written on a node of the con side answers it.
        let defeater = if shown.side == Some(Side::Con) {
            ANSWER_DEFEATER
        } else {
            RAISE_DEFEATER
        };
        if shown.judged {
            match self.choose(&[CHANGE_DECISION, defeater, SKIP, QUIT])? {
                'c' => why = Some("a change of decision must say why"),
                'd' => return self.defeater(),
                's' => return Ok(Judgement::None),
                _ => return Ok(Judgement::Quit),
            }
        }
        let plain: &[Offer] = match shown.side {
            // A bind whose evidence is not there takes nothing that agrees
            // to it; a counterclaim of that kind can be dismissed.
            Some(Side::Con) if shown.without_evidence => {
                &[PLACE_HOLD, ABSTAIN, DISMISS, ANSWER_DEFEATER, SKIP, QUIT]
            }
            _ if shown.without_evidence => &[PLACE_HOLD, ABSTAIN, RAISE_DEFEATER, SKIP, QUIT],
            Some(Side::Con) if shown.takes_resolved => &[
                MARK_RESOLVED,
                NOT_RESOLVED,
                ABSTAIN,
                ANSWER_DEFEATER,
                SKIP,
                QUIT,
            ],
            // With nothing listed and no evidence there is no shape to
            // agree to: a resolved is not offered.
            Some(Side::Con) => &[PLACE_HOLD, ABSTAIN, ANSWER_DEFEATER, SKIP, QUIT],
            _ => &[ACCEPT, PLACE_HOLD, ABSTAIN, RAISE_DEFEATER, SKIP, QUIT],
        };
        // In a project with phases, what agrees to the target can be given
        // until one of them: offered directly after it, and out of the way
        // of the keys there were.
        let phases = Deadlines::of(&self.reading.argument.manifest.phases).ahead;
        let mut offers = plain.to_vec();
        let mut agreeing = None;
        if !phases.is_empty() {
            for (acceptance, until) in [
                (ACCEPT, ACCEPT_UNTIL),
                (MARK_RESOLVED, RESOLVED_UNTIL),
                (DISMISS, DISMISS_UNTIL),
            ] {
                if let Some(at) = offers.iter().position(|offer| *offer == acceptance) {
                    offers.insert(at + 1, until);
                    agreeing = Some(acceptance.key);
                }
            }
        }
        let mut chosen = self.choose(&offers)?;
        if chosen == 'd' {
            return self.defeater();
        }
        // The phase first, then what the acceptance without one asks.
        let mut until = None;
        if chosen == 'u' {
            match self.own_until(&phases)? {
                Deadline::Phase(phase) => until = Some(phase),
                Deadline::None => {}
                Deadline::InputEnded => return Ok(Judgement::None),
            }
            chosen = agreeing.expect("offered with what agrees to the target");
        }
        let reason = |walk: &mut Self| -> io::Result<Option<Option<String>>> {
            match why {
                Some(why) => Ok(walk.required_comment(why)?.map(Some)),
                None => Ok(Some(None)),
            }
        };
        Ok(match chosen {
            'a' | 'r' => match reason(self)? {
                Some(comment) => Judgement::Accept { comment, until },
                None => Judgement::None,
            },
            'h' | 'n' => match self.required_comment("a hold must say why")? {
                Some(comment) => Judgement::Hold { comment },
                None => Judgement::None,
            },
            'b' => match reason(self)? {
                Some(comment) => Judgement::Abstain { comment },
                None => Judgement::None,
            },
            'i' => match self.required_comment("a dismissal must say why")? {
                Some(comment) => Judgement::Dismiss { comment, until },
                None => Judgement::None,
            },
            's' => Judgement::None,
            _ => Judgement::Quit,
        })
    }
}

impl<O: Write, E: Write> Walk<'_, '_, '_, O, E> {
    /// The defeater the reviewer writes on the node on screen; no judgement
    /// when none is typed.
    fn defeater(&mut self) -> io::Result<Judgement> {
        Ok(self
            .new_defeater(None)?
            .map_or(Judgement::None, Judgement::Defeater))
    }
}

/// What a write of a defeater that failed has left behind, as the core
/// words it for every front end ([`inka_core::defeater_notes::left_by`]),
/// made safe to print.
pub(super) fn left_by(
    error: &DecideError,
    raise: &core_review::Raise,
    store: &Path,
    project: &Path,
    approver: &str,
) -> Option<String> {
    // Written to standard error: no styling.
    inka_core::defeater_notes::left_by(error, raise, store, project, approver)
        .map(|note| Screen::UNSTYLED.shown(&note))
}

/// What step 1 showed of a target, for the steps that follow.
struct Shown {
    mode: Mode,
    side: Option<Side>,
    /// The hash of the local view that was on screen: a judgement is
    /// recorded only while it is still the target's.
    hash: Option<ViewHash>,
    /// Whether the reviewer has a judgement on the target as it reads.
    judged: bool,
    /// Whether a resolved is offered on it, when it is on the con side.
    takes_resolved: bool,
    /// Whether it is a bind whose evidence is not there, which takes no
    /// accept or resolved and, on the con side, takes a dismissal.
    without_evidence: bool,
}

impl Shown {
    /// What a judgement on the target is held to: the hash that was on
    /// screen, and the side, which decides what an acceptance is.
    fn expected(&self) -> Expected {
        Expected {
            view_hash: self.hash,
            side: self.side,
        }
    }
}

/// The hash of the local view the page shows for `node`.
fn hash_of(node: &NodeData) -> Option<ViewHash> {
    node.view_hash
}

fn comment_of(operation: &Operation) -> Option<&String> {
    match operation {
        Operation::Accept { comment, .. }
        | Operation::Hold { comment, .. }
        | Operation::Abstain { comment, .. }
        | Operation::Dismiss { comment, .. }
        | Operation::AbstainOnHold { comment, .. }
        | Operation::Release { comment, .. }
        | Operation::Reattach { comment, .. } => comment.as_ref(),
        Operation::Register
        | Operation::Cover
        | Operation::Raise(_)
        | Operation::SignAgain { .. } => None,
    }
}

fn with_comment(mut operation: Operation, reason: String) -> Operation {
    match &mut operation {
        Operation::Accept { comment, .. }
        | Operation::Hold { comment, .. }
        | Operation::Abstain { comment, .. }
        | Operation::Dismiss { comment, .. }
        | Operation::AbstainOnHold { comment, .. }
        | Operation::Release { comment, .. }
        | Operation::Reattach { comment, .. } => *comment = Some(reason),
        Operation::Register
        | Operation::Cover
        | Operation::Raise(_)
        | Operation::SignAgain { .. } => {}
    }
    operation
}

/// What changed in a local view since the reviewer accepted it, item by
/// item, each under its own label: the description and the comments line by
/// line, the deadline and the interface hash as what was there and what is
/// there now, and the entries of each list that are gone and that are new.
/// An item that did not change is left out.
fn difference(changed: &ViewDifference) -> Vec<String> {
    let mut lines = vec!["changed since you accepted it:".to_owned()];
    if let Some(description) = &changed.description {
        lines.push("description:".to_owned());
        lines.extend(printed(&description.lines));
    }
    if let Some(deadline) = &changed.deadline {
        // What is there is compared, and written afterwards: an annotation
        // that is not there is `none`, and a phase that is named `none` is
        // set in quotes, so that the two are not one.
        let phase = |until: Option<&str>| match until {
            None => "none".to_owned(),
            Some("none") => "`none`".to_owned(),
            Some(phase) => phase.to_owned(),
        };
        let was = deadline.before.as_ref();
        let now = deadline.now.as_ref();
        let (until_was, until_now) = (
            was.map(|deadline| deadline.until.as_str()),
            now.map(|deadline| deadline.until.as_str()),
        );
        if until_was != until_now {
            lines.push(format!(
                "until: was {}, is now {}",
                phase(until_was),
                phase(until_now)
            ));
        }
        // A mode is never named `none`.
        let (promote_was, promote_now) = (
            was.and_then(|deadline| deadline.promote),
            now.and_then(|deadline| deadline.promote),
        );
        if promote_was != promote_now {
            lines.push(format!(
                "promote: was {}, is now {}",
                promote_was.map_or("none", Mode::name),
                promote_now.map_or("none", Mode::name)
            ));
        }
    }
    for comment in &changed.comments {
        // The anchor is the block, or the property the comment is on.
        if comment.anchor == "block" {
            lines.push("comment on the block:".to_owned());
        } else {
            lines.push(format!("comment on `{}:`:", comment.anchor));
        }
        lines.extend(printed(&comment.lines));
    }
    for (name, list) in [
        ("supporters", &changed.supporters),
        ("defeaters", &changed.defeaters),
    ] {
        if list.is_empty() {
            continue;
        }
        lines.push(format!("{name}:"));
        for entry in &list.removed {
            lines.push(format!(
                "- {}",
                entry_text(&entry.description, entry.comment.as_deref())
            ));
        }
        for entry in &list.added {
            lines.push(format!(
                "+ {}:{} {}",
                entry.kind.name(),
                entry.id,
                entry_text(&entry.description, entry.comment.as_deref())
            ));
        }
    }
    if let Some(hash) = &changed.interface_hash {
        let named = |hash: &Option<String>| hash.clone().unwrap_or_else(|| "none".to_owned());
        lines.push(format!(
            "interface hash: was {}, is now {}",
            named(&hash.before),
            named(&hash.now)
        ));
    }
    if let Some(items) = &changed.items {
        lines.push("items:".to_owned());
        lines.extend(items_difference(items));
    }
    lines
}

/// What changed in the items a node reaches, item by item. The store keeps
/// no id of an item, so an item that changed is found by what stayed: one of
/// the same kind and display name is that item with another body, comment
/// or image; and, among the items no such pairing takes, the one of the same
/// kind at the same place of the table is that item under another name. Of such an item, each thing
/// that changed is said under it: the name as what it was, the body and the
/// comment line by line, the image by its digest. An item with no such
/// counterpart is gone (`-`) or new (`+`). When no item changed, the places
/// of the references did.
pub(super) fn items_difference(changed: &ItemsChange) -> Vec<String> {
    let same = |a: &StoredItem, b: &StoredItem| {
        (a.kind, &a.name, &a.body, &a.comment, &a.image_hash)
            == (b.kind, &b.name, &b.body, &b.comment, &b.image_hash)
    };
    // The items of each table that the other does not hold as they are,
    // with their place in it.
    let mut before: Vec<(usize, &StoredItem)> = changed.before.iter().enumerate().collect();
    let mut now: Vec<(usize, &StoredItem)> = Vec::new();
    for (place, item) in changed.now.iter().enumerate() {
        match before.iter().position(|(_, old)| same(old, item)) {
            Some(found) => {
                before.remove(found);
            }
            None => now.push((place, item)),
        }
    }
    // Every item of the same kind and display name is paired first, over
    // the whole of the two tables; only what is left of each is paired by
    // its place. An item that is new before one that changed then does not
    // take the earlier reading of that one for its own.
    let mut counterparts: Vec<Option<&StoredItem>> = now
        .iter()
        .map(|(_, item)| {
            let found = before
                .iter()
                .position(|(_, old)| old.kind == item.kind && old.name == item.name)?;
            Some(before.remove(found).1)
        })
        .collect();
    for ((place, item), counterpart) in now.iter().zip(&mut counterparts) {
        if counterpart.is_none()
            && let Some(found) = before
                .iter()
                .position(|(at, old)| at == place && old.kind == item.kind)
        {
            *counterpart = Some(before.remove(found).1);
        }
    }
    let mut lines = Vec::new();
    let mut added = Vec::new();
    for ((_, item), counterpart) in now.into_iter().zip(counterparts) {
        let Some(old) = counterpart else {
            added.push(item);
            continue;
        };
        if old.name == item.name {
            lines.push(format!("  {} \"{}\":", item.kind.name(), item.name));
        } else {
            lines.push(format!(
                "  {} \"{}\", named \"{}\" before:",
                item.kind.name(),
                item.name,
                old.name
            ));
        }
        let mut texts = |label: &str, was: &str, is: &str| {
            if was != is {
                lines.push(format!("    {label}:"));
                let compared = inka_core::lines::line_by_line(was, is);
                lines.extend(
                    printed(&compared)
                        .into_iter()
                        .map(|line| format!("    {line}")),
                );
            }
        };
        texts("body", &old.body, &item.body);
        texts(
            "comment",
            old.comment.as_deref().unwrap_or(""),
            item.comment.as_deref().unwrap_or(""),
        );
        if old.image_hash != item.image_hash {
            let named = |hash: &Option<String>| hash.clone().unwrap_or_else(|| "none".to_owned());
            lines.push(format!(
                "    image: was {}, is now {}",
                named(&old.image_hash),
                named(&item.image_hash)
            ));
        }
    }
    for (_, item) in before {
        lines.push(format!("- {} \"{}\"", item.kind.name(), item.name));
    }
    for item in added {
        lines.push(format!("+ {} \"{}\"", item.kind.name(), item.name));
    }
    if lines.is_empty() {
        lines.push("  the references to them changed".to_owned());
    }
    lines
}

/// The most of an entry's text a difference quotes: enough to recognise it.
const QUOTED: usize = 60;

/// A listed entry as a difference shows it: the start of the listed node's
/// description, in quotes, and the comment on the entry when it has one.
fn entry_text(description: &str, comment: Option<&str>) -> String {
    let first = description.lines().next().unwrap_or_default();
    let cut = first.chars().count() > QUOTED || description.lines().nth(1).is_some();
    let mut quoted: String = first.chars().take(QUOTED).collect();
    if cut {
        quoted.push('…');
    }
    match comment {
        Some(comment) => format!(
            "\"{quoted}\" (comment: {})",
            comment.lines().collect::<Vec<_>>().join(" ")
        ),
        None => format!("\"{quoted}\""),
    }
}

/// A difference the core compared line by line, as the terminal prints it: a
/// line that is gone under `-`, a new one under `+`, and one that stayed
/// under neither. Two texts that were too long to compare are one line that
/// says so, with the number of lines of each.
pub(super) fn printed(difference: &LineDifference) -> Vec<String> {
    match difference {
        LineDifference::Lines { lines } => lines
            .iter()
            .map(|line| {
                let mark = match line.change {
                    LineChange::Kept => ' ',
                    LineChange::Removed => '-',
                    LineChange::Added => '+',
                };
                format!("{mark} {}", line.text)
            })
            .collect(),
        LineDifference::TooLong { before, now } => vec![format!(
            "  (too long to compare line by line: {before} lines before, {now} now)"
        )],
    }
}

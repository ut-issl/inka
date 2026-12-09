//! The interactive review of a project of format 2: the holds that fail the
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

use inka_core::graph::Side;
use inka_core::hash::{StoredView, ViewHash};
use inka_core::manifest::Format;
use inka_core::record::v2::{Frontend, Label, Record, RecordId};
use inka_core::recording::Refusal;
use inka_core::records::{self, Records};
use inka_core::review::{
    self as core_review, BlockedReason, DecideError, Expected, Operation, Reviewer,
};
use inka_core::storage::WorkingTree;
use inka_core::view::Mode;
use inka_core::wire::{FailingHold, HoldData, NodeData, Status, ViewDifference};

use super::single::{line_v2, places_line, remaining_on};
use super::{
    Frame, Group, Heading, Reading, Request, Screen, Session, blocked_line, fail, frame,
    has_changed, prompt_comment, read_again, read_answer, sanitize, settled_line, state_detail,
    status_name, statuses_of, wrap, write_failing_hold, write_failing_holds, write_sections,
    write_shown,
};
use crate::check::Outcome;

/// One answer on offer: the words of the operation, with the key that
/// chooses it set in brackets inside them.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Offer {
    before: &'static str,
    key: char,
    after: &'static str,
}

const fn offer(before: &'static str, key: char, after: &'static str) -> Offer {
    Offer { before, key, after }
}

// The words are those of the documents; a key means one thing wherever it
// is offered.
const ACCEPT: Offer = offer("", 'a', "ccept");
const MARK_RESOLVED: Offer = offer("mark ", 'r', "esolved");
const NOT_RESOLVED: Offer = offer("", 'n', "ot resolved");
const PLACE_HOLD: Offer = offer("place ", 'h', "old");
const ABSTAIN: Offer = offer("a", 'b', "stain");
const RELEASE_HOLD: Offer = offer("re", 'l', "ease hold");
const REATTACH_HOLD: Offer = offer("r", 'e', "attach hold");
const CHANGE_DECISION: Offer = offer("", 'c', "hange decision");
const SKIP: Offer = offer("", 's', "kip");
const QUIT: Offer = offer("", 'q', "uit");

/// The judgement chosen on a node in step 1.
enum Judgement {
    /// An accept or a resolved, by the side: recorded in step 5.
    Approve {
        comment: Option<String>,
    },
    /// A hold, with its reason: recorded in step 2.
    Hold {
        comment: String,
    },
    /// An abstain: recorded in step 2.
    Abstain {
        comment: Option<String>,
    },
    /// None now: the holds on the node are still gone through.
    None,
    Quit,
}

/// What came of trying to record one operation.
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

/// One interactive session over a project of format 2.
struct Walk<'a, 's, 'i, O, E> {
    project_dir: &'a Path,
    request: &'a Request,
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

/// Runs the interactive review of the project of format 2 at `project_dir`.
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
        request.key_id.as_deref(),
        Frontend::Review,
        (session.now)(),
    ) {
        Ok(lines) => {
            for line in lines {
                writeln!(out, "{line}")?;
            }
        }
        Err(message) => return fail(&message, err, color),
    }
    let Some(reading) = read_again(project_dir, request, err, color)? else {
        return Ok(Outcome::Failed);
    };
    // The first reading after the registration, as every later one: the
    // words and the records of this walk are those of format 2 only.
    if reading.argument.view.format != Format::V2 {
        return fail(NO_LONGER_FORMAT_2, err, color);
    }
    let mut walk = Walk {
        project_dir,
        request,
        session,
        out,
        err,
        color,
        reading,
        recorded: 0,
        failed: 0,
        lost: false,
        asked_at_start: HashSet::new(),
        readings: 0,
        placed: HashSet::new(),
    };
    let opened = walk.open(all)?;
    // The targets are those of the project as it reads after the holds
    // that fail the overall result were dealt with: a hold reattached there
    // puts its new node among them.
    let mut walked = Vec::new();
    if walk.holds_without_a_target()? == Flow::On && !walk.lost {
        walked = walk.walked_targets(all, opened)?;
        walk.targets(&walked, all)?;
    }
    // Counted in the reading the session ends on, not among the targets it
    // walked: a write can leave a target to decide that was not one when
    // the walk started.
    let left = walk
        .reading
        .page
        .queue
        .items
        .iter()
        .filter(|item| item.state.takes_decision())
        .count();
    if !walked.is_empty() || walk.recorded > 0 || walk.failed > 0 {
        writeln!(
            walk.out,
            "decisions recorded: {}; targets remaining: {left}",
            walk.recorded
        )?;
    }
    Ok(if walk.failed == 0 {
        Outcome::Ok
    } else {
        Outcome::Failed
    })
}

/// Writes the hold a session places on each defeater of the project at
/// `project_dir` that is not registered, as `approver`, and returns a line
/// for each. Nothing is written, and nothing returned, when every defeater
/// is registered, or when the project is of format 1, which has none.
///
/// # Errors
///
/// Returns what is to be said when the project or its records do not read,
/// or the holds could not be written.
pub fn register(
    project_dir: &Path,
    approver: &str,
    key_id: Option<&str>,
    frontend: Frontend,
    timestamp: inka_core::record::Timestamp,
) -> Result<Vec<String>, String> {
    let storage = WorkingTree::new(project_dir);
    let argument = inka_core::argument::load_argument_with(project_dir, &storage)
        .map_err(|_| "the project does not check; run `inka check` to see why".to_owned())?;
    let format = argument.view.format;
    let store = records::store_dir(project_dir, format);
    core_review::check_store(&store, format, &storage).map_err(|error| error.to_string())?;
    let reviewer = Reviewer {
        storage: &storage,
        approvals_dir: &store,
        approver,
        key_id,
        phase: &argument.manifest.phases.current,
        frontend,
    };
    let written = core_review::apply(
        &reviewer,
        project_dir,
        &argument,
        None,
        Operation::Register,
        timestamp,
    )
    .map_err(|error| error.to_string())?;
    let Records::V2(written) = written else {
        return Ok(Vec::new());
    };
    let file = format!(
        "{}/{}.jsonl",
        records::store_name(format),
        records::file_stem(&store, format, approver)
    );
    Ok(written
        .iter()
        .map(|record| {
            format!(
                "registered {} from source: recorded a hold on it in {file}",
                sanitize(&record.target().to_string())
            )
        })
        .collect())
}

/// The defeaters of the project at `project_dir` that are not registered,
/// by id: those a session would place a hold on when it starts. None for a
/// project of format 1, which has no defeaters, and none when the project
/// itself does not load, which `inka check` reports for itself.
///
/// # Errors
///
/// Returns what is wrong with the record store of a project of format 2
/// when its records do not read: which defeaters they register is then not
/// known, and is not taken to be all of them.
pub fn unregistered(project_dir: &Path) -> Result<Vec<String>, String> {
    let Ok(argument) = inka_core::argument::load_argument(project_dir) else {
        return Ok(Vec::new());
    };
    let format = argument.view.format;
    // A project of format 1 has no defeaters: its store is not read for
    // them, and what is wrong with it is not this check's to find.
    if format == Format::V1 {
        return Ok(Vec::new());
    }
    match records::load(&records::store_dir(project_dir, format), format) {
        Ok(Records::V2(recorded)) => Ok(core_review::unregistered(
            &argument.view,
            &argument.evidence,
            &recorded,
        )),
        Ok(Records::V1(_)) => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// What is said when a session of a project of format 2 finds the project
/// to be of another format.
const NO_LONGER_FORMAT_2: &str = "the project is no longer of format 2: the session ends here; \
                                  start `inka review` again to review it as it is now";

impl<O: Write, E: Write> Walk<'_, '_, '_, O, E> {
    fn screen(&self) -> Screen {
        self.session.screen
    }

    /// Opens the session: says what it will not ask about.
    fn open(&mut self, all: bool) -> io::Result<Opened> {
        let screen = self.screen();
        let page = &self.reading.page;
        // The holds that fail the overall result and that the reviewer has
        // abstained on stay listed, and are not asked about again.
        let abstained: Vec<FailingHold> = page
            .snapshot
            .failing_holds
            .iter()
            .flatten()
            .filter(|hold| hold.abstained)
            .cloned()
            .collect();
        if !abstained.is_empty() {
            write_failing_holds(&abstained, screen, self.out)?;
            writeln!(self.out)?;
        }
        if !all {
            write_sections(
                &page.queue,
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
            .flatten()
            .any(|hold| !hold.abstained);
        Ok(Opened {
            listed: !abstained.is_empty(),
            asked,
        })
    }

    /// The targets the session walks, in the order of the review, as the
    /// reading in hand has them. When there are none and no hold was asked
    /// about, that is said, once.
    fn walked_targets(&mut self, all: bool, opened: Opened) -> io::Result<Vec<String>> {
        let page = &self.reading.page;
        let walked: Vec<String> = if all {
            page.targets.clone()
        } else {
            page.queue
                .items
                .iter()
                .filter(|item| item.state.takes_decision())
                .map(|item| item.id.clone())
                .collect()
        };
        if walked.is_empty() && !opened.asked {
            if opened.listed {
                writeln!(
                    self.out,
                    "no target needs a decision; the argument does not pass while the holds \
                     above stand"
                )?;
            } else {
                writeln!(self.out, "nothing needs a decision")?;
            }
        }
        Ok(walked)
    }

    /// Prompts with `offers` until one of them is answered, and returns its
    /// key; end of input is a quit.
    fn choose(&mut self, offers: &[Offer]) -> io::Result<char> {
        let key = self.screen().bold();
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
            write!(self.out, "{} > ", shown.join("  "))?;
            self.out.flush()?;
            let Some(line) = read_answer(self.session)? else {
                writeln!(self.out)?;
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
            writeln!(self.out, "please answer {} or {last}", rest.join(", "))?;
        }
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
        match read_again(self.project_dir, self.request, self.err, self.color)? {
            // The project can become a valid one of another format under
            // the session. Nothing of this walk is recorded on it.
            Some(reading) if reading.argument.view.format != Format::V2 => {
                fail(NO_LONGER_FORMAT_2, self.err, self.color)?;
                self.err.flush()?;
                self.failed += 1;
                self.lost = true;
            }
            Some(reading) => self.reading = reading,
            None => {
                self.failed += 1;
                self.lost = true;
            }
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
        let expected = expected.into();
        loop {
            // Where a hold about to be released is in force, read before
            // it ends.
            let released_on = match &operation {
                Operation::Release { hold, .. } => self.in_force_on(&hold.to_string()),
                _ => Vec::new(),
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
                Ok(Records::V2(records)) => {
                    let screen = self.screen();
                    for record in &records {
                        writeln!(self.out, "{}", line_v2(record, screen))?;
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
                    for line in remaining_on(&self.reading.page.snapshot.nodes, &released_on) {
                        writeln!(self.out, "{line}")?;
                    }
                    return Ok(Tried::Recorded(records));
                }
                Ok(Records::V1(_)) => unreachable!("the walk is of a project of format 2"),
                // A further record of this reviewer on the target must say
                // why. Nothing was written: the reason is asked for, and
                // the same operation is tried again with it.
                Err(DecideError::Refused(refusal @ Refusal::CommentRequiredAgain { .. }))
                    if comment_of(&operation).is_none() =>
                {
                    writeln!(self.out, "{}", sanitize(&refusal.to_string()))?;
                    let Some(reason) = self.required_comment("a further record must say why")?
                    else {
                        return Ok(Tried::GivenUp);
                    };
                    operation = with_comment(operation, reason);
                }
                Err(error) => {
                    // Whether a refusal is a failure is known once the
                    // project is read again: the rule may have read a
                    // record that landed after the target was shown.
                    let shown = self.reading.page.clone();
                    let changed = has_changed(&error);
                    let refused = matches!(error, DecideError::Refused(_));
                    self.read()?;
                    if self.lost {
                        fail(&error.to_string(), self.err, self.color)?;
                        return Ok(Tried::Lost);
                    }
                    if changed || (refused && self.reading.page != shown) {
                        writeln!(
                            self.out,
                            "{}; the project has changed since this was shown: showing it \
                             again as it reads now",
                            sanitize(&error.to_string())
                        )?;
                        return Ok(Tried::Again);
                    }
                    // Said next to the prompt it answers, and the command
                    // fails: a decision that was taken and not kept must
                    // not exit zero.
                    fail(&error.to_string(), self.err, self.color)?;
                    self.err.flush()?;
                    self.failed += 1;
                    return Ok(Tried::Failed);
                }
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
            .filter(|node| node.holds.iter().flatten().any(|hold| hold.id == id))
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
            .flatten()
            .filter(|hold| !hold.abstained)
            .map(|hold| hold.id.clone())
            .collect();
        // None of them is asked about again on a node it is in force on.
        self.asked_at_start.extend(asked.iter().cloned());
        for id in asked {
            while let Some(hold) = self.failing(&id) {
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
            .flatten()
            .find(|hold| hold.id == id && !hold.abstained)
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
        write_failing_hold(hold, screen, self.out)?;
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
        let lines = wrap(&text.description, screen.width.saturating_sub(4 + 4));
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
        let offered: Vec<(String, Option<ViewHash>)> = {
            let page = &self.reading.page;
            page.targets
                .iter()
                .filter_map(|id| page.snapshot.nodes.iter().find(|node| &node.id == id))
                .filter(|node| node.side == Some(Some(hold.side)))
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
            sanitize(&ids.join(", "))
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
                sanitize(&named),
                hold.side.name()
            )?;
        }
    }

    /// Walks `walked`, one target at a time.
    fn targets(&mut self, walked: &[String], all: bool) -> io::Result<()> {
        let mut remaining: VecDeque<String> = walked.iter().cloned().collect();
        let mut shown = 0usize;
        while let Some(id) = remaining.pop_front() {
            shown += 1;
            let total = shown + remaining.len();
            let read_before = self.readings;
            if self.target(&id, (shown, total), all)? == Flow::Quit || self.lost {
                break;
            }
            // A record can settle more than its own target: an approval
            // counts for every node with the same kind and local view. The
            // targets still to walk are looked at again only when the
            // project was read again — a skip changes nothing — and
            // against the queue's targets gathered once.
            if !all && self.readings != read_before {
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

    /// One target, through the five steps.
    fn target(&mut self, id: &str, place: (usize, usize), all: bool) -> io::Result<Flow> {
        loop {
            // Step 1: the local view, and the judgement.
            let Some(shown) = self.show(id, place, all)? else {
                return Ok(Flow::On);
            };
            let judgement = self.judgement(&shown)?;
            let target = || id.to_owned();
            // Step 2: a hold or an abstain is recorded at once.
            let mut placed = None;
            let now = match &judgement {
                Judgement::Quit => return Ok(Flow::Quit),
                Judgement::Hold { comment } => Some(Operation::Hold {
                    target: target(),
                    comment: Some(comment.clone()),
                }),
                Judgement::Abstain { comment } => Some(Operation::Abstain {
                    target: target(),
                    comment: comment.clone(),
                }),
                Judgement::Approve { .. } | Judgement::None => None,
            };
            if let Some(operation) = now {
                match self.record(operation, shown.expected())? {
                    Tried::Recorded(records) => placed = records.first().map(Record::id),
                    Tried::Again => continue,
                    Tried::GivenUp | Tried::Failed => return Ok(Flow::On),
                    Tried::Lost => return Ok(Flow::Quit),
                }
            }
            // Steps 3 and 4: each hold already in force on the node.
            if self.holds_on(id, placed)? == Flow::Quit {
                return Ok(Flow::Quit);
            }
            // Step 5: the accept or the resolved, when no hold is left.
            let Judgement::Approve { comment } = judgement else {
                return Ok(Flow::On);
            };
            let label = shown.side.map_or(Label::Accept, Label::approval_on);
            // The holds were gone through on readings taken after the
            // target was shown. What was recorded there stays; the approval
            // is for the target as the last of them has it.
            if let Some(why) = self.takes_no_approval(id) {
                writeln!(
                    self.out,
                    "no {} recorded: {} {why}",
                    label.name(),
                    self.screen().target(shown.mode, id)
                )?;
                return Ok(Flow::On);
            }
            if !self.holds_of(id).is_empty() {
                // Nothing is written on this way out, so nothing would say
                // that the holds are not what the reading has: another
                // reviewer may have released one meanwhile. The project is
                // read once more, and the target shown again when they
                // are not.
                let held = |walk: &Self| -> Vec<String> {
                    walk.holds_of(id)
                        .iter()
                        .map(|hold| hold.id.clone())
                        .collect()
                };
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
            let operation = Operation::Approve {
                target: target(),
                comment,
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

    /// Why the reading in hand takes no approval of the target `id`, in
    /// words that follow its name: it is gone from the argument, or it is
    /// blocked. `None` when it takes one.
    fn takes_no_approval(&self, id: &str) -> Option<String> {
        if self.reading.argument.view.node(id).is_none() {
            return Some("is no longer in the argument".to_owned());
        }
        self.blocked(id)
            .map(|reason| format!("takes no decision now: {}", blocked_line(reason)))
    }

    /// Why the reading in hand lists the target `id` as blocked, when it
    /// does.
    fn blocked(&self, id: &str) -> Option<&BlockedReason> {
        self.reading
            .page
            .queue
            .blocked
            .iter()
            .find(|blocked| blocked.id == id)
            .map(|blocked| &blocked.reason)
    }

    /// The holds in force on the node `id` in the reading in hand.
    fn holds_of(&self, id: &str) -> &[HoldData] {
        self.reading
            .page
            .snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .and_then(|node| node.holds.as_deref())
            .unwrap_or_default()
    }

    /// Steps 3 and 4: each hold in force on the node `id` that the reviewer
    /// has not abstained on, one at a time, with what is chosen for it
    /// recorded before the next is shown. `placed` is the hold this session
    /// has just recorded on the node, which is not one that was already
    /// there. A hold that was asked about when the session started, as one
    /// that fails the overall result, is not asked about here; left in
    /// force, it still keeps an approval from being recorded. One that
    /// came to fail the overall result since — the argument was edited
    /// under the session — was not asked about then, and is asked about
    /// here, with the choices a hold on a node takes.
    ///
    /// The next hold is taken from the reading in hand, which is a new one
    /// after every record that was tried: a hold another reviewer placed
    /// meanwhile is asked about too. While the reading is the same, the
    /// holds are gone through in their order without being looked at
    /// twice; after a new one, from the first again, leaving out those gone
    /// through in this visit — skipped, or left without the reason needed.
    fn holds_on(&mut self, id: &str, placed: Option<RecordId>) -> io::Result<Flow> {
        let placed = placed.map(|placed| placed.to_string());
        let mut passed: HashSet<String> = HashSet::new();
        // Where the holds of the node are gone through from, in the
        // reading this was counted in.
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
                        && Some(&hold.id) != placed.as_ref()
                        && !self.placed.contains(&hold.id)
                        && !self.asked_at_start.contains(&hold.id)
                        && !passed.contains(&hold.id)
                })
                .map(|(index, hold)| (index, hold.clone()));
            let Some((index, hold)) = next else {
                break;
            };
            from = index + 1;
            let Ok(named) = hold.id.parse::<RecordId>() else {
                continue;
            };
            writeln!(
                self.out,
                "  hold {} by {} on {}: {}",
                sanitize(&hold.id),
                sanitize(&hold.approver),
                sanitize(&hold.target),
                sanitize(&hold.comment)
            )?;
            self.text_as_it_was(hold.text.as_ref())?;
            let operation = match self.choose(&[RELEASE_HOLD, ABSTAIN, SKIP, QUIT])? {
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
                's' => None,
                _ => return Ok(Flow::Quit),
            };
            let Some(operation) = operation else {
                passed.insert(hold.id);
                continue;
            };
            match self.record(operation, None)? {
                // Not recorded on a project that changed: the hold is asked
                // about again, as the reading in hand has it.
                Tried::Again => {}
                Tried::Lost => return Ok(Flow::Quit),
                _ => {
                    passed.insert(hold.id);
                }
            }
        }
        Ok(Flow::On)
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
        let offered = queued.is_some() || (all && self.blocked(id).is_none());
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
                    detail: state_detail(&item.state),
                }
            }
            None => Heading {
                side: node.side,
                state: status_name(&data.status),
                group: match data.status {
                    Status::Established | Status::DefeaterResolved => Group::ApprovedByOthers,
                    _ => Group::Declined,
                },
                detail: None,
            },
        };
        let statuses = statuses_of(&reading.page.snapshot.nodes);
        write_shown(node, &heading, place, view, &statuses, screen, self.out)?;
        if let Some(own) = &data.own {
            let comment = own
                .comment
                .as_ref()
                .map_or_else(String::new, |comment| format!(": {}", sanitize(comment)));
            writeln!(
                self.out,
                "  your judgement: {}{comment}\n",
                own.label.name()
            )?;
        }
        if let Some(changed) = &data.changed_since_approved {
            for line in difference(changed) {
                writeln!(self.out, "  {}", sanitize(&line))?;
            }
            writeln!(self.out)?;
        }
        Ok(Some(Shown {
            mode: node.mode,
            side: node.side,
            hash: hash_of(data),
            judged: data.own.is_some(),
            takes_resolved: core_review::takes_resolved(node),
        }))
    }

    /// Step 1, its second half: asks for the judgement on the target on
    /// screen, in the words its situation gives.
    fn judgement(&mut self, shown: &Shown) -> io::Result<Judgement> {
        // A target the reviewer has judged takes a change of decision,
        // which must say why.
        let mut why = None;
        if shown.judged {
            match self.choose(&[CHANGE_DECISION, SKIP, QUIT])? {
                'c' => why = Some("a change of decision must say why"),
                's' => return Ok(Judgement::None),
                _ => return Ok(Judgement::Quit),
            }
        }
        let offers: &[Offer] = match shown.side {
            Some(Side::Con) if shown.takes_resolved => {
                &[MARK_RESOLVED, NOT_RESOLVED, ABSTAIN, SKIP, QUIT]
            }
            // With nothing listed and no evidence there is no shape to
            // agree to: a resolved is not offered.
            Some(Side::Con) => &[PLACE_HOLD, ABSTAIN, SKIP, QUIT],
            _ => &[ACCEPT, PLACE_HOLD, ABSTAIN, SKIP, QUIT],
        };
        let chosen = self.choose(offers)?;
        let reason = |walk: &mut Self| -> io::Result<Option<Option<String>>> {
            match why {
                Some(why) => Ok(walk.required_comment(why)?.map(Some)),
                None => Ok(Some(None)),
            }
        };
        Ok(match chosen {
            'a' | 'r' => match reason(self)? {
                Some(comment) => Judgement::Approve { comment },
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
            's' => Judgement::None,
            _ => Judgement::Quit,
        })
    }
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
}

impl Shown {
    /// What a judgement on the target is held to: the hash that was on
    /// screen, and the side, which decides what an approval is.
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
        Operation::Approve { comment, .. }
        | Operation::Hold { comment, .. }
        | Operation::Abstain { comment, .. }
        | Operation::AbstainOnHold { comment, .. }
        | Operation::Release { comment, .. }
        | Operation::Reattach { comment, .. } => comment.as_ref(),
        Operation::Register => None,
    }
}

fn with_comment(mut operation: Operation, reason: String) -> Operation {
    match &mut operation {
        Operation::Approve { comment, .. }
        | Operation::Hold { comment, .. }
        | Operation::Abstain { comment, .. }
        | Operation::AbstainOnHold { comment, .. }
        | Operation::Release { comment, .. }
        | Operation::Reattach { comment, .. } => *comment = Some(reason),
        Operation::Register => {}
    }
    operation
}

/// What changed in a local view since the reviewer approved it, item by
/// item, each under its own label: the description and the comments line by
/// line, the deadline and the interface hash as what was there and what is
/// there now, and the entries of each list that are gone and that are new.
/// An item that did not change is left out.
fn difference(changed: &ViewDifference) -> Vec<String> {
    let mut lines = vec!["changed since you approved it:".to_owned()];
    if let Some(description) = &changed.description {
        lines.push("description:".to_owned());
        lines.extend(line_by_line(&description.before, &description.now));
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
        lines.extend(line_by_line(
            comment.before.as_deref().unwrap_or_default(),
            comment.now.as_deref().unwrap_or_default(),
        ));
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

/// The most cells the table of a line difference may have: about eight
/// megabytes. The lines two texts share at their start and at their end
/// take none, so a long text with a short edit is far below it.
const DIFFERENCE_CELLS: usize = 1 << 20;

/// Two texts line by line: a line that is gone under `-`, a new one under
/// `+`, and one that stayed under neither. Two texts whose differing parts
/// are too long for that are not compared: one line says so, with the
/// number of lines of each.
pub(super) fn line_by_line(before: &str, now: &str) -> Vec<String> {
    let all_old: Vec<&str> = before.lines().collect();
    let all_new: Vec<&str> = now.lines().collect();
    // What the two share at the start and at the end needs no table.
    let head = all_old
        .iter()
        .zip(&all_new)
        .take_while(|(old, new)| old == new)
        .count();
    let tail = all_old[head..]
        .iter()
        .rev()
        .zip(all_new[head..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let old = &all_old[head..all_old.len() - tail];
    let new = &all_new[head..all_new.len() - tail];
    if (old.len() + 1).saturating_mul(new.len() + 1) > DIFFERENCE_CELLS {
        return vec![format!(
            "  (too long to compare line by line: {} lines before, {} now)",
            all_old.len(),
            all_new.len()
        )];
    }
    let kept =
        |lines: &[&str]| -> Vec<String> { lines.iter().map(|line| format!("  {line}")).collect() };
    // The longest common subsequence of the lines between, by the table of
    // its lengths over the suffixes.
    let mut common = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut lines = kept(&all_old[..head]);
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            lines.push(format!("  {}", old[i]));
            i += 1;
            j += 1;
        } else if j == new.len() || (i < old.len() && common[i + 1][j] >= common[i][j + 1]) {
            lines.push(format!("- {}", old[i]));
            i += 1;
        } else {
            lines.push(format!("+ {}", new[j]));
            j += 1;
        }
    }
    lines.extend(kept(&all_old[all_old.len() - tail..]));
    lines
}
